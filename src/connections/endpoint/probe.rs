use super::{Context, Language, Tool, Workspace};
use gpui::AppContext;
use std::{
    future::poll_fn,
    io::ErrorKind,
    net::{TcpStream, ToSocketAddrs},
    pin::pin,
    task::Poll,
    time::{Duration, Instant},
};
use uuid::Uuid;

const LIMIT: Duration = Duration::from_secs(3);

#[derive(Default, PartialEq, Eq, Debug)]
pub(super) enum Feedback {
    #[default]
    Idle,
    Checking(Uuid),
    Reachable(u128),
    Failed(ErrorKind),
    Error(&'static str),
}

impl Feedback {
    pub(super) fn message(&self, lang: Language) -> String {
        match self {
            Self::Idle => "",
            Self::Checking(_) => lang.t("正在测试…", "Testing…"),
            Self::Reachable(ms) => {
                return format!("{} ({ms} ms)", lang.t("代理端口可达", "TCP reachable"));
            }
            Self::Failed(ErrorKind::TimedOut) => {
                lang.t("连接超时，请检查代理服务。", "Connection timed out.")
            }
            Self::Failed(ErrorKind::ConnectionRefused) => {
                lang.t("代理端口拒绝连接。", "Proxy connection refused.")
            }
            Self::Failed(_) => lang.t(
                "无法解析地址或连接代理。",
                "Cannot resolve or connect to proxy.",
            ),
            Self::Error(msg) => msg,
        }
        .into()
    }
}

// 与原版一致，只测试 TCP 端口，不发送凭据，也不向第三方发送请求。
fn probe(host: String, port: u16, start: Instant) -> Feedback {
    let Ok(addresses) = (host.as_str(), port).to_socket_addrs() else {
        return Feedback::Failed(ErrorKind::AddrNotAvailable);
    };
    let mut error = ErrorKind::AddrNotAvailable;
    for addr in addresses {
        let remaining = LIMIT.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return Feedback::Failed(ErrorKind::TimedOut);
        }
        match TcpStream::connect_timeout(&addr, remaining) {
            Ok(_) => return Feedback::Reachable(start.elapsed().as_millis()),
            Err(e) => error = e.kind(),
        }
    }
    Feedback::Failed(error)
}

impl Workspace {
    pub(super) fn test_proxy(&mut self, target: Option<Tool>, cx: &mut Context<Self>) {
        let lang = self.lang();
        self.blur_other_endpoint(target);
        self.clear_proxy_error(target);
        let Some(draft) = self.endpoint_mut(target) else {
            return;
        };
        if matches!(draft.feedback, Feedback::Checking(_)) {
            return;
        }
        draft.blur();
        let (host, port) = match draft.url(lang).and_then(|_| draft.server(lang)) {
            Ok((host, port)) => (host.trim_matches(['[', ']']).to_owned(), port),
            Err(error) => {
                draft.feedback = Feedback::Error(error);
                cx.notify();
                return;
            }
        };
        let id = Uuid::new_v4();
        draft.feedback = Feedback::Checking(id);
        cx.notify();
        let start = Instant::now();
        let mut request = cx.background_spawn(async move { probe(host, port, start) });
        cx.spawn(async move |this, cx| {
            // OS 的 DNS 查询可能超过连接超时，界面不等待它返回。
            let mut timer = pin!(cx.background_executor().timer(LIMIT));
            let result = poll_fn(|cx| {
                if let Poll::Ready(response) = std::pin::Pin::new(&mut request).poll(cx) {
                    return Poll::Ready(response);
                }
                timer
                    .as_mut()
                    .poll(cx)
                    .map(|_| Feedback::Failed(ErrorKind::TimedOut))
            })
            .await;
            let _ = this.update(cx, |ui, cx| {
                if let Some(endpoint) = ui.endpoint_mut(target)
                    && endpoint.feedback == Feedback::Checking(id)
                {
                    endpoint.feedback = result;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[test]
fn loopback_connection_sends_no_data_and_expired_deadline_does_not_connect() -> std::io::Result<()>
{
    use std::{io::Read, net::TcpListener};
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    assert_eq!(
        probe("127.0.0.1".into(), port, Instant::now() - LIMIT),
        Feedback::Failed(ErrorKind::TimedOut)
    );
    assert!(matches!(
        probe("127.0.0.1".into(), port, Instant::now()),
        Feedback::Reachable(_)
    ));
    let (mut stream, _) = listener.accept()?;
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    assert_eq!(stream.read(&mut [0; 1])?, 0);
    Ok(())
}

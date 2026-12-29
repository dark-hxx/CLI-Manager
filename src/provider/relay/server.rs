use super::{Mode, Queue, Tool, Upstream};
use anyhow::Result;
use futures_util::StreamExt;
use http_body_util::{BodyExt, Full, Limited, StreamBody, combinators::UnsyncBoxBody};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Bytes, Frame, Incoming},
    header,
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use reqwest::{Client, NoProxy, Proxy};
use std::{
    collections::HashMap,
    convert::Infallible,
    net::TcpListener,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};
use tokio::{sync::oneshot, task::JoinSet, time::timeout};
use zeroize::Zeroizing;

type Body = UnsyncBoxBody<Bytes, reqwest::Error>;
type Reply = Response<Body>;
const MAX_BODY: usize = 32 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 12;

// 只发布内存计数和目录 ID；状态面板不能持有上游密钥或延长监听寿命。
static ACTIVE: Mutex<Vec<Weak<Stats>>> = Mutex::new(vec![]);

#[derive(Clone)]
pub(crate) struct Live {
    pub primary: u64,
    pub current: Option<u64>,
    pub attempts: u64,
    pub failures: u64,
    pub cooling: Vec<u64>,
    pub last_status: Option<u16>,
}
struct Stats {
    tool: Tool,
    queue: Queue,
    state: Mutex<(Live, HashMap<u64, Circuit>)>,
}
#[derive(Default)]
struct Circuit {
    failed: u8,
    until: Option<Instant>,
    probing: bool,
}

pub(crate) fn live(tool: Tool) -> Vec<Live> {
    let mut list = vec![];
    let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    active.retain(|weak| {
        let Some(stats) = weak.upgrade() else {
            return false;
        };
        if stats.tool == tool {
            let state = stats.state.lock().unwrap_or_else(|e| e.into_inner());
            let mut row = state.0.clone();
            row.cooling = stats
                .queue
                .ids
                .iter()
                .filter(|id| {
                    state.1.get(id).is_some_and(|c| {
                        c.probing || c.until.is_some_and(|until| until > Instant::now())
                    })
                })
                .copied()
                .collect();
            list.push(row);
        }
        true
    });
    list
}

impl Stats {
    fn new(tool: Tool, queue: Queue) -> Self {
        let live = Live {
            primary: queue.ids[0],
            current: None,
            attempts: 0,
            failures: 0,
            cooling: vec![],
            last_status: None,
        };
        Self {
            tool,
            queue,
            state: Mutex::new((live, HashMap::new())),
        }
    }
    fn permit(self: &Arc<Self>, id: u64) -> Option<Attempt> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let circuit = state.1.entry(id).or_default();
        if circuit.probing || circuit.until.is_some_and(|until| until > Instant::now()) {
            return None;
        }
        let probe = circuit.until.is_some();
        circuit.probing = probe;
        state.0.attempts += 1;
        state.0.current = Some(id);
        state.0.last_status = None;
        Some(Attempt {
            stats: self.clone(),
            id,
            probe,
        })
    }
}

struct Attempt {
    stats: Arc<Stats>,
    id: u64,
    probe: bool,
}
impl Drop for Attempt {
    fn drop(&mut self) {
        // 对端取消请求时也要释放半开探测名额。
        if self.probe {
            let mut state = self.stats.state.lock().unwrap_or_else(|e| e.into_inner());
            state.1.entry(self.id).or_default().probing = false;
        }
    }
}
impl Attempt {
    fn finish(mut self, status: Option<u16>, failure: bool) {
        let mut state = self.stats.state.lock().unwrap_or_else(|e| e.into_inner());
        let (live, circuits) = &mut *state;
        live.current = Some(self.id);
        live.last_status = status;
        live.failures += u64::from(failure);
        let c = circuits.entry(self.id).or_default();
        if self.stats.queue.mode == Mode::Auto && (self.probe || c.until.is_none()) {
            if failure {
                c.failed = c.failed.saturating_add(1);
                if c.failed >= self.stats.queue.failures {
                    c.until = Some(
                        Instant::now() + Duration::from_secs(self.stats.queue.cooldown.into()),
                    );
                }
            } else {
                *c = Circuit::default();
            }
            c.probing = false;
        }
        self.probe = false;
    }
}

pub(crate) struct Lease {
    pub base: String,
    pub token: Zeroizing<String>,
    _stop: oneshot::Sender<()>,
}

fn client(env: &HashMap<String, String>) -> Result<Client> {
    let variable = |key: &str| {
        env.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.clone())
            .or_else(|| std::env::var(key.to_ascii_lowercase()).ok())
            .or_else(|| std::env::var(key).ok())
    };
    let bypass = format!(
        "127.0.0.1,localhost,::1,{}",
        variable("NO_PROXY").unwrap_or_default()
    );
    let mut builder = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(120))
        .pool_max_idle_per_host(2);
    for (name, secure) in [("HTTPS_PROXY", true), ("HTTP_PROXY", false)] {
        if let Some(value) = variable(name)
            .or_else(|| variable("ALL_PROXY"))
            .filter(|v| !v.is_empty())
        {
            let proxy = if secure {
                Proxy::https(&value)?
            } else {
                Proxy::http(&value)?
            };
            builder = builder.proxy(proxy.no_proxy(NoProxy::from_string(&bypass)));
        }
    }
    Ok(builder.build()?)
}

struct Service {
    client: Client,
    targets: Vec<Upstream>,
    stats: Arc<Stats>,
    token: Zeroizing<String>,
    host: String,
}

pub(super) fn start(
    tool: Tool,
    queue: Queue,
    targets: Vec<Upstream>,
    env: &HashMap<String, String>,
) -> Result<Lease> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    listener.set_nonblocking(true)?;
    let host = listener.local_addr()?.to_string();
    let base = format!("http://{host}");
    let token = Zeroizing::new(uuid::Uuid::new_v4().simple().to_string());
    let stats = Arc::new(Stats::new(tool, queue));
    let service = Arc::new(Service {
        client: client(env)?,
        targets,
        stats: stats.clone(),
        token: token.clone(),
        host,
    });
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let listener = {
        let _guard = rt.enter();
        tokio::net::TcpListener::from_std(listener)?
    };
    let (stop, mut shutdown) = oneshot::channel();
    std::thread::Builder::new()
        .name("cli-relay".into())
        .spawn(move || {
            rt.block_on(async move {
                let mut connections = JoinSet::new();
                loop {
                    let accepted = tokio::select! {
                        biased;
                        _ = &mut shutdown => break,
                        Some(_) = connections.join_next(), if !connections.is_empty() => continue,
                        socket = listener.accept(), if connections.len() < MAX_CONNECTIONS => socket,
                    };
                    let Ok((socket, _)) = accepted else { break };
                    let service = service.clone();
                    connections.spawn(async move {
                        let handler = service_fn(move |req| {
                            let service = service.clone();
                            async move { Ok::<_, Infallible>(service.handle(req).await) }
                        });
                        let _ = http1::Builder::new().timer(TokioTimer::new())
                            .header_read_timeout(Duration::from_secs(10)).keep_alive(false)
                            .serve_connection(TokioIo::new(socket),handler).await;
                    });
                }
            });
            rt.shutdown_background();
        })?;
    let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
    active.retain(|s| s.strong_count() != 0);
    active.push(Arc::downgrade(&stats));
    Ok(Lease {
        base,
        token,
        _stop: stop,
    })
}

#[test]
fn cooldown_allows_one_probe_and_cancellation_releases_it() {
    let stats = Arc::new(Stats::new(
        Tool::Codex,
        Queue {
            ids: vec![1, 2],
            mode: Mode::Auto,
            failures: 1,
            ..Default::default()
        },
    ));
    stats.permit(1).unwrap().finish(Some(503), true);
    assert!(stats.permit(1).is_none());
    stats.permit(2).unwrap().finish(Some(200), false);
    stats.state.lock().unwrap().1.get_mut(&1).unwrap().until = Some(Instant::now());
    let first = stats.permit(1).unwrap();
    assert!(stats.permit(1).is_none());
    drop(first);
    stats.permit(1).unwrap().finish(Some(200), false);
    let normal = stats.permit(1).unwrap();
    assert!(!normal.probe);
}

fn error(code: StatusCode) -> Reply {
    let data = serde_json::json!({
        "error": {"type":"relay_error", "message":code.canonical_reason().unwrap_or("Relay unavailable")}
    }).to_string();
    let mut response = Response::new(
        Full::new(Bytes::from(data))
            .map_err(|e| match e {})
            .boxed_unsync(),
    );
    *response.status_mut() = code;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json"),
    );
    response
}

fn stream(response: reqwest::Response, pending: Option<Attempt>) -> Reply {
    // 响应头一旦确定就不再重试；保持 SSE 背压，不缓冲整轮会话。
    let status = response.status();
    let mut headers = header::HeaderMap::new();
    for name in [
        header::CONTENT_TYPE,
        header::CONTENT_ENCODING,
        header::RETRY_AFTER,
        header::CACHE_CONTROL,
    ] {
        if let Some(v) = response.headers().get(&name) {
            headers.insert(name, v.clone());
        }
    }
    // HTTP 200 尚不能证明流读取成功。中途断流只计入下一轮熔断，不重复发送本次请求。
    let stream = futures_util::stream::unfold(
        (Box::pin(response.bytes_stream()), pending),
        move |(mut body, mut pending)| async move {
            let chunk = body.next().await;
            if !matches!(chunk, Some(Ok(_)))
                && let Some(attempt) = pending.take()
            {
                attempt.finish(Some(status.as_u16()), chunk.is_some());
            }
            chunk.map(|part| (part.map(Frame::data), (body, pending)))
        },
    );
    let mut reply = Response::new(StreamBody::new(stream).boxed_unsync());
    *reply.status_mut() = status;
    *reply.headers_mut() = headers;
    reply
}

impl Service {
    async fn handle(&self, req: Request<Incoming>) -> Reply {
        let (parts, body) = req.into_parts();
        let h = &parts.headers;
        let token = h
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .or_else(|| h.get("x-api-key")?.to_str().ok());
        if token != Some(self.token.as_str())
            || h.get(header::HOST).and_then(|v| v.to_str().ok()) != Some(&self.host)
            || h.contains_key(header::ORIGIN)
            || parts.uri.authority().is_some()
        {
            return error(StatusCode::UNAUTHORIZED);
        }
        let path = parts.uri.path();
        let op = match (&parts.method, path, parts.uri.query()) {
            (&Method::GET, "/v1/models", _) => path,
            (
                &Method::POST,
                "/v1/responses"
                | "/v1/responses/compact"
                | "/v1/messages"
                | "/v1/messages/count_tokens",
                None,
            ) => path,
            (&Method::POST, "/v1/messages" | "/v1/messages/count_tokens", Some("beta=true")) => {
                parts.uri.path_and_query().map_or(path, |s| s.as_str())
            }
            _ => return error(StatusCode::NOT_FOUND),
        };
        if h.contains_key(header::CONTENT_ENCODING) {
            return error(StatusCode::UNSUPPORTED_MEDIA_TYPE);
        }
        let body = match timeout(
            Duration::from_secs(30),
            Limited::new(body, MAX_BODY).collect(),
        )
        .await
        {
            Ok(Ok(data)) => data.to_bytes(),
            Ok(Err(_)) => return error(StatusCode::PAYLOAD_TOO_LARGE),
            Err(_) => return error(StatusCode::REQUEST_TIMEOUT),
        };
        let mut tries = 0;
        let mut last = None;
        for target in &self.targets {
            let Ok(request) = target.request(&self.client, op, h, &body, &self.targets[0]) else {
                return error(StatusCode::BAD_REQUEST);
            };
            let Some(attempt) = self.stats.permit(target.id) else {
                continue;
            };
            tries += 1;
            let more = self.stats.queue.mode == Mode::Auto && tries <= self.stats.queue.retries;
            match timeout(Duration::from_secs(60), request.send()).await {
                Ok(Ok(response)) => {
                    let status = response.status();
                    if status.is_success() {
                        return stream(response, Some(attempt));
                    }
                    let retry = matches!(status.as_u16(), 401 | 403 | 408 | 429 | 500..=599);
                    attempt.finish(Some(status.as_u16()), retry || status.is_redirection());
                    if status.is_redirection() {
                        return error(StatusCode::BAD_GATEWAY);
                    }
                    if !more || !retry {
                        return stream(response, None);
                    }
                    last = Some(response);
                }
                Ok(Err(e)) => {
                    attempt.finish(None, true);
                    // 已送达但未收到确认时无法判断是否计费或执行，禁止重放。
                    if !e.is_connect() || !more {
                        return error(StatusCode::BAD_GATEWAY);
                    }
                    last = None;
                }
                Err(_) => {
                    attempt.finish(None, true);
                    return error(StatusCode::GATEWAY_TIMEOUT);
                }
            }
        }
        last.map_or_else(
            || {
                error(if tries == 0 {
                    StatusCode::SERVICE_UNAVAILABLE
                } else {
                    StatusCode::BAD_GATEWAY
                })
            },
            |reply| stream(reply, None),
        )
    }
}

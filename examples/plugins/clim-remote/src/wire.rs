//! Cross-machine wire framing, stream types, version handshake, and pairing URI codec.
#![allow(dead_code)]

use anyhow::{Context, Result, bail, ensure};
use clim_plugin_sdk::bridge::{ErrorCode, RpcError};
use futures_util::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use serde::{Deserialize, Serialize};
use std::io;

pub const PROTOCOL_VERSION: u32 = 1;
pub const MAX_WIRE_FRAME: usize = 1024 * 1024;

/// 共享项目变更后由被控端推送，`data` 与 `workspace.list_projects` 的结果同形，另带 `hostId`。
pub const PROJECTS_CHANGED: &str = "workspace.projects_changed";

pub const STREAM_CONTROL: u8 = 0x01;
pub const STREAM_TERMINAL: u8 = 0x02;
pub const STREAM_LOG_TAIL: u8 = 0x03;
pub const STREAM_BULK: u8 = 0x04;
pub const STREAM_PAIR: u8 = 0x05;

pub const BULK_FLAG_END: u8 = 0x01;

/// `STREAM_BULK` 上的远程调用：头帧 [`CallHeader`]、内容帧，再收 [`CallReply`] 与内容帧。
pub const BULK_OP_CALL: &str = "call";
/// 对方认识 [`BULK_OP_CALL`]。
pub const FEATURE_CALL: &str = "call.v1";
const CONTENT_CHUNK: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientHello {
    pub protocol_version: u32,
    pub device_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerHello {
    pub protocol_version: u32,
    pub host_id: String,
    pub host_label: String,
    pub os: String,
    pub arch: String,
    /// 旧版本不带这两项，按「没有新能力、不限制」处理；真正的权限检查始终在被控端。
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub read_only: bool,
    /// Linux 发行版编号，如 `ubuntu`、`deepin`；其他系统和旧版本不带。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distro: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallHeader {
    pub op: String,
    pub method: String,
    /// 主控端把这台主机设成了「仅观看」。
    #[serde(default)]
    pub read_only: bool,
    pub params_len: usize,
    pub body_len: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallReply {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
    #[serde(default)]
    pub result_len: usize,
    #[serde(default)]
    pub body_len: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairReq {
    pub client_pk: [u8; 32],
    pub device_name: String,
    pub proof: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairResp {
    pub ok: bool,
    #[serde(default)]
    pub host_id: Option<String>,
    #[serde(default)]
    pub host_label: Option<String>,
    #[serde(default)]
    pub error: Option<RpcError>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireRpcReq {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: serde_json::Value,
    /// 见 [`CallHeader::read_only`]。
    #[serde(default)]
    pub read_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireRpcResp {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireEvent {
    pub event: String,
    #[serde(default)]
    pub data: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum ControlMsg {
    Hello(ServerHello),
    Resp(WireRpcResp),
    Event(WireEvent),
    Error(RpcError),
}

pub fn protocol_mismatch_error(expected: u32, got: u32) -> RpcError {
    RpcError::new(
        ErrorCode::ProtocolMismatch,
        format!("protocol mismatch: expected {expected}, got {got}"),
    )
}

pub async fn write_wire_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    payload: &[u8],
) -> io::Result<()> {
    if payload.len() > MAX_WIRE_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "wire frame exceeds 1 MiB limit",
        ));
    }
    // 长度与内容一次写出：分开写会各成一个小包，按键回显这类短帧要多等一个来回。
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(payload);
    writer.write_all(&frame).await?;
    writer.flush().await
}

/// 终端输出帧的内容上限。必须小于宿主的流量窗口，超过窗口的帧永远等不到足够的额度。
pub const OUTPUT_CHUNK: usize = 32 * 1024;

/// 把一段终端输出拆成若干 `O` 帧。`end_seq` 是整段末尾的序号，每帧带自己末尾的序号，宿主按它确认。
pub fn output_frames(end_seq: u64, bytes: &[u8]) -> impl Iterator<Item = Vec<u8>> + '_ {
    let mut seq = end_seq.saturating_sub(bytes.len() as u64);
    bytes.chunks(OUTPUT_CHUNK).map(move |chunk| {
        seq += chunk.len() as u64;
        let mut frame = Vec::with_capacity(9 + chunk.len());
        frame.push(b'O');
        frame.extend_from_slice(&seq.to_be_bytes());
        frame.extend_from_slice(chunk);
        frame
    })
}

pub async fn read_wire_frame<R: AsyncRead + Unpin>(reader: &mut R) -> io::Result<Vec<u8>> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > MAX_WIRE_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "wire frame exceeds 1 MiB limit",
        ));
    }
    let mut buf = vec![0u8; len];
    if len > 0 {
        reader.read_exact(&mut buf).await?;
    }
    Ok(buf)
}

/// 把若干段字节连成一串内容帧发出，总会以带结束标记的一帧收尾。
pub async fn write_content<W: AsyncWrite + Unpin>(
    writer: &mut W,
    parts: &[&[u8]],
) -> io::Result<()> {
    let mut left: usize = parts.iter().map(|p| p.len()).sum();
    let mut frame = Vec::with_capacity(1 + left.min(CONTENT_CHUNK));
    frame.push(0);
    for part in parts {
        let mut rest = *part;
        while !rest.is_empty() {
            let take = rest.len().min(CONTENT_CHUNK + 1 - frame.len());
            frame.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            left -= take;
            if frame.len() > CONTENT_CHUNK && left > 0 {
                write_wire_frame(writer, &frame).await?;
                frame.truncate(1);
            }
        }
    }
    frame[0] = BULK_FLAG_END;
    write_wire_frame(writer, &frame).await
}

/// 读满 `expected` 字节的内容；长度对不上按数据损坏处理。
pub async fn read_content<R: AsyncRead + Unpin>(
    reader: &mut R,
    expected: usize,
) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(expected.min(CONTENT_CHUNK));
    loop {
        let frame = read_wire_frame(reader).await?;
        let Some((&flags, body)) = frame.split_first() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "empty content frame",
            ));
        };
        out.extend_from_slice(body);
        let end = flags & BULK_FLAG_END != 0;
        if out.len() > expected || (end && out.len() != expected) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "content length mismatch",
            ));
        }
        if end {
            return Ok(out);
        }
    }
}

/// 可以放进 `select!` 的读帧器。直接 `select!` [`read_wire_frame`] 时，另一分支先就绪
/// 会丢掉已经读走的半帧，之后整条流错位；这里把半帧留在缓冲里，下次接着读。
#[derive(Default)]
pub struct FrameReader {
    buf: Vec<u8>,
}

impl FrameReader {
    pub async fn frame<R: AsyncRead + Unpin>(&mut self, reader: &mut R) -> io::Result<Vec<u8>> {
        loop {
            if let Some(frame) = self.take_frame()? {
                return Ok(frame);
            }
            let mut chunk = [0u8; 8 * 1024];
            let n = reader.read(&mut chunk).await?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }

    pub async fn json<R: AsyncRead + Unpin, T: for<'de> Deserialize<'de>>(
        &mut self,
        reader: &mut R,
    ) -> io::Result<T> {
        let bytes = self.frame(reader).await?;
        serde_json::from_slice(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }

    fn take_frame(&mut self) -> io::Result<Option<Vec<u8>>> {
        let Some(head) = self.buf.first_chunk::<4>() else {
            return Ok(None);
        };
        let len = u32::from_be_bytes(*head) as usize;
        if len > MAX_WIRE_FRAME {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "wire frame exceeds 1 MiB limit",
            ));
        }
        if self.buf.len() < 4 + len {
            return Ok(None);
        }
        let rest = self.buf.split_off(4 + len);
        let mut frame = std::mem::replace(&mut self.buf, rest);
        frame.drain(..4);
        Ok(Some(frame))
    }
}

pub async fn write_wire_json<W: AsyncWrite + Unpin, T: Serialize>(
    writer: &mut W,
    val: &T,
) -> io::Result<()> {
    let bytes = serde_json::to_vec(val).map_err(io::Error::other)?;
    write_wire_frame(writer, &bytes).await
}

pub async fn read_wire_json<R: AsyncRead + Unpin, T: for<'de> Deserialize<'de>>(
    reader: &mut R,
) -> io::Result<T> {
    let bytes = read_wire_frame(reader).await?;
    serde_json::from_slice(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairUri {
    pub addr: String,
    pub fingerprint_hex: String,
    pub code: String,
}

impl PairUri {
    pub fn format(&self) -> String {
        format!(
            "clim-remote://pair/v1?addr={}&fp={}&code={}",
            self.addr,
            self.fingerprint_hex.to_ascii_lowercase(),
            self.code
        )
    }

    pub fn parse(raw: &str) -> Result<Self> {
        let rest = raw
            .trim()
            .strip_prefix("clim-remote://pair/v1?")
            .context("invalid pair URI scheme")?;
        let mut addr = None;
        let mut fp = None;
        let mut code = None;
        for part in rest.split('&') {
            let (k, v) = part.split_once('=').context("malformed pair URI query")?;
            match k {
                "addr" => addr = Some(v.to_owned()),
                "fp" => fp = Some(v.to_ascii_lowercase()),
                "code" => code = Some(v.to_owned()),
                _ => bail!("unexpected pair URI parameter: {k}"),
            }
        }
        let addr = addr.context("missing addr")?;
        let fp = fp.context("missing fp")?;
        let code = code.context("missing code")?;
        ensure!(
            !addr.is_empty() && addr.len() <= 128 && !addr.chars().any(char::is_control),
            "invalid addr"
        );
        ensure!(
            fp.len() == 64 && fp.bytes().all(|b| b.is_ascii_hexdigit()),
            "fp must be 64 hex chars"
        );
        ensure!(
            code.len() == 8 && code.bytes().all(|b| b.is_ascii_digit()),
            "code must be 8 digits"
        );
        Ok(Self {
            addr,
            fingerprint_hex: fp,
            code,
        })
    }
}

pub fn render_ascii_qr(text: &str) -> Result<String> {
    use qrcodegen::{QrCode, QrCodeEcc};
    let qr = QrCode::encode_text(text, QrCodeEcc::Medium)
        .map_err(|e| anyhow::anyhow!("QR encode failed: {e}"))?;
    let size = qr.size();
    let border = 1;
    let mut out = String::new();
    let mut y = -border;
    while y < size + border {
        for x in -border..size + border {
            let top = qr.get_module(x, y);
            let bot = qr.get_module(x, y + 1);
            let ch = match (top, bot) {
                (true, true) => ' ',
                (true, false) => '▄',
                (false, true) => '▀',
                (false, false) => '█',
            };
            out.push(ch);
        }
        out.push('\n');
        y += 2;
    }
    Ok(out)
}

/// 对端记录里显示的电脑名。宿主启动插件时会清空环境变量，所以先问系统。
pub fn device_name() -> String {
    sysinfo::System::host_name()
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "clim-desktop".into())
}

pub fn current_os_name() -> &'static str {
    match std::env::consts::OS {
        "linux" => "linux",
        "macos" => "macos",
        "windows" => "windows",
        _ => "other",
    }
}

/// 本机的 Linux 发行版编号，取自 os-release 的 `ID`；其他系统没有。
pub fn current_distro() -> Option<String> {
    cfg!(target_os = "linux")
        .then(sysinfo::System::distribution_id)
        .and_then(|id| clean_distro(&id))
}

/// 对方上报的编号会存盘并交给主程序，只接受 os-release 允许的字符。
pub fn clean_distro(raw: &str) -> Option<String> {
    let id = raw.trim().to_ascii_lowercase();
    let valid = (1..=32).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    valid.then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::io::Cursor;

    #[test]
    fn wire_frame_roundtrip_and_limit() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let mut buf = Vec::new();
            write_wire_frame(&mut buf, b"hello").await.unwrap();
            let mut cur = Cursor::new(buf);
            assert_eq!(read_wire_frame(&mut cur).await.unwrap(), b"hello");

            let big = vec![0u8; MAX_WIRE_FRAME + 1];
            assert!(write_wire_frame(&mut Vec::new(), &big).await.is_err());

            let bad_len = ((MAX_WIRE_FRAME as u32) + 1).to_be_bytes().to_vec();
            let mut cur = Cursor::new(bad_len);
            assert!(read_wire_frame(&mut cur).await.is_err());
        });
    }

    #[test]
    fn long_output_is_split_with_matching_sequence_numbers() {
        let bytes: Vec<u8> = (0..OUTPUT_CHUNK * 2 + 5).map(|i| (i % 251) as u8).collect();
        let mut seq = 100;
        let mut joined = Vec::new();
        for frame in output_frames(100 + bytes.len() as u64, &bytes) {
            assert_eq!(frame[0], b'O');
            assert!(frame.len() <= 9 + OUTPUT_CHUNK);
            seq += (frame.len() - 9) as u64;
            assert_eq!(u64::from_be_bytes(frame[1..9].try_into().unwrap()), seq);
            joined.extend_from_slice(&frame[9..]);
        }
        assert!(joined == bytes);
        assert_eq!(output_frames(7, b"").count(), 0);
    }

    #[test]
    fn content_roundtrip_checks_length() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let body: Vec<u8> = (0..CONTENT_CHUNK * 2 + 7).map(|i| i as u8).collect();
            for parts in [
                vec![&b"{}"[..], &body[..]],
                vec![&body[..CONTENT_CHUNK]],
                vec![&b""[..], &b""[..]],
            ] {
                let want: Vec<u8> = parts.concat();
                let mut buf = Vec::new();
                write_content(&mut buf, &parts).await.unwrap();
                let got = read_content(&mut Cursor::new(&buf), want.len()).await;
                assert_eq!(got.unwrap(), want);
                assert!(
                    read_content(&mut Cursor::new(&buf), want.len() + 1)
                        .await
                        .is_err()
                );
            }
        });
    }

    /// 终端流里输出与输入同时到达时，读到一半的输入帧不能丢。
    #[test]
    fn frame_reader_survives_cancellation_mid_frame() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let (mut tx, rx) = tokio::io::duplex(64);
            let mut rx = tokio_util::compat::TokioAsyncReadCompatExt::compat(rx);
            let mut wire = Vec::new();
            write_wire_frame(&mut wire, b"hello").await.unwrap();
            write_wire_frame(&mut wire, b"world").await.unwrap();
            let mut reader = FrameReader::default();
            use tokio::io::AsyncWriteExt as _;
            tx.write_all(&wire[..6]).await.unwrap();
            let half =
                tokio::time::timeout(std::time::Duration::from_millis(20), reader.frame(&mut rx));
            assert!(half.await.is_err());
            tx.write_all(&wire[6..]).await.unwrap();
            assert_eq!(reader.frame(&mut rx).await.unwrap(), b"hello");
            assert_eq!(reader.frame(&mut rx).await.unwrap(), b"world");
            drop(tx);
            assert!(reader.frame(&mut rx).await.is_err());
        });
    }

    #[test]
    fn distro_ids_are_normalized_and_bounded() {
        assert_eq!(clean_distro(" Ubuntu\n").as_deref(), Some("ubuntu"));
        assert_eq!(
            clean_distro("opensuse-leap").as_deref(),
            Some("opensuse-leap")
        );
        for bad in ["", "a b", "a/b", "深度", &"x".repeat(33)] {
            assert_eq!(clean_distro(bad), None, "{bad}");
        }
        assert_eq!(current_distro().is_some(), cfg!(target_os = "linux"));
    }

    #[test]
    fn older_peers_omit_features_and_read_only() {
        let hello: ServerHello = serde_json::from_str(
            r#"{"protocolVersion":1,"hostId":"h","hostLabel":"b","os":"windows","arch":"x86_64"}"#,
        )
        .unwrap();
        assert!(hello.features.is_empty() && !hello.read_only && hello.distro.is_none());
        let req: WireRpcReq = serde_json::from_str(r#"{"id":1,"method":"m"}"#).unwrap();
        assert!(!req.read_only);
    }

    #[test]
    fn pair_uri_codec_and_validation() {
        let fp = "a".repeat(64);
        let uri = PairUri {
            addr: "192.168.1.20:7420".into(),
            fingerprint_hex: fp.clone(),
            code: "01234567".into(),
        };
        let encoded = uri.format();
        assert_eq!(PairUri::parse(&encoded).unwrap(), uri);
        assert!(PairUri::parse("http://bad").is_err());
        assert!(
            PairUri::parse(&format!("clim-remote://pair/v1?addr=1:2&fp={fp}&code=12")).is_err()
        );
        assert!(PairUri::parse("clim-remote://pair/v1?addr=1:2&fp=xyz&code=01234567").is_err());
    }
}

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
    let len = (payload.len() as u32).to_be_bytes();
    writer.write_all(&len).await?;
    if !payload.is_empty() {
        writer.write_all(payload).await?;
    }
    writer.flush().await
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

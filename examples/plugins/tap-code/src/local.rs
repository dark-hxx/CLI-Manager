//! Discovery is read-only. Device grants and network changes require separate confirmations.
use crate::Client;
use anyhow::Result;
use std::net::Ipv4Addr;

#[cfg(windows)]
mod windows;

#[derive(PartialEq)]
pub struct LocalCore {
    pub base: String,
    pub lan: Option<Ipv4Addr>,
    #[cfg(windows)]
    instance: windows::Instance,
}

#[cfg(windows)]
pub use windows::discover;

#[cfg(not(windows))]
pub fn discover() -> Option<LocalCore> {
    None
}

#[cfg(not(windows))]
impl LocalCore {
    pub fn can_authorize(&self) -> bool {
        false
    }

    pub fn connect(&self) -> Result<Client> {
        anyhow::bail!("此平台请使用设备令牌连接")
    }
    pub fn configure(
        &self,
        _: &Client,
        _: Option<Ipv4Addr>,
        _: &impl Fn(crate::lan::Step),
    ) -> Result<()> {
        anyhow::bail!("此平台请使用官方工具管理网络")
    }
}

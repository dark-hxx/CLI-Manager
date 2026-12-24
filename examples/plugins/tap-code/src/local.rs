//! Discovery is read-only. Only the confirmed local action may create a device.
use crate::Client;
use anyhow::Result;

#[cfg(windows)]
mod windows;

#[derive(PartialEq)]
pub struct LocalCore {
    pub base: String,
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
}

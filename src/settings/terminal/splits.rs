use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SplitSettings {
    pub(crate) workspans: bool,
    pub(crate) locked: bool,
    pub(crate) markers: bool,
    pub(crate) full_border: bool,
    pub(crate) close_on_unsplit: bool,
    pub(crate) batch: bool,
    pub(crate) batch_vertical: bool,
    pub(crate) done_color: u32,
    pub(crate) failed_color: u32,
    pub(crate) attention_color: u32,
}

impl Default for SplitSettings {
    fn default() -> Self {
        Self {
            workspans: true,
            locked: false,
            markers: false,
            full_border: false,
            close_on_unsplit: false,
            batch: false,
            batch_vertical: false,
            done_color: 0x8fbf7f,
            failed_color: 0xf7768e,
            attention_color: 0xff9e64,
        }
    }
}

impl SplitSettings {
    pub(in crate::settings) fn valid(&self) -> bool {
        [self.done_color, self.failed_color, self.attention_color]
            .into_iter()
            .all(|color| color <= 0xffffff)
    }
}

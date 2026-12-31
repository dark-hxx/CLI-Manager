//! `usage.*`：共享项目的用量统计。
use super::{Access, Caller, Reply};
use crate::{
    agent::{AgentState, usage::Tool},
    user_env,
};
use clim_plugin_sdk::bridge::{ErrorCode, RpcError};
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use std::{ops::Range, sync::Arc};

/// 夏令时切换那天有 25 小时。
const LONGEST_DAY: SignedDuration = SignedDuration::from_hours(26);

pub(super) fn access(method: &str) -> Option<Access> {
    (method == "usage.today").then_some(Access::View)
}

pub(super) fn call(
    state: &Arc<AgentState>,
    caller: &Caller,
    _: &str,
    params: Value,
    _: Vec<u8>,
) -> Result<Reply, RpcError> {
    let project = state.project_root(&params)?;
    let day = day(&params)
        .ok_or_else(|| RpcError::new(ErrorCode::Internal, "startMs and endMs must span a day"))?;
    let roots: Vec<_> = [
        (Tool::Codex, "codex", "sessions"),
        (Tool::Claude, "claude", "projects"),
    ]
    .into_iter()
    .filter_map(|(tool, name, folder)| Some((tool, user_env::cli_config(name)?.join(folder))))
    .collect();
    state
        .usage
        .today(&roots, &project, &day, &|| caller.cancelled())
        .map(|usage| json!(usage).into())
        .ok_or_else(|| RpcError::new(ErrorCode::Cancelled, "cancelled"))
}

/// 「今日」以操作者那边的时区为准，由主控端给出起止时间。
fn day(params: &Value) -> Option<Range<Timestamp>> {
    let at = |key: &str| Timestamp::from_millisecond(params[key].as_i64()?).ok();
    let (start, end) = (at("startMs")?, at("endMs")?);
    let length = end.duration_since(start);
    (length > SignedDuration::ZERO && length <= LONGEST_DAY).then_some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_range_must_be_a_single_day() {
        let hour = 3_600_000i64;
        let range = |start: i64, end: i64| day(&json!({ "startMs": start, "endMs": end }));
        assert!(range(0, 24 * hour).is_some());
        assert!(range(0, 25 * hour).is_some());
        assert!(range(0, 27 * hour).is_none());
        assert!(range(hour, hour).is_none());
        assert!(range(hour, 0).is_none());
        assert!(range(i64::MIN, i64::MAX).is_none());
        assert!(day(&json!({})).is_none());
    }
}

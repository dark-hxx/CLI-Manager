use clim_plugin_sdk::{Activity, HostContext};
use std::cell::{Cell, RefCell};

fn main() -> std::io::Result<()> {
    let host = RefCell::new(None::<HostContext>);
    let activity = Cell::new(Activity::Idle);
    clim_plugin_sdk::serve_with_host(
        "demo.hello",
        env!("CARGO_PKG_VERSION"),
        |_, _| {
            let snapshot = host.borrow();
            let Some(ctx) = snapshot.as_ref() else {
                return "No host context".into();
            };
            let state = if !ctx.supports("agent.activity.v1") {
                "unavailable".into()
            } else if !ctx.granted("agent.activity") {
                "not shared".into()
            } else {
                format!("{:?}", activity.get())
            };
            format!("{} · {} · {state}", ctx.host_version, ctx.platform)
        },
        |ctx| *host.borrow_mut() = Some(ctx),
        |state| activity.set(state),
    )
}

//! 判断终端里的 CLI 是否还在运行。只看进程名与父子关系，不读命令行和环境。
use crate::model::Tool;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

fn cli(name: &str, tool: Tool) -> bool {
    let name = name.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    // npm 安装的 CLI 由 Node、Bun 或 Deno 承载。
    name == tool.command()
        || matches!(name, "node" | "bun" | "deno")
        || (tool == Tool::Codex && name.starts_with("codex-"))
}

fn snapshot() -> System {
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    system
}

fn within(system: &System, pid: Pid, root: Pid) -> bool {
    let mut current = Some(pid);
    for _ in 0..32 {
        match current {
            Some(pid) if pid == root => return true,
            Some(pid) => current = system.process(pid).and_then(|p| p.parent()),
            None => return false,
        }
    }
    false
}

/// 这些进程里哪一个属于本终端。
pub(super) fn owned(root: u32, pids: &[u32]) -> Option<u32> {
    let system = snapshot();
    let root = Pid::from_u32(root);
    pids.iter().copied().find(|pid| {
        let pid = Pid::from_u32(*pid);
        system.process(pid).is_some() && within(&system, pid, root)
    })
}

pub(super) fn running(root: u32, tool: Tool) -> bool {
    let system = snapshot();
    let root = Pid::from_u32(root);
    if system.process(root).is_none() {
        return false;
    }
    system.processes().iter().any(|(pid, process)| {
        process.name().to_str().is_some_and(|name| cli(name, tool)) && within(&system, *pid, root)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_cli_or_its_script_host_counts() {
        for name in ["claude.exe", "Claude", "node.exe", "bun"] {
            assert!(cli(name, Tool::Claude), "{name}");
        }
        assert!(cli("codex-x86_64-pc-windows-msvc.exe", Tool::Codex));
        for name in [
            "pwsh.exe",
            "powershell.exe",
            "cmd.exe",
            "starship.exe",
            "codex",
        ] {
            assert!(!cli(name, Tool::Claude), "{name}");
        }
    }

    #[test]
    fn a_shell_without_the_cli_is_not_running_it() {
        // 测试进程自身的子树里没有 CLI；不存在的进程同样不算。
        assert!(!running(std::process::id(), Tool::Codex));
        assert!(!running(u32::MAX - 1, Tool::Claude));
        let me = std::process::id();
        assert_eq!(owned(me, &[u32::MAX - 1, me]), Some(me));
        assert_eq!(owned(u32::MAX - 1, &[me]), None);
    }
}

//! 判断终端里运行的是不是这个 CLI。只看进程名与父子关系，不读命令行和环境。
use crate::{cli, model::Tool};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Runs {
    /// 名称就是这个 CLI。
    Own,
    /// 由 Node、Bun 或 Deno 承载，单看名称分不清是哪个。
    Host(u32),
    /// 名称是另一个 CLI。
    Other(Tool),
    Nothing,
}

fn named(name: &str, pid: u32, tool: Tool) -> Runs {
    let name = name.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    let is = |tool: Tool| match cli::adapter(tool) {
        Some(cli) => cli.process(name),
        None => name == tool.command(),
    };
    if is(tool) {
        Runs::Own
    } else if matches!(name, "node" | "bun" | "deno") {
        Runs::Host(pid)
    } else {
        let other = Tool::CLIS.into_iter().find(|other| is(*other));
        other.map_or(Runs::Nothing, Runs::Other)
    }
}

/// 从终端往下看，离得最近的说了算：CLI 自己启动的工具不作数。同名的在哪一层都算。
fn nearest(found: impl Iterator<Item = (usize, u32, Runs)>) -> Runs {
    found
        .filter(|(_, _, runs)| *runs != Runs::Nothing)
        .min_by_key(|(depth, pid, runs)| (*runs != Runs::Own, *depth, *pid))
        .map_or(Runs::Nothing, |(_, _, runs)| runs)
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

/// 在终端下面第几层；不属于这个终端时返回 None。
fn depth(system: &System, pid: Pid, root: Pid) -> Option<usize> {
    let mut current = pid;
    for depth in 0..32 {
        if current == root {
            return Some(depth);
        }
        current = system.process(current)?.parent()?;
    }
    None
}

/// 这些进程里哪一个属于本终端。
pub(super) fn owned(root: u32, pids: &[u32]) -> Option<u32> {
    let system = snapshot();
    let root = Pid::from_u32(root);
    pids.iter().copied().find(|pid| {
        let pid = Pid::from_u32(*pid);
        system.process(pid).is_some() && depth(&system, pid, root).is_some()
    })
}

pub(super) fn look(root: u32, tool: Tool) -> Runs {
    let system = snapshot();
    let root = Pid::from_u32(root);
    if system.process(root).is_none() {
        return Runs::Nothing;
    }
    nearest(system.processes().iter().filter_map(|(pid, process)| {
        let runs = named(process.name().to_str()?, pid.as_u32(), tool);
        if runs == Runs::Nothing {
            return None;
        }
        Some((depth(&system, *pid, root)?, pid.as_u32(), runs))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_cli_or_its_script_host_counts() {
        for name in ["claude.exe", "Claude"] {
            assert_eq!(named(name, 1, Tool::Claude), Runs::Own, "{name}");
        }
        for name in ["node.exe", "bun"] {
            assert_eq!(named(name, 1, Tool::Claude), Runs::Host(1), "{name}");
        }
        let long = "codex-x86_64-pc-windows-msvc.exe";
        assert_eq!(named(long, 1, Tool::Codex), Runs::Own);
        assert_eq!(named(long, 1, Tool::Claude), Runs::Other(Tool::Codex));
        assert_eq!(named("grok.exe", 1, Tool::Codex), Runs::Other(Tool::Grok));
        for name in ["pwsh.exe", "powershell.exe", "cmd.exe", "starship.exe"] {
            assert_eq!(named(name, 1, Tool::Claude), Runs::Nothing, "{name}");
        }
    }

    #[test]
    fn tools_started_by_the_cli_do_not_count() {
        let at = |rows: &[(usize, u32, Runs)]| nearest(rows.iter().copied());
        // npm 版 Codex：Node 启动同名程序。
        assert_eq!(at(&[(1, 5, Runs::Host(5)), (2, 6, Runs::Own)]), Runs::Own);
        // Node 承载的 CLI 自己又调用了别的 CLI 和别的 Node。
        let own = [
            (3, 9, Runs::Other(Tool::Codex)),
            (1, 5, Runs::Host(5)),
            (2, 4, Runs::Host(4)),
        ];
        assert_eq!(at(&own), Runs::Host(5));
        let grok = [(1, 5, Runs::Other(Tool::Grok)), (2, 6, Runs::Host(6))];
        assert_eq!(at(&grok), Runs::Other(Tool::Grok));
        assert_eq!(at(&[]), Runs::Nothing);
    }

    #[test]
    fn a_shell_without_the_cli_is_not_running_it() {
        // 测试进程自身的子树里没有 CLI；不存在的进程同样不算。
        assert_eq!(look(std::process::id(), Tool::Codex), Runs::Nothing);
        assert_eq!(look(u32::MAX - 1, Tool::Claude), Runs::Nothing);
        let me = std::process::id();
        assert_eq!(owned(me, &[u32::MAX - 1, me]), Some(me));
        assert_eq!(owned(u32::MAX - 1, &[me]), None);
    }
}

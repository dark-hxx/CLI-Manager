//! Each plugin has a dedicated process group. Never signal the terminal's group.
use std::{
    io,
    os::unix::process::CommandExt,
    process::{Child, Command},
};

pub(crate) struct Group(libc::pid_t);

impl Group {
    pub(crate) fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        let child = command.process_group(0).spawn()?;
        let group = Self(child.id() as libc::pid_t);
        Ok((child, group))
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        if self.0 > 1 {
            // SAFETY: process_group(0) assigned the child's own positive PID as the group ID.
            // If the last member already exited, the group no longer exists (ESRCH).
            unsafe { libc::killpg(self.0, libc::SIGKILL) };
        }
    }
}

//! The grid owns exactly one input destination. No plugin can acquire a local PTY.
use super::{EventLoopSender, Msg, Ordering, Path, Session, Size};
use crate::plugins::{
    remote_terminal::{
        RemoteConnState, RemoteControlRole, RemoteFrame, RemoteProcessState, RemoteStream,
        RemoteWriter,
    },
    terminal_stream::{Frame, Stream, Writer},
};
use alacritty_terminal::vte::ansi::Processor;

pub(super) enum Backend {
    Local(EventLoopSender),
    Plugin(Writer),
    RemotePlugin(RemoteWriter),
}

impl Backend {
    pub(super) fn input(&self, bytes: Vec<u8>) -> bool {
        match self {
            Self::Local(tx) => tx.send(Msg::Input(bytes.into())).is_ok(),
            Self::Plugin(tx) => tx.input(bytes),
            Self::RemotePlugin(tx) => tx.input(bytes),
        }
    }

    pub(super) fn resize(&self, size: Size) {
        match self {
            Self::Local(tx) => {
                let _ = tx.send(Msg::Resize(size.window()));
            }
            Self::Plugin(tx) => {
                tx.resize(size.cols, size.rows);
            }
            Self::RemotePlugin(tx) => {
                tx.resize(size.cols, size.rows);
            }
        }
    }

    pub(super) fn close(&self, terminate: bool) {
        match self {
            Self::Local(tx) => {
                let _ = tx.send(Msg::Shutdown);
            }
            Self::Plugin(tx) => tx.close(terminate),
            Self::RemotePlugin(tx) => tx.close(terminate),
        }
    }
}

impl Session {
    pub(crate) fn is_plugin(&self) -> bool {
        matches!(
            self.signals.sender.get(),
            Some(Backend::Plugin(_) | Backend::RemotePlugin(_))
        )
    }

    #[allow(dead_code)]
    pub(crate) fn is_remote_plugin(&self) -> bool {
        matches!(self.signals.sender.get(), Some(Backend::RemotePlugin(_)))
    }

    #[allow(dead_code)]
    pub(crate) fn remote_conn_state(&self) -> Option<RemoteConnState> {
        match self.signals.sender.get() {
            Some(Backend::RemotePlugin(tx)) => Some(tx.conn_state()),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub(crate) fn remote_role(&self) -> Option<RemoteControlRole> {
        match self.signals.sender.get() {
            Some(Backend::RemotePlugin(tx)) => Some(tx.role()),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub(crate) fn remote_process_state(&self) -> Option<RemoteProcessState> {
        match self.signals.sender.get() {
            Some(Backend::RemotePlugin(tx)) => Some(tx.process_state()),
            _ => None,
        }
    }

    #[allow(dead_code)]
    #[cfg(test)]
    pub(crate) fn remote_consumed_seq(&self) -> u64 {
        match self.signals.sender.get() {
            Some(Backend::RemotePlugin(tx)) => tx.last_consumed_seq(),
            _ => 0,
        }
    }

    pub(crate) fn take_remote_control(&self) -> bool {
        match self.signals.sender.get() {
            Some(Backend::RemotePlugin(tx)) => tx.take_control(),
            _ => false,
        }
    }

    pub(crate) fn remote_truncated(&self) -> bool {
        match self.signals.sender.get() {
            Some(Backend::RemotePlugin(tx)) => tx.truncated(),
            _ => false,
        }
    }

    pub(crate) fn writable(&self) -> bool {
        !self.done()
            && match self.signals.sender.get() {
                Some(Backend::Local(_)) => true,
                Some(Backend::Plugin(tx)) => tx.writable(),
                Some(Backend::RemotePlugin(tx)) => tx.writable(),
                None => false,
            }
    }

    pub(crate) fn terminate_plugin(&self) {
        if let Some(tx @ (Backend::Plugin(_) | Backend::RemotePlugin(_))) =
            self.signals.sender.get()
        {
            tx.close(true);
        }
    }

    pub(crate) fn attach_plugin(
        stream: Stream,
        history: usize,
    ) -> std::io::Result<(Self, async_channel::Receiver<()>)> {
        // No local working directory, shell, provider config or startup command.
        let (session, notices) = Self::grid(Path::new(""), history);
        let (writer, mut reader) = stream.split();
        let _ = session.signals.sender.set(Backend::Plugin(writer));
        let grid = session.term.clone();
        let end = session.signals.clone();
        std::thread::Builder::new()
            .name("plugin-terminal".into())
            .spawn(move || {
                let mut parser: Processor = Processor::new();
                while let Ok(frame) = reader.read() {
                    match frame {
                        Frame::Output(bytes) => parser.advance(&mut *grid.lock(), &bytes),
                        Frame::Control(_) => {}
                        Frame::Exit(code) => {
                            end.exit_code.store(i64::from(code), Ordering::Release);
                            break;
                        }
                    }
                    end.wake();
                }
                end.exited.store(true, Ordering::Release);
                end.wake();
            })?;
        Ok((session, notices))
    }

    #[allow(dead_code)]
    pub(crate) fn attach_remote_plugin(
        stream: RemoteStream,
        history: usize,
    ) -> std::io::Result<(Self, async_channel::Receiver<()>)> {
        let (session, notices) = Self::grid(Path::new(""), history);
        let (writer, mut reader) = stream.split();
        let ack_writer = writer.clone();
        let _ = session.signals.sender.set(Backend::RemotePlugin(writer));
        let grid = session.term.clone();
        let end = session.signals.clone();
        std::thread::Builder::new()
            .name("remote-plugin-terminal".into())
            .spawn(move || {
                let mut parser: Processor = Processor::new();
                while let Ok(frame) = reader.read() {
                    match frame {
                        RemoteFrame::Output { seq, bytes } => {
                            // Advance the terminal state machine BEFORE acknowledging consumption.
                            parser.advance(&mut *grid.lock(), &bytes);
                            ack_writer.ack_consumed(seq);
                        }
                        RemoteFrame::Control(_)
                        | RemoteFrame::State(_)
                        | RemoteFrame::Process(_) => {}
                        RemoteFrame::Exit(code) => {
                            end.exit_code.store(i64::from(code), Ordering::Release);
                            break;
                        }
                    }
                    end.wake();
                }
                end.exited.store(true, Ordering::Release);
                end.wake();
            })?;
        Ok((session, notices))
    }
}

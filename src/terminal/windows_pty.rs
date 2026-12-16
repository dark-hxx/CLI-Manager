use alacritty_terminal::{
    event::{OnResize, WindowSize},
    tty::{ChildEvent, EventedPty, EventedReadWrite, PTY_READ_WRITE_TOKEN, Pty},
};
use polling::{
    Event, PollMode, Poller,
    os::iocp::{CompletionPacket, PollerIocpExt},
};
use std::{io, sync::Arc};

// alacritty_terminal 0.26 的 pty_read 达到 MAX_LOCKED_READ 就让出网格锁，
// 但 Windows 管道只有读到空时才会注册下一次唤醒。提前返回时必须续读。
const READ_BUDGET: usize = u16::MAX as usize;

pub(super) struct WindowsPty {
    inner: Pty,
    poller: Option<Arc<Poller>>,
    bytes_read: usize,
}

impl WindowsPty {
    pub(super) fn new(inner: Pty) -> Self {
        Self {
            inner,
            poller: None,
            bytes_read: 0,
        }
    }
}

impl io::Read for WindowsPty {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.reader().read(buf)?;
        // 等待网格锁期间也可能有空读，不能据此清零。按实际字节累计，
        // 每达到一次预算只补一个可读事件，空闲时不轮询。
        self.bytes_read += n;
        if self.bytes_read >= READ_BUDGET {
            self.bytes_read = 0;
            if let Some(poller) = &self.poller {
                poller.post(CompletionPacket::new(Event::readable(PTY_READ_WRITE_TOKEN)))?;
            }
        }
        Ok(n)
    }
}

impl EventedReadWrite for WindowsPty {
    type Reader = Self;
    type Writer = <Pty as EventedReadWrite>::Writer;

    unsafe fn register(
        &mut self,
        poll: &Arc<Poller>,
        event: Event,
        mode: PollMode,
    ) -> io::Result<()> {
        // SAFETY: 注册和注销均转交同一成员，底层管道由本对象持有至事件循环注销。
        unsafe { self.inner.register(poll, event, mode)? };
        self.poller = Some(Arc::clone(poll));
        Ok(())
    }

    fn reregister(&mut self, poll: &Arc<Poller>, event: Event, mode: PollMode) -> io::Result<()> {
        self.inner.reregister(poll, event, mode)
    }

    fn deregister(&mut self, poll: &Arc<Poller>) -> io::Result<()> {
        self.poller = None;
        self.inner.deregister(poll)
    }

    fn reader(&mut self) -> &mut Self::Reader {
        self
    }

    fn writer(&mut self) -> &mut Self::Writer {
        self.inner.writer()
    }
}

impl EventedPty for WindowsPty {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        self.inner.next_child_event()
    }
}

impl OnResize for WindowsPty {
    fn on_resize(&mut self, size: WindowSize) {
        self.inner.on_resize(size);
    }
}

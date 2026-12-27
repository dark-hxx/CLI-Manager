//! One terminal.provider.v1 session per supervised child. No terminal data
//! travels through the plugin RPC loop or its logs.
use super::{Group, MAX_FRAME, START_TIMEOUT, STOP_TIMEOUT};
use anyhow::{Context, Result};
use std::{
    collections::VecDeque,
    io::{self, BufReader, Read, Write},
    process::{Child, ChildStdout, Command},
    sync::{
        Arc, Condvar, Mutex, Weak,
        mpsc::{RecvTimeoutError, SyncSender, sync_channel},
    },
    thread,
    time::Duration,
};

const MAX_INPUT: usize = 1024 * 1024;
const MAX_PACKETS: usize = 256;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Frame {
    Output(Vec<u8>),
    Control(bool),
    Exit(i32),
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid terminal frame")
}

fn decode(reader: &mut impl Read) -> io::Result<Frame> {
    let mut header = [0; 5];
    reader.read_exact(&mut header)?;
    let [tag, a, b, c, d] = header;
    match (tag, u32::from_be_bytes([a, b, c, d]) as usize) {
        (b'O', len @ 1..=MAX_FRAME) => {
            let mut bytes = vec![0; len];
            reader.read_exact(&mut bytes)?;
            Ok(Frame::Output(bytes))
        }
        (b'C', 1) => {
            let mut flag = [0];
            reader.read_exact(&mut flag)?;
            match flag[0] {
                0 => Ok(Frame::Control(false)),
                1 => Ok(Frame::Control(true)),
                _ => Err(invalid()),
            }
        }
        (b'X', 4) => {
            let mut code = [0; 4];
            reader.read_exact(&mut code)?;
            Ok(Frame::Exit(i32::from_be_bytes(code)))
        }
        _ => Err(invalid()),
    }
}

enum Packet {
    Input(Vec<u8>),
    Resize([u8; 4]),
}

#[derive(Default)]
struct Queue {
    packets: VecDeque<Packet>,
    bytes: usize,
    read_only: bool,
    close: Option<u8>,
}

struct Shared {
    queue: Mutex<Queue>,
    ready: Condvar,
    stop: SyncSender<()>,
}

#[derive(Clone)]
pub(crate) struct Writer(Arc<Shared>);

impl Writer {
    fn channel() -> (Self, std::sync::mpsc::Receiver<()>) {
        let (stop, shutdown) = sync_channel(1);
        (
            Self(Arc::new(Shared {
                queue: Mutex::default(),
                ready: Condvar::new(),
                stop,
            })),
            shutdown,
        )
    }

    fn queue(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.0.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn writable(&self) -> bool {
        let q = self.queue();
        !q.read_only && q.close.is_none()
    }

    fn control(&self, writable: bool) {
        let mut q = self.queue();
        q.read_only = !writable;
        if !writable {
            // Never replay queued keystrokes after a handover and later reacquisition.
            q.packets.retain(|p| matches!(p, Packet::Resize(_)));
            q.bytes = 0;
        }
    }

    pub(crate) fn input(&self, bytes: Vec<u8>) -> bool {
        let mut q = self.queue();
        if q.close.is_some()
            || q.read_only
            || bytes.is_empty()
            || bytes.len() > MAX_INPUT - q.bytes
            // Reserve the last slot for the final resize during input backpressure.
            || bytes.len().div_ceil(MAX_FRAME) >= MAX_PACKETS - q.packets.len()
        {
            return false;
        }
        // Admit an entire paste or reject it; no pipe I/O on the UI thread.
        q.bytes += bytes.len();
        if bytes.len() <= MAX_FRAME {
            q.packets.push_back(Packet::Input(bytes));
        } else {
            q.packets
                .extend(bytes.chunks(MAX_FRAME).map(|b| Packet::Input(b.to_vec())));
        }
        self.0.ready.notify_one();
        true
    }

    pub(crate) fn resize(&self, cols: u16, rows: u16) -> bool {
        let mut q = self.queue();
        if q.close.is_some() || cols == 0 || rows == 0 {
            return false;
        }
        let [a, b] = cols.to_be_bytes();
        let [c, d] = rows.to_be_bytes();
        let size = [a, b, c, d];
        if let Some(Packet::Resize(last)) = q.packets.back_mut() {
            *last = size;
        } else if q.packets.len() < MAX_PACKETS {
            q.packets.push_back(Packet::Resize(size));
        } else {
            return false;
        }
        self.0.ready.notify_one();
        true
    }

    pub(crate) fn close(&self, terminate: bool) {
        let mut q = self.queue();
        if q.close.is_none() {
            q.close = Some(if terminate && !q.read_only {
                b'T'
            } else {
                b'D'
            });
            q.packets.clear();
            q.bytes = 0;
            self.0.ready.notify_one();
            // The supervisor does not wait for a wedged stdin/stdout worker.
            let _ = self.0.stop.try_send(());
        }
    }

    fn pump(&self, mut pipe: impl Write) -> io::Result<()> {
        loop {
            let mut q = self.queue();
            while q.packets.is_empty() && q.close.is_none() {
                q = self.0.ready.wait(q).unwrap_or_else(|e| e.into_inner());
            }
            if let Some(tag) = q.close {
                drop(q);
                return pipe.write_all(&[tag, 0, 0, 0, 0]);
            }
            let packet = q.packets.pop_front().ok_or_else(invalid)?;
            let (tag, body): (u8, &[u8]) = match &packet {
                Packet::Resize(size) => (b'R', size),
                Packet::Input(bytes) => {
                    q.bytes -= bytes.len();
                    (b'I', bytes)
                }
            };
            drop(q);
            pipe.write_all(&[tag])?;
            pipe.write_all(&(body.len() as u32).to_be_bytes())?;
            pipe.write_all(body)?;
        }
    }
}

pub(crate) struct Reader {
    output: BufReader<ChildStdout>,
    writer: Writer,
}

impl Reader {
    pub(crate) fn read(&mut self) -> io::Result<Frame> {
        let frame = decode(&mut self.output);
        match &frame {
            Ok(Frame::Control(enabled)) => self.writer.control(*enabled),
            Ok(Frame::Output(_)) => {}
            Ok(Frame::Exit(_)) | Err(_) => self.writer.close(false),
        }
        frame
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.writer.close(false);
    }
}

pub(crate) struct Stream(Reader);

// Keep the job alive through setup. Only the supervisor or the launch worker
// (on setup failure) may wait on a child, never the renderer.
struct Guard(Child, Option<Group>);
impl Drop for Guard {
    fn drop(&mut self) {
        self.1.take();
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Stream {
    pub(crate) fn split(self) -> (Writer, Reader) {
        (self.0.writer.clone(), self.0)
    }

    pub(super) fn start(cmd: &mut Command) -> Result<(Self, Weak<Writer>)> {
        let (child, group) = Group::spawn(cmd)?;
        let mut guard = Guard(child, Some(group));
        let input = guard.0.stdin.take().context("Missing terminal stdin")?;
        let mut output = BufReader::new(guard.0.stdout.take().context("Missing terminal stdout")?);
        let (ready, hello) = sync_channel(1);
        thread::Builder::new()
            .name("terminal-hello".into())
            .spawn(move || {
                let mut header = [0; 5];
                if output.read_exact(&mut header).is_ok() && header == [b'H', 0, 0, 0, 0] {
                    let _ = ready.send(output);
                }
            })?;
        let output = hello
            .recv_timeout(START_TIMEOUT)
            .context("插件终端握手失败 / Terminal handshake failed")?;
        let (writer, shutdown) = Writer::channel();
        let reader = Reader {
            output,
            writer: writer.clone(),
        };
        let owner = Arc::new(writer.clone());
        let lease = Arc::downgrade(&owner);
        thread::Builder::new()
            .name("terminal-supervisor".into())
            .spawn(move || {
                // A helper can inherit the pipes even after the plugin child dies.
                while let Err(RecvTimeoutError::Timeout) =
                    shutdown.recv_timeout(Duration::from_millis(500))
                {
                    if !matches!(guard.0.try_wait(), Ok(None)) {
                        owner.close(false);
                        break;
                    }
                }
                let until = std::time::Instant::now() + STOP_TIMEOUT;
                while std::time::Instant::now() < until && matches!(guard.0.try_wait(), Ok(None)) {
                    thread::sleep(Duration::from_millis(10));
                }
                drop(guard);
                drop(owner);
            })?;
        thread::Builder::new()
            .name("terminal-input".into())
            .spawn(move || {
                if writer.pump(input).is_err() {
                    writer.close(false);
                }
            })?;
        Ok((Self(reader), lease))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_accept_bounded_unambiguous_frames() -> io::Result<()> {
        for mut bad in [
            &b"O\0\0\0\0"[..],
            b"O\0\x01\0\x01",
            b"O\0\0\0\x02x",
            b"H\0\0\0\0",
            b"C\0\0\0\x01\x02",
            b"X\0\0\0\x04\0",
        ] {
            assert!(decode(&mut bad).is_err());
        }
        let mut bytes = &b"O\0\0\0\x02\0\xffC\0\0\0\x01\0X\0\0\0\x04\xff\xff\xff\xfe"[..];
        assert_eq!(decode(&mut bytes)?, Frame::Output(vec![0, 255]));
        assert_eq!(decode(&mut bytes)?, Frame::Control(false));
        assert_eq!(decode(&mut bytes)?, Frame::Exit(-2));
        Ok(())
    }

    #[test]
    fn read_only_cannot_terminate_after_losing_control() -> io::Result<()> {
        let (writer, _) = Writer::channel();
        writer.control(false);
        writer.close(true);
        let mut out = vec![];
        writer.pump(&mut out)?;
        assert_eq!(out, b"D\0\0\0\0");
        Ok(())
    }

    #[test]
    fn backpressure_is_atomic_and_control_revocation_discards_pending_input() -> io::Result<()> {
        let (writer, shutdown) = Writer::channel();
        assert!(!writer.input(vec![0; MAX_INPUT + 1]));
        assert!(writer.input(vec![1; MAX_INPUT]));
        assert_eq!(writer.queue().packets.len(), MAX_INPUT / MAX_FRAME);
        assert!(!writer.input(vec![1]));
        writer.control(false);
        assert!(!writer.writable() && !writer.input(vec![2]));
        assert!(writer.resize(100, 30) && writer.resize(120, 40));
        writer.control(true);
        assert!(writer.writable());
        assert_eq!(writer.queue().packets.len(), 1);
        assert!(matches!(
            writer.queue().packets.front(),
            Some(Packet::Resize([0, 120, 0, 40]))
        ));
        writer.close(true);
        writer.close(false);
        assert!(shutdown.try_recv().is_ok());
        assert!(!writer.writable() && !writer.resize(20, 20));
        let mut out = vec![];
        writer.pump(&mut out)?;
        assert_eq!(out, b"T\0\0\0\0");
        Ok(())
    }
}

//! Dedicated terminal.provider.v1 child. Never mix this channel with JSON-RPC.
use std::io::{self, Read, Write};

const MAX: usize = 65536;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
}

impl Size {
    fn checked(cols: u16, rows: u16) -> io::Result<Self> {
        if cols == 0 || rows == 0 {
            return Err(invalid());
        }
        Ok(Self { cols, rows })
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum Event {
    Input(Vec<u8>),
    Resize(Size),
    Detach,
    Terminate,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid terminal v1 message")
}

/// Call before starting the normal plugin server. None means normal RPC mode.
pub fn launch() -> io::Result<Option<Launch>> {
    parse(std::env::args().skip(1))
}

pub struct Launch {
    pub command: String,
    pub size: Size,
}

fn parse(mut args: impl Iterator<Item = String>) -> io::Result<Option<Launch>> {
    let Some(mode) = args.next() else {
        return Ok(None);
    };
    if mode != "--clim-terminal-v1" {
        return Err(invalid());
    }
    let command = args.next().ok_or_else(invalid)?;
    let mut dimension = || args.next().and_then(|s| s.parse().ok()).ok_or_else(invalid);
    let size = Size::checked(dimension()?, dimension()?)?;
    if args.next().is_some()
        || !(1..=48).contains(&command.len())
        || !command
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(invalid());
    }
    Ok(Some(Launch { command, size }))
}

impl Launch {
    /// After checking the command ID, acknowledge this session once. The halves
    /// may run on separate threads so a remote backend can produce output at idle.
    pub fn accept(self) -> io::Result<(Reader<io::Stdin>, Writer<io::Stdout>)> {
        let mut writer = Writer(io::stdout());
        writer.frame(b'H', &[])?;
        Ok((Reader(io::stdin()), writer))
    }
}

pub struct Reader<R>(R);

impl<R: Read> Reader<R> {
    /// Clean EOF detaches; a truncated or malformed frame is a protocol error.
    pub fn recv(&mut self) -> io::Result<Event> {
        let mut header = [0; 5];
        match self.0.read_exact(&mut header[..1]) {
            Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(Event::Detach),
            result => result?,
        }
        self.0.read_exact(&mut header[1..])?;
        let [tag, a, b, c, d] = header;
        let length = u32::from_be_bytes([a, b, c, d]) as usize;
        match (tag, length) {
            (b'I', 1..=MAX) => {
                let mut bytes = vec![0; length];
                self.0.read_exact(&mut bytes)?;
                Ok(Event::Input(bytes))
            }
            (b'R', 4) => {
                let mut size = [0; 4];
                self.0.read_exact(&mut size)?;
                let [a, b, c, d] = size;
                Ok(Event::Resize(Size::checked(
                    u16::from_be_bytes([a, b]),
                    u16::from_be_bytes([c, d]),
                )?))
            }
            (b'D', 0) => Ok(Event::Detach),
            (b'T', 0) => Ok(Event::Terminate),
            _ => Err(invalid()),
        }
    }
}

pub struct Writer<W>(W);

impl<W: Write> Writer<W> {
    fn frame(&mut self, tag: u8, payload: &[u8]) -> io::Result<()> {
        self.0.write_all(&[tag])?;
        self.0.write_all(&(payload.len() as u32).to_be_bytes())?;
        self.0.write_all(payload)?;
        self.0.flush()
    }

    pub fn output(&mut self, bytes: impl AsRef<[u8]>) -> io::Result<()> {
        for chunk in bytes.as_ref().chunks(MAX) {
            self.frame(b'O', chunk)?;
        }
        Ok(())
    }

    pub fn set_writable(&mut self, writable: bool) -> io::Result<()> {
        self.frame(b'C', &[u8::from(writable)])
    }

    /// Report actual termination, not a local detach from a persistent session.
    pub fn exit(mut self, code: i32) -> io::Result<()> {
        self.frame(b'X', &code.to_be_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_and_dimensions() {
        assert!(parse(std::iter::empty()).unwrap().is_none());
        let launch = |s: &str| parse(s.split_whitespace().map(str::to_owned));
        let request = launch("--clim-terminal-v1 console 110 29")
            .unwrap()
            .unwrap();
        assert_eq!(request.command, "console");
        assert_eq!(
            request.size,
            Size {
                cols: 110,
                rows: 29
            }
        );
        for bad in [
            "wrong",
            "--clim-terminal-v1 ../x 80 10",
            "--clim-terminal-v1 console 0 12",
            "--clim-terminal-v1 console 10 20 extra",
        ] {
            assert!(launch(bad).is_err());
        }
    }

    #[test]
    fn input_resize_and_close_modes() -> io::Result<()> {
        let mut rx = Reader(&b"I\0\0\0\x02\x00\xffR\0\0\0\x04\x01\0\0\x18D\0\0\0\0"[..]);
        assert_eq!(rx.recv()?, Event::Input(vec![0, 255]));
        assert_eq!(
            rx.recv()?,
            Event::Resize(Size {
                cols: 256,
                rows: 24
            })
        );
        assert_eq!(rx.recv()?, Event::Detach);
        assert_eq!(Reader(&b""[..]).recv()?, Event::Detach);
        assert_eq!(Reader(&b"T\0\0\0\0"[..]).recv()?, Event::Terminate);
        for bad in [
            &b"I\0"[..],
            b"I\0\0\0\x02a",
            b"I\0\0\0\0",
            b"I\0\x01\0\x01",
            b"R\0\0\0\x04\0\0\0\x01",
            b"T\0\0\0\x01",
            b"O\0\0\0\0",
        ] {
            assert!(Reader(bad).recv().is_err());
        }
        Ok(())
    }

    #[test]
    fn output_is_bounded_and_big_endian() -> io::Result<()> {
        let mut bytes = Vec::new();
        let mut tx = Writer(&mut bytes);
        tx.output([])?;
        tx.output(vec![42; MAX + 1])?;
        tx.set_writable(false)?;
        tx.set_writable(true)?;
        tx.exit(-2)?;
        assert_eq!(&bytes[..5], b"O\0\x01\0\0");
        assert_eq!(
            &bytes[5 + MAX..],
            b"O\0\0\0\x01*C\0\0\0\x01\0C\0\0\0\x01\x01X\0\0\0\x04\xff\xff\xff\xfe"
        );
        Ok(())
    }
}

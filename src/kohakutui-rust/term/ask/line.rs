//! The wire to the terminal while it is asked: what is written, and what comes in meanwhile.

use std::io;
use std::time::Duration;

/// What came over the wire.
#[derive(Debug, PartialEq)]
pub enum Heard {
    Bytes(Vec<u8>),
    Nothing,
    /// Something that is no text, and nothing else: it stays there for whoever reads the keys.
    Other,
}

/// Both ends of the wire.
pub trait Line {
    fn say(&mut self, bytes: &[u8]) -> io::Result<()>;
    /// What came next, waiting at most `within`.
    fn hear(&mut self, within: Duration) -> io::Result<Heard>;
    /// The column and row of the cursor, and those behind a line character written there, where
    /// the system knows them.
    fn place(&mut self) -> io::Result<Vec<(u16, u16)>> {
        Ok(Vec::new())
    }
    /// From now on somebody else reads the keys: what is no answer is left where it is.
    fn share(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(unix)]
pub use unix::Tty;
#[cfg(windows)]
pub use windows::Tty;

#[cfg(unix)]
mod unix {
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::os::fd::AsRawFd;
    use std::time::Duration;

    use super::{Heard, Line};

    /// The terminal itself, whatever stdin is.
    pub struct Tty(File);

    impl Tty {
        pub fn open() -> io::Result<Tty> {
            let mut both = std::fs::OpenOptions::new();
            Ok(Tty(both.read(true).write(true).open("/dev/tty")?))
        }

        /// `select`, because `poll` of macOS knows no terminals.
        fn waits(&self, within: Duration) -> bool {
            let fd = self.0.as_raw_fd();
            if fd as usize >= libc::FD_SETSIZE {
                return false;
            }
            let mut left = libc::timeval {
                tv_sec: within.as_secs() as _,
                tv_usec: within.subsec_micros() as _,
            };
            // SAFETY: the set holds one descriptor, open as long as `self` and below its size
            unsafe {
                let mut set: libc::fd_set = std::mem::zeroed();
                libc::FD_SET(fd, &mut set);
                let none = std::ptr::null_mut();
                libc::select(fd + 1, &mut set, none, none, &mut left) > 0
            }
        }
    }

    impl Line for Tty {
        fn say(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.0.write_all(bytes)?;
            self.0.flush()
        }

        fn hear(&mut self, within: Duration) -> io::Result<Heard> {
            if !self.waits(within) {
                return Ok(Heard::Nothing);
            }
            let mut some = [0; 1024];
            match self.0.read(&mut some)? {
                0 => Err(io::ErrorKind::UnexpectedEof.into()),
                n => Ok(Heard::Bytes(some[..n].to_vec())),
            }
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::io;
    use std::time::Duration;

    use crossterm::cursor::position;
    use crossterm_winapi::Handle;
    use winapi::shared::winerror::WAIT_TIMEOUT;
    use winapi::um::consoleapi::ReadConsoleInputW;
    use winapi::um::synchapi::WaitForSingleObject;
    use winapi::um::wincon::{PeekConsoleInputW, WriteConsoleInputW};
    use winapi::um::wincontypes::{INPUT_RECORD, KEY_EVENT};

    use super::super::super::out::TtyOut;
    use super::{Heard, Line};

    /// How many records are read at a time.
    const RECORDS: usize = 128;

    /// The console: an answer comes as keys nobody pressed, one for each character.
    pub struct Tty {
        out: TtyOut,
        keys: Handle,
        /// What came that is no character of an answer: put back once the line is shared.
        others: Vec<INPUT_RECORD>,
        shared: bool,
    }

    // SAFETY: the records are plain values, and a console handle belongs to no thread
    unsafe impl Send for Tty {}

    impl Tty {
        pub fn open() -> io::Result<Tty> {
            Ok(Tty {
                out: TtyOut::open()?,
                keys: Handle::current_in_handle()?,
                others: Vec::new(),
                shared: false,
            })
        }

        /// The records that wait, at most `RECORDS`: taken out, or only looked at.
        fn records(&self, look: bool) -> io::Result<Vec<INPUT_RECORD>> {
            let read = if look {
                PeekConsoleInputW
            } else {
                ReadConsoleInputW
            };
            // SAFETY: all of an INPUT_RECORD may be zero, there is room for `RECORDS` of them, and
            // the handle is open as long as `self`
            unsafe {
                let mut records: [INPUT_RECORD; RECORDS] = std::mem::zeroed();
                let mut got = 0;
                if read(*self.keys, records.as_mut_ptr(), RECORDS as u32, &mut got) == 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(records[..got as usize].to_vec())
            }
        }
    }

    /// What a record is to an answer.
    enum Record {
        Byte(u8),
        /// The release of a key nobody pressed.
        Nothing,
        Other,
    }

    /// A key someone pressed has a key code, a character of an answer has none.
    fn known(record: &INPUT_RECORD) -> Record {
        if record.EventType != KEY_EVENT {
            return Record::Other;
        }
        // SAFETY: the type says which part of the union is set
        let (down, key, unit) = unsafe {
            let key = record.Event.KeyEvent();
            (key.bKeyDown != 0, key.wVirtualKeyCode, *key.uChar.UnicodeChar())
        };
        match (key, u8::try_from(unit)) {
            (0, Ok(_)) if !down => Record::Nothing,
            (0, Ok(byte)) if byte != 0 => Record::Byte(byte),
            _ => Record::Other,
        }
    }

    impl Line for Tty {
        fn say(&mut self, bytes: &[u8]) -> io::Result<()> {
            use std::io::Write;
            self.out.write_all(bytes)?;
            self.out.flush()
        }

        fn hear(&mut self, within: Duration) -> io::Result<Heard> {
            // SAFETY: the handle is open as long as `self`
            if unsafe { WaitForSingleObject(*self.keys, within.as_millis() as u32) } == WAIT_TIMEOUT
            {
                return Ok(Heard::Nothing);
            }
            if self.shared {
                let waits = self.records(true)?;
                let has = |what: fn(&Record) -> bool| waits.iter().map(known).any(|r| what(&r));
                if has(|r| matches!(r, Record::Other)) && !has(|r| matches!(r, Record::Byte(_))) {
                    return Ok(Heard::Other);
                }
            }
            let mut heard = Vec::new();
            for record in self.records(false)? {
                match known(&record) {
                    Record::Byte(byte) => heard.push(byte),
                    Record::Nothing => {}
                    Record::Other => self.others.push(record),
                }
            }
            if self.shared {
                // who reads the keys may go on to the next one: no answer stands among them
                self.put_back()?;
            }
            Ok(Heard::Bytes(heard))
        }

        fn place(&mut self) -> io::Result<Vec<(u16, u16)>> {
            let before = position()?;
            self.say("\x1b7─".as_bytes())?;
            let behind = position();
            self.say(b"\x1b8\x1b[K")?;
            Ok(vec![before, behind?])
        }

        fn share(&mut self) -> io::Result<()> {
            self.shared = true;
            self.put_back()
        }
    }

    impl Tty {
        fn put_back(&mut self) -> io::Result<()> {
            let (count, mut written) = (self.others.len() as u32, 0);
            // SAFETY: `others` holds `count` records
            if count > 0
                && unsafe {
                    WriteConsoleInputW(*self.keys, self.others.as_ptr(), count, &mut written)
                } == 0
            {
                return Err(io::Error::last_os_error());
            }
            self.others.clear();
            Ok(())
        }
    }
}

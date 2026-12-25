//! The wire to the terminal while it is asked: what is written, and what comes in meanwhile.

use std::io;
use std::time::Duration;

/// Both ends of the wire.
pub(in crate::term) trait Line {
    fn say(&mut self, bytes: &[u8]) -> io::Result<()>;
    /// What came next, waiting at most `within`; None when nothing did.
    fn hear(&mut self, within: Duration) -> io::Result<Option<Vec<u8>>>;
    /// Gives the system back what came and could not be heard.
    fn put_back(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(unix)]
pub(in crate::term) use unix::Tty;
#[cfg(windows)]
pub(in crate::term) use windows::Tty;

#[cfg(unix)]
mod unix {
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::os::fd::AsRawFd;
    use std::time::Duration;

    use super::Line;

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

        fn hear(&mut self, within: Duration) -> io::Result<Option<Vec<u8>>> {
            if !self.waits(within) {
                return Ok(None);
            }
            let mut some = [0; 1024];
            let n = self.0.read(&mut some)?;
            Ok((n > 0).then(|| some[..n].to_vec()))
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::io;
    use std::time::Duration;

    use crossterm_winapi::Handle;
    use winapi::shared::winerror::WAIT_TIMEOUT;
    use winapi::um::consoleapi::ReadConsoleInputW;
    use winapi::um::synchapi::WaitForSingleObject;
    use winapi::um::wincon::WriteConsoleInputW;
    use winapi::um::wincontypes::{INPUT_RECORD, KEY_EVENT};

    use super::super::super::out::TtyOut;
    use super::Line;

    /// The console: an answer comes as keys nobody pressed, one for each character.
    pub struct Tty {
        out: TtyOut,
        keys: Handle,
        /// What came that is no character of an answer: put back at the end.
        others: Vec<INPUT_RECORD>,
    }

    impl Tty {
        pub fn open() -> io::Result<Tty> {
            Ok(
                Tty {
                    out: TtyOut::open()?,
                    keys: Handle::current_in_handle()?,
                    others: Vec::new(),
                },
            )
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

        fn hear(&mut self, within: Duration) -> io::Result<Option<Vec<u8>>> {
            // SAFETY: the handle is open as long as `self`
            if unsafe { WaitForSingleObject(*self.keys, within.as_millis() as u32) } == WAIT_TIMEOUT
            {
                return Ok(None);
            }
            // SAFETY: all of an INPUT_RECORD may be zero, and there is room for 128 of them
            let (records, read) = unsafe {
                let mut records: [INPUT_RECORD; 128] = std::mem::zeroed();
                let mut read = 0;
                if ReadConsoleInputW(*self.keys, records.as_mut_ptr(), 128, &mut read) == 0 {
                    return Err(io::Error::last_os_error());
                }
                (records, read as usize)
            };
            let mut heard = Vec::new();
            for record in &records[..read] {
                match known(record) {
                    Record::Byte(byte) => heard.push(byte),
                    Record::Nothing => {}
                    Record::Other => self.others.push(*record),
                }
            }
            Ok(Some(heard))
        }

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

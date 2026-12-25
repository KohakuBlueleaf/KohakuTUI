//! Terminal restore of last resort: a panic hook, `reset_terminal` for a terminal left raw, and
//! what a fatal signal writes (`signals`).

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Once;

use super::ask::Keyboard;
use super::out::TtyOut;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static FULLSCREEN: AtomicBool = AtomicBool::new(false);
static HOOK: Once = Once::new();
/// How the terminal was asked to tell keys apart: 1 kitty's way, 2 xterm's.
static KEYS: AtomicU8 = AtomicU8::new(0);

/// End synchronized output, reset the scroll region, show the cursor, stop bracketed paste and
/// mouse reports, and reset colors. Resetting the scroll region homes the cursor: position it
/// afterwards.
pub(crate) fn restore_bytes() -> &'static [u8] {
    b"\x1b[?2026l\x1b[r\x1b[?25h\x1b[?2004l\x1b[?1004l\
      \x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[0m"
}

/// Leaves the alternate screen; only sent when it is (or may be) active, because it also
/// restores a saved cursor position.
const LEAVE_ALT: &[u8] = b"\x1b[?1049l";

/// Records whether a raw-mode terminal is open, so the panic hook knows to restore it.
pub(crate) fn mark_active(active: bool) {
    ACTIVE.store(active, Ordering::SeqCst);
}

/// Asks for keys that are told apart (kitty: an entry of its own on the stack of the screen).
pub(super) fn keys_on(way: Option<Keyboard>) -> &'static [u8] {
    match way {
        Some(Keyboard::Kitty) => b"\x1b[>1u",
        Some(Keyboard::Xterm) => b"\x1b[>4;1m",
        None => b"",
    }
}

pub(super) fn keys_off(way: Option<Keyboard>) -> &'static [u8] {
    match way {
        Some(Keyboard::Kitty) => b"\x1b[<u",
        Some(Keyboard::Xterm) => b"\x1b[>4;0m",
        None => b"",
    }
}

/// Records which of the two is on, for a restore that knows nothing else.
pub(super) fn mark_keys(way: Option<Keyboard>) {
    let n = match way {
        None => 0,
        Some(Keyboard::Kitty) => 1,
        Some(Keyboard::Xterm) => 2,
    };
    KEYS.store(n, Ordering::SeqCst);
}

fn marked_keys() -> Option<Keyboard> {
    match KEYS.load(Ordering::SeqCst) {
        1 => Some(Keyboard::Kitty),
        2 => Some(Keyboard::Xterm),
        _ => None,
    }
}

/// Records whether the alternate screen is in use.
pub(crate) fn mark_fullscreen(on: bool) {
    FULLSCREEN.store(on, Ordering::SeqCst);
}

/// What puts the terminal back when there is no time for more than writing bytes.
#[cfg(unix)]
pub(super) fn last_bytes() -> [&'static [u8]; 5] {
    let keys = keys_off(marked_keys());
    let (of_alt, alt): (&[u8], &[u8]) = if FULLSCREEN.load(Ordering::SeqCst) {
        (keys, LEAVE_ALT)
    } else {
        (b"", b"")
    };
    [of_alt, alt, keys, restore_bytes(), b"\r\n"]
}

/// The Windows console's input mode while the mouse is captured, and the way back.
#[cfg(windows)]
pub(super) mod console {
    use std::io;
    use std::sync::atomic::{AtomicU32, Ordering};

    use crossterm_winapi::{ConsoleMode, Handle};

    const MOUSE_INPUT: u32 = 0x0010;
    /// The console's own mouse selection; it takes the mouse away from the program.
    const QUICK_EDIT: u32 = 0x0040;
    const EXTENDED_FLAGS: u32 = 0x0080;

    /// The mode before capture (0: none, no console has it).
    static SAVED: AtomicU32 = AtomicU32::new(0);

    fn input() -> io::Result<ConsoleMode> {
        Ok(ConsoleMode::from(Handle::current_in_handle()?))
    }

    /// Only the mouse bits change; every other input flag is kept.
    pub fn capture() -> io::Result<()> {
        let mode = input()?.mode()?;
        input()?.set_mode((mode | MOUSE_INPUT | EXTENDED_FLAGS) & !QUICK_EDIT)?;
        SAVED.store(mode, Ordering::SeqCst);
        Ok(())
    }

    /// The exact mode from before `capture`, if it is on.
    pub fn release() -> io::Result<()> {
        match SAVED.swap(0, Ordering::SeqCst) {
            0 => Ok(()),
            mode => input()?.set_mode(mode | EXTENDED_FLAGS),
        }
    }

    /// Selection by mouse as consoles start with, after a program that ended without `release`.
    pub fn reset() -> io::Result<()> {
        let mode = input()?.mode()?;
        input()?.set_mode(mode | EXTENDED_FLAGS | QUICK_EDIT)
    }
}

fn restore(leave_alt: bool, keys: &[u8]) {
    // first: the saved mode is one of raw mode, which ends next
    #[cfg(windows)]
    let _ = console::release();
    let _ = crossterm::terminal::disable_raw_mode();
    if let Ok(mut tty) = TtyOut::open() {
        if leave_alt {
            let _ = tty.write_all(keys);
            let _ = tty.write_all(LEAVE_ALT);
        }
        let _ = tty.write_all(keys);
        let _ = tty.write_all(restore_bytes());
        let _ = tty.write_all(b"\r\n");
        let _ = tty.flush();
    }
    ACTIVE.store(false, Ordering::SeqCst);
    FULLSCREEN.store(false, Ordering::SeqCst);
}

/// Restores a terminal left raw or on the alternate screen; for `python -m kohakutui reset`.
pub fn reset_terminal() {
    // whatever the program that left it had asked for
    let all = [
        keys_off(Some(Keyboard::Kitty)),
        keys_off(Some(Keyboard::Xterm)),
    ]
    .concat();
    restore(true, &all);
    #[cfg(windows)]
    let _ = console::reset();
}

/// Restores an open terminal before any panic message is printed.
pub fn install_panic_hook() {
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if ACTIVE.load(Ordering::SeqCst) {
                restore(FULLSCREEN.load(Ordering::SeqCst), keys_off(marked_keys()));
            }
            previous(info);
        }));
    });
}

//! Restoring the terminal when a signal ends the process (Unix).
//!
//! A signal nobody handles would leave the shell raw, on the alternate screen and flooded with
//! mouse reports. While a terminal is open, handlers sit where the default action is to die:
//! they put the terminal back and let the signal do what it does. A handler the application has
//! or installs later is left alone.

use std::io;
use std::sync::atomic::{AtomicI32, AtomicPtr, Ordering};

use super::guard;

const FATAL: [libc::c_int; 8] = [
    libc::SIGTERM,
    libc::SIGHUP,
    libc::SIGQUIT,
    libc::SIGABRT,
    libc::SIGSEGV,
    libc::SIGBUS,
    libc::SIGILL,
    libc::SIGFPE,
];

/// The terminal device, its settings before raw mode, and the process they belong to (a forked
/// child inherits the handlers but not the terminal).
static TTY: AtomicI32 = AtomicI32::new(-1);
static COOKED: AtomicPtr<libc::termios> = AtomicPtr::new(std::ptr::null_mut());
static OWNER: AtomicI32 = AtomicI32::new(0);

fn handler() -> libc::sighandler_t {
    on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t
}

extern "C" fn on_signal(sig: libc::c_int) {
    // SAFETY: only async-signal-safe calls (getpid, write, tcsetattr, sigaction, raise), on
    // values stored before the handler was installed
    unsafe {
        let fd = TTY.load(Ordering::SeqCst);
        if fd >= 0 && libc::getpid() == OWNER.load(Ordering::SeqCst) {
            for bytes in guard::last_bytes() {
                libc::write(fd, bytes.as_ptr().cast(), bytes.len());
            }
            let cooked = COOKED.load(Ordering::SeqCst);
            if !cooked.is_null() {
                libc::tcsetattr(fd, libc::TCSANOW, cooked);
            }
        }
        set(sig, libc::SIG_DFL);
        // delivered again when this handler returns, now with the default action
        libc::raise(sig);
    }
}

unsafe fn set(sig: libc::c_int, to: libc::sighandler_t) {
    let mut action: libc::sigaction = std::mem::zeroed();
    action.sa_sigaction = to;
    action.sa_flags = libc::SA_ONSTACK;
    libc::sigemptyset(&mut action.sa_mask);
    libc::sigaction(sig, &action, std::ptr::null_mut());
}

unsafe fn current(sig: libc::c_int) -> libc::sighandler_t {
    let mut action: libc::sigaction = std::mem::zeroed();
    libc::sigaction(sig, std::ptr::null(), &mut action);
    action.sa_sigaction
}

/// Remembers the terminal as it is now (before raw mode) and installs the handlers.
pub(super) fn install() -> io::Result<()> {
    // SAFETY: plain libc calls on values owned here; the settings are leaked once per open, so
    // a handler never reads freed memory
    unsafe {
        let fd = libc::open(c"/dev/tty".as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut cooked: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(fd, &mut cooked) == 0 {
            COOKED.store(Box::into_raw(Box::new(cooked)), Ordering::SeqCst);
        }
        OWNER.store(libc::getpid(), Ordering::SeqCst);
        let old = TTY.swap(fd, Ordering::SeqCst);
        if old >= 0 {
            libc::close(old);
        }
        for sig in FATAL {
            if current(sig) == libc::SIG_DFL {
                set(sig, handler());
            }
        }
    }
    Ok(())
}

/// Gives the signals back their default action.
pub(super) fn uninstall() {
    // SAFETY: as in `install`; only handlers installed there are replaced
    unsafe {
        for sig in FATAL {
            if current(sig) == handler() {
                set(sig, libc::SIG_DFL);
            }
        }
        let fd = TTY.swap(-1, Ordering::SeqCst);
        if fd >= 0 {
            libc::close(fd);
        }
    }
}

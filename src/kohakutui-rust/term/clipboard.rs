//! Putting text on the clipboard, and knowing where it went.
//!
//! On the machine the user sits at, the system's own clipboard is written, which can be checked.
//! Over SSH, or without a clipboard tool, the terminal is asked instead (OSC 52); it never
//! answers, so that text is only ever *sent*. Under tmux the text also goes to a tmux buffer,
//! and tmux passes it on to the terminal.

use std::io::{self, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::proto::CopyTo;

/// How long a clipboard tool may take.
const TOOL_TIMEOUT: Duration = Duration::from_secs(5);
/// GNU screen drops longer control strings.
const SCREEN_CHUNK: usize = 700;

/// The ways to the user's clipboard from here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Clipboard {
    /// The system clipboard may be used: this is the user's own machine.
    native: bool,
    /// Commands that put their input on it, in the order tried.
    tools: Vec<Tool>,
    tmux: bool,
    /// GNU screen passes a control string on only inside another one.
    screen: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Tool {
    argv: &'static [&'static str],
    /// The same for the selection a middle click pastes, where there is one.
    primary: Option<&'static [&'static str]>,
    /// It belongs to Windows, where lines end in CRLF.
    windows: bool,
}

/// Windows' clipboard from WSL. (`clip.exe` guesses its input's encoding, wrongly for much
/// Chinese text, and keeps a byte order mark as part of the text.)
const POWERSHELL: &[&str] = &[
    "powershell.exe",
    "-NoProfile",
    "-NonInteractive",
    "-Command",
    "$r = New-Object IO.StreamReader([Console]::OpenStandardInput(), [Text.Encoding]::UTF8); \
     Set-Clipboard -Value $r.ReadToEnd()",
];

const fn tool(argv: &'static [&'static str]) -> Tool {
    Tool { argv, primary: None, windows: false }
}

/// The clipboard commands of this system, given which variables are set.
fn tools(set: &impl Fn(&str) -> bool) -> Vec<Tool> {
    if cfg!(windows) {
        return Vec::new();
    }
    if cfg!(target_os = "macos") {
        return vec![tool(&["pbcopy"])];
    }
    let mut out = Vec::new();
    if set("WSL_DISTRO_NAME") || set("WSL_INTEROP") {
        out.push(Tool { argv: POWERSHELL, primary: None, windows: true });
    }
    if set("WAYLAND_DISPLAY") {
        out.push(Tool { primary: Some(&["wl-copy", "--primary"]), ..tool(&["wl-copy"]) });
    }
    if set("DISPLAY") {
        out.push(Tool {
            primary: Some(&["xclip", "-selection", "primary"]),
            ..tool(&["xclip", "-selection", "clipboard"])
        });
        out.push(Tool {
            primary: Some(&["xsel", "--primary", "--input"]),
            ..tool(&["xsel", "--clipboard", "--input"])
        });
    }
    if set("TERMUX_VERSION") {
        out.push(tool(&["termux-clipboard-set"]));
    }
    out
}

impl Clipboard {
    /// The ways from this process, by its environment. `KOHAKUTUI_CLIPBOARD` overrides it:
    /// `osc52` only asks the terminal, `native` uses the system clipboard over SSH too.
    pub fn detect() -> Clipboard {
        let forced = std::env::var("KOHAKUTUI_CLIPBOARD").unwrap_or_default();
        Clipboard::from_env(&forced, &|name| std::env::var_os(name).is_some_and(|v| !v.is_empty()))
    }

    fn from_env(forced: &str, set: &impl Fn(&str) -> bool) -> Clipboard {
        let remote = set("SSH_CONNECTION") || set("SSH_CLIENT") || set("SSH_TTY");
        let native = match forced {
            "native" => true,
            "osc52" => false,
            _ => !remote,
        };
        let tmux = set("TMUX");
        Clipboard {
            native,
            tools: if native { tools(set) } else { Vec::new() },
            tmux: tmux && forced != "osc52",
            screen: set("STY") && !tmux,
        }
    }

    /// Copies `text` without the terminal; None when it has to be asked (`ask`). Blocks for as
    /// long as another program holds the clipboard or a tool takes, up to a few seconds. Text
    /// the user `selected` can be pasted by a middle click too.
    pub fn put(&self, text: &str, selected: bool) -> Option<CopyTo> {
        // tmux also when the system clipboard took it: the session may be watched from elsewhere
        let tmux = self.tmux
            && (feed(&["tmux", "load-buffer", "-w", "-"], text.as_bytes())
                || feed(&["tmux", "load-buffer", "-"], text.as_bytes()));
        if self.native && (put_system(text) || self.tools.iter().any(|t| t.run(text, selected))) {
            return Some(CopyTo::Clipboard);
        }
        tmux.then_some(CopyTo::Tmux)
    }

    /// The bytes that ask the terminal to take `text`.
    pub fn ask(&self, text: &str) -> Vec<u8> {
        let seq = format!("\x1b]52;c;{}\x07", base64(text.as_bytes()));
        if !self.screen {
            return seq.into_bytes();
        }
        seq.as_bytes()
            .chunks(SCREEN_CHUNK)
            .flat_map(|part| [b"\x1bP", part, b"\x1b\\"].concat())
            .collect()
    }
}

impl Tool {
    fn run(&self, text: &str, selected: bool) -> bool {
        if self.windows {
            return feed(self.argv, crlf(text).as_bytes());
        }
        let done = feed(self.argv, text.as_bytes());
        if let Some(primary) = self.primary.filter(|_| done && selected) {
            feed(primary, text.as_bytes());
        }
        done
    }
}

/// Runs `argv` with `input` on its stdin; whether it ended well in time.
fn feed(argv: &[&str], input: &[u8]) -> bool {
    let mut cmd = Command::new(argv[0]);
    cmd.args(&argv[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // pbcopy reads its input in the locale's encoding
    if cfg!(target_os = "macos") {
        cmd.env("LC_ALL", "en_US.UTF-8");
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // a tool that stays to serve the text must not get the terminal's ctrl+c
        cmd.process_group(0);
    }
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };

    // written on a thread of its own: a tool that does not read must not hold this one
    let stdin = child.stdin.take();
    let bytes = input.to_vec();
    let writer =
        std::thread::spawn(move || stdin.is_some_and(|mut pipe| pipe.write_all(&bytes).is_ok()));
    let until = Instant::now() + TOOL_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success() && writer.join().unwrap_or(false),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// `text` with the line ends Windows programs expect.
fn crlf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

#[cfg(not(windows))]
fn put_system(_text: &str) -> bool {
    false
}

/// Writes the Windows clipboard, waiting a little while another program has it open.
#[cfg(windows)]
fn put_system(text: &str) -> bool {
    use winapi::um::winuser::{CloseClipboard, OpenClipboard};

    let units: Vec<u16> = crlf(text)
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    for _ in 0..20 {
        // SAFETY: opened without a window and closed below, on this thread
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            let done = set_text(&units);
            // SAFETY: this thread opened it
            unsafe { CloseClipboard() };
            return done;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    false
}

/// Puts zero-terminated UTF-16 on the open clipboard.
#[cfg(windows)]
fn set_text(units: &[u16]) -> bool {
    use winapi::um::winbase::{GlobalAlloc, GlobalFree, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use winapi::um::winuser::{EmptyClipboard, SetClipboardData, CF_UNICODETEXT};

    // SAFETY: the block holds `units` and is locked while written; the clipboard owns it once
    // SetClipboardData succeeds, and it is freed here when it does not
    unsafe {
        let block = GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of_val(units));
        if block.is_null() {
            return false;
        }
        let to = GlobalLock(block).cast::<u16>();
        if to.is_null() {
            GlobalFree(block);
            return false;
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), to, units.len());
        GlobalUnlock(block);
        if EmptyClipboard() == 0 || SetClipboardData(CF_UNICODETEXT, block).is_null() {
            GlobalFree(block);
            return false;
        }
    }
    true
}

/// Writes `ask`'s bytes.
pub(super) fn send(out: &mut impl Write, clipboard: &Clipboard, text: &str) -> io::Result<()> {
    out.write_all(&clipboard.ask(text))?;
    out.flush()
}

/// Standard base64 with padding.
fn base64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;

    fn env(names: &'static [&'static str]) -> impl Fn(&str) -> bool {
        move |n| names.contains(&n)
    }

    #[test]
    fn base64_encodes_like_rfc_4648() {
        for (raw, enc) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(raw.as_bytes()), enc);
        }
    }

    #[test]
    fn a_remote_session_only_asks_the_terminal() {
        let c = Clipboard::from_env("", &env(&["SSH_CONNECTION", "DISPLAY", "WAYLAND_DISPLAY"]));
        assert_eq!(c, Clipboard::default());
        assert_eq!(c.put("x", true), None, "nothing here can know it was copied");
        assert_eq!(c.ask("foo"), b"\x1b]52;c;Zm9v\x07");
        assert!(Clipboard::from_env("native", &env(&["SSH_TTY"])).native);
        assert_eq!(Clipboard::from_env("osc52", &env(&["TMUX"])), Clipboard::default());
    }

    #[test]
    fn gnu_screen_gets_the_request_in_wrapped_chunks() {
        let c = Clipboard::from_env("osc52", &env(&["STY"]));
        let bytes = c.ask(&"x".repeat(2000));
        let text = String::from_utf8(bytes).unwrap();
        let parts: Vec<&str> = text.split_terminator("\x1b\\").collect();
        assert!(parts.len() > 2 && parts.iter().all(|p| p.starts_with("\x1bP")));
        let inner: String = parts.iter().map(|p| &p[2..]).collect();
        assert_eq!(inner, format!("\x1b]52;c;{}\x07", base64("x".repeat(2000).as_bytes())));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn the_tools_follow_the_display_in_use() {
        let of = |names| -> Vec<_> {
            let c = Clipboard::from_env("", &env(names));
            c.tools.iter().map(|t| t.argv[0]).collect()
        };
        assert_eq!(of(&["WAYLAND_DISPLAY", "DISPLAY"]), ["wl-copy", "xclip", "xsel"]);
        assert_eq!(of(&["WSL_DISTRO_NAME"]), ["powershell.exe"]);
        assert!(of(&[]).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_tool_that_fails_or_hangs_is_not_a_copy() {
        assert!(feed(&["cat"], b"text"));
        assert!(!feed(&["false"], b"text"));
        assert!(!feed(&["no-such-clipboard-tool"], b"text"));
        assert!(!feed(&["sleep", "30"], b"text"));
    }
}

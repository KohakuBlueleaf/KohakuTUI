//! Keys out of the bytes a terminal sends, for the time in which its answers come among them.
//!
//! crossterm reads the keys at all other times. Reports of the mouse are left out.

use std::collections::VecDeque;

use crossterm::event::{KeyCode, KeyModifiers};

use super::meta::{held, named};
use super::InputEv;
use crate::widgets::Input;

const PASTE: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

/// Reads keys from whole sequences.
#[derive(Debug, Default)]
pub(super) struct Bytes {
    /// A paste or a character whose end has not come.
    waiting: Vec<u8>,
}

impl Bytes {
    /// Puts what `bytes` stand for at the end of `keys`.
    pub fn read(&mut self, bytes: &[u8], keys: &mut VecDeque<InputEv>) {
        self.waiting.extend(bytes);
        let mut at = 0;
        while at < self.waiting.len() {
            let Some((ev, len)) = first(&self.waiting[at..]) else {
                break;
            };
            keys.extend(ev);
            at += len;
        }
        self.waiting.drain(..at);
    }
}

fn key(code: KeyCode, mods: KeyModifiers) -> InputEv {
    InputEv::Input(Input::Key { code, mods, pasted: false })
}

/// What stands first, if that is anything, and how long it is; None while its end is missing.
fn first(bytes: &[u8]) -> Option<(Option<InputEv>, usize)> {
    if let Some(text) = bytes.strip_prefix(PASTE) {
        let end = text.windows(PASTE_END.len()).position(|w| w == PASTE_END)?;
        let text = String::from_utf8_lossy(&text[..end]).into_owned();
        let len = PASTE.len() + end + PASTE_END.len();
        return Some((Some(InputEv::Input(Input::Paste(text))), len));
    }
    match bytes {
        [0x1b, b'[' | b'O', rest @ ..] if !rest.is_empty() => {
            let end = rest.iter().position(|b| (0x40..=0x7e).contains(b));
            Some(match end {
                Some(end) => (sequence(&rest[..end], rest[end]), 3 + end),
                None => (None, bytes.len()),
            })
        }
        [0x1b, next, ..] if *next != 0x1b => {
            let (ev, len) = one(&bytes[1..])?;
            let with_alt = ev.map(|(code, mods)| key(code, mods | KeyModifiers::ALT));
            Some((with_alt, 1 + len))
        }
        _ => {
            let (ev, len) = one(bytes)?;
            Some((ev.map(|(code, mods)| key(code, mods)), len))
        }
    }
}

/// The key one character stands for.
fn one(bytes: &[u8]) -> Option<(Option<(KeyCode, KeyModifiers)>, usize)> {
    let ctrl = |c: u8| (KeyCode::Char(char::from(c)), KeyModifiers::CONTROL);
    let plain = |code| (code, KeyModifiers::NONE);
    let known = match bytes[0] {
        0x1b => plain(KeyCode::Esc),
        b'\r' => plain(KeyCode::Enter),
        b'\t' => plain(KeyCode::Tab),
        0x7f => plain(KeyCode::Backspace),
        0 => ctrl(b' '),
        c @ 0x01..=0x1a => ctrl(c - 1 + b'a'),
        c @ 0x1c..=0x1f => ctrl(c - 0x1c + b'4'),
        _ => return character(bytes),
    };
    Some((Some(known), 1))
}

fn character(bytes: &[u8]) -> Option<(Option<(KeyCode, KeyModifiers)>, usize)> {
    let some = &bytes[..bytes.len().min(4)];
    let valid = match std::str::from_utf8(some) {
        Ok(text) => text,
        Err(e) if e.valid_up_to() > 0 => {
            std::str::from_utf8(&some[..e.valid_up_to()]).unwrap_or_default()
        }
        Err(e) if e.error_len().is_none() => return None,
        Err(_) => "",
    };
    let Some(c) = valid.chars().next() else {
        return Some((None, 1));
    };
    let mods = if c.is_uppercase() {
        KeyModifiers::SHIFT
    } else {
        KeyModifiers::NONE
    };
    Some((Some((KeyCode::Char(c), mods)), c.len_utf8()))
}

/// What the sequence with `body` and the last byte `last` stands for.
fn sequence(body: &[u8], last: u8) -> Option<InputEv> {
    let body = std::str::from_utf8(body).ok()?;
    match (body, last) {
        ("", b'I') => return Some(InputEv::Focus(true)),
        ("", b'O') => return Some(InputEv::Focus(false)),
        ("", b'Z') => return Some(key(KeyCode::BackTab, KeyModifiers::SHIFT)),
        _ => {}
    }
    let mut numbers = body.split(';');
    let first = numbers.next().unwrap_or_default();
    let mods = held(numbers.next());
    let code = named(char::from(last), first).or(match (last, first.parse()) {
        (b'P'..=b'S', _) => Some(KeyCode::F(last - b'P' + 1)),
        (b'~', Ok(n @ 11..=15)) => Some(KeyCode::F(n - 10)),
        (b'~', Ok(n @ 17..=21)) => Some(KeyCode::F(n - 11)),
        (b'~', Ok(n @ 23..=24)) => Some(KeyCode::F(n - 12)),
        _ => None,
    })?;
    Some(key(code, mods))
}

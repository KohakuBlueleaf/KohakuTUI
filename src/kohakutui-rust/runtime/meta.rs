//! Puts keys together that a terminal sent with an Esc in front.
//!
//! Terminal of macOS, with Option as the Meta key, and others send Alt and an arrow as Esc and
//! the sequence of the arrow. crossterm reads that as Esc and then its rest as text.

use std::collections::VecDeque;
use std::io;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyModifiers};

use super::pasting::Source;
use super::InputEv;
use crate::widgets::Input;

/// The rest of a sequence comes in one piece with its beginning.
const REST: Duration = Duration::from_millis(5);
/// More characters than this has no key.
const LONGEST: usize = 8;

/// A `Source` whose keys with an Esc in front are keys with Alt.
pub(crate) struct Meta<S> {
    source: S,
    /// Read already, behind an Esc that was one.
    ahead: VecDeque<InputEv>,
}

impl<S: Source> Meta<S> {
    pub fn new(source: S) -> Self {
        Meta { source, ahead: VecDeque::new() }
    }

    /// The key whose sequence follows an Esc; what was read of anything else is kept.
    fn key_behind(&mut self) -> io::Result<Option<InputEv>> {
        let mut rest = String::new();
        let mut within = Duration::ZERO;
        while rest.len() < LONGEST {
            let Some(ev) = self.source.next(within)? else {
                break;
            };
            let c = text(&ev);
            self.ahead.push_back(ev);
            let Some(c) = c else { break };
            rest.push(c);
            within = REST;

            match read(&rest) {
                Rest::Key(code, mods) => {
                    self.ahead.clear();
                    return Ok(Some(InputEv::Input(Input::Key { code, mods, pasted: false })));
                }
                Rest::More => {}
                Rest::None => break,
            }
        }
        Ok(None)
    }
}

impl<S: Source> Source for Meta<S> {
    fn now(&self) -> Instant {
        self.source.now()
    }

    fn next(&mut self, within: Duration) -> io::Result<Option<InputEv>> {
        if let Some(ev) = self.ahead.pop_front() {
            return Ok(Some(ev));
        }
        let Some(ev) = self.source.next(within)? else {
            return Ok(None);
        };
        if is_esc(&ev) {
            if let Some(key) = self.key_behind()? {
                return Ok(Some(key));
            }
        }
        Ok(Some(ev))
    }
}

fn is_esc(ev: &InputEv) -> bool {
    matches!(ev, InputEv::Input(Input::Key { code: KeyCode::Esc, mods, .. }) if mods.is_empty())
}

/// The character a key wrote.
fn text(ev: &InputEv) -> Option<char> {
    match ev {
        InputEv::Input(Input::Key { code: KeyCode::Char(c), mods, .. })
            if (*mods - KeyModifiers::SHIFT).is_empty() && c.is_ascii() =>
        {
            Some(*c)
        }
        _ => None,
    }
}

/// What the characters behind an Esc come to.
enum Rest {
    Key(KeyCode, KeyModifiers),
    More,
    None,
}

fn read(rest: &str) -> Rest {
    let Some(inner) = rest.strip_prefix(['[', 'O']) else {
        return Rest::None;
    };
    let Some(last) = inner.chars().last() else {
        return Rest::More;
    };
    if last.is_ascii_digit() || last == ';' {
        return Rest::More;
    }

    let mut numbers = inner[..inner.len() - 1].split(';');
    match named(last, numbers.next().unwrap_or_default()) {
        Some(code) => Rest::Key(code, held(numbers.next()) | KeyModifiers::ALT),
        None => Rest::None,
    }
}

/// The key whose sequence ends with `last` and has `first` as its first number.
pub(super) fn named(last: char, first: &str) -> Option<KeyCode> {
    Some(match (last, first) {
        ('A', _) => KeyCode::Up,
        ('B', _) => KeyCode::Down,
        ('C', _) => KeyCode::Right,
        ('D', _) => KeyCode::Left,
        ('H', _) | ('~', "1" | "7") => KeyCode::Home,
        ('F', _) | ('~', "4" | "8") => KeyCode::End,
        ('~', "2") => KeyCode::Insert,
        ('~', "3") => KeyCode::Delete,
        ('~', "5") => KeyCode::PageUp,
        ('~', "6") => KeyCode::PageDown,
        _ => return None,
    })
}

/// What is held with a key: its second number is one more than the sum of 1 for shift, 2 for alt
/// and 4 for ctrl.
pub(super) fn held(number: Option<&str>) -> KeyModifiers {
    let sum = number
        .and_then(|n| n.parse::<u8>().ok())
        .unwrap_or(1)
        .saturating_sub(1);
    let mut mods = KeyModifiers::NONE;
    mods.set(KeyModifiers::SHIFT, sum & 1 != 0);
    mods.set(KeyModifiers::ALT, sum & 2 != 0);
    mods.set(KeyModifiers::CONTROL, sum & 4 != 0);
    mods
}

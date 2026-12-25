//! The text keys that wait in a Windows console, taken out all at once.
//!
//! A console sends a paste as keys, a press and a release for each character, and reading one
//! of them takes a round trip to the program behind the console. Only keys that plainly write
//! text are taken here; at anything else crossterm goes on.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyModifiers};
use crossterm_winapi::Handle;
use winapi::shared::winerror::WAIT_TIMEOUT;
use winapi::um::consoleapi::ReadConsoleInputW;
use winapi::um::synchapi::WaitForSingleObject;
use winapi::um::wincon::PeekConsoleInputW;
use winapi::um::wincontypes::{
    INPUT_RECORD, KEY_EVENT, LEFT_ALT_PRESSED, LEFT_CTRL_PRESSED, RIGHT_ALT_PRESSED,
    RIGHT_CTRL_PRESSED, SHIFT_PRESSED,
};
use winapi::um::winnt::HANDLE;
use winapi::um::winuser::{VK_CONTROL, VK_MENU, VK_RETURN, VK_SHIFT, VK_TAB};

use super::InputEv;
use crate::widgets::Input;

/// How many records are taken at a time.
const RECORDS: usize = 4096;

/// What a record of the console is here.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Record {
    Key(KeyCode, KeyModifiers),
    /// One of the two units of a character such as an emoji.
    Half(u16, KeyModifiers),
    /// Nothing is done with it, such as the release of a key.
    Nothing,
    /// Not plain text: crossterm reads it.
    Other,
}

/// What came within the time that was given.
#[derive(Debug, PartialEq)]
pub(super) enum Came {
    Text,
    Nothing,
    /// Something for crossterm stands in front.
    Other,
}

/// The input of the console this program runs in.
pub(super) struct Waiting {
    console: Option<Handle>,
    records: Vec<INPUT_RECORD>,
    /// The first unit of a character whose second one comes next.
    half: Option<u16>,
}

impl Waiting {
    pub fn new() -> Self {
        // SAFETY: all of an INPUT_RECORD may be zero
        let empty = || unsafe { std::mem::zeroed() };
        let records = std::iter::repeat_with(empty).take(RECORDS).collect();
        Waiting { console: Handle::current_in_handle().ok(), records, half: None }
    }

    /// Waits at most `within` for text keys, and moves all that are there to the end of `keys`.
    pub fn look(&mut self, within: Duration, keys: &mut VecDeque<InputEv>) -> Came {
        let Some(console) = self.console.as_ref().map(|one| **one) else {
            return Came::Other;
        };
        let (until, before) = (Instant::now() + within, keys.len());
        loop {
            let left = until.saturating_duration_since(Instant::now());
            // SAFETY: the handle is open as long as `self`
            if unsafe { WaitForSingleObject(console, left.as_millis() as u32) } == WAIT_TIMEOUT {
                return Came::Nothing;
            }
            let all = self.take(console, keys);
            if keys.len() > before {
                return Came::Text;
            }
            if !all {
                return Came::Other;
            }
            if left.is_zero() {
                return Came::Nothing;
            }
        }
    }

    /// Takes out what waits, up to something for crossterm; whether that was all.
    fn take(&mut self, console: HANDLE, keys: &mut VecDeque<InputEv>) -> bool {
        loop {
            let (mut seen, mut taken) = (0, 0);
            let records = self.records.as_mut_ptr();
            // SAFETY: `records` has room for RECORDS of them
            if unsafe { PeekConsoleInputW(console, records, RECORDS as u32, &mut seen) } == 0 {
                return false;
            }
            if seen == 0 {
                return true;
            }
            let read = self.records[..seen as usize].iter().map(known);
            let mut found: Vec<_> = read.take_while(|one| *one != Record::Other).collect();
            if found.is_empty() {
                return false;
            }
            // SAFETY: as above; the records seen are still the first ones, nobody else reads
            let count = found.len() as u32;
            if unsafe { ReadConsoleInputW(console, records, count, &mut taken) } == 0 {
                return false;
            }
            found.truncate(taken as usize);
            keys.extend(found.into_iter().filter_map(|one| self.key(one)));
        }
    }

    /// The key a record stands for, once it is whole.
    fn key(&mut self, record: Record) -> Option<InputEv> {
        let (code, mods) = match record {
            Record::Key(code, mods) => (code, mods),
            Record::Half(unit @ 0xD800..=0xDBFF, _) => {
                self.half = Some(unit);
                return None;
            }
            Record::Half(unit, mods) => {
                let whole = char::decode_utf16([self.half.take()?, unit]).next()?.ok()?;
                (KeyCode::Char(whole), mods)
            }
            Record::Nothing | Record::Other => return None,
        };
        Some(InputEv::Input(Input::Key { code, mods, pasted: false }))
    }
}

fn known(record: &INPUT_RECORD) -> Record {
    if record.EventType != KEY_EVENT {
        return Record::Other;
    }
    // SAFETY: the type says which part of the union is set
    let (key, unit) = unsafe {
        let key = record.Event.KeyEvent();
        (key, *key.uChar.UnicodeChar())
    };
    let (vk, held) = (i32::from(key.wVirtualKeyCode), key.dwControlKeyState);
    if key.bKeyDown == 0 {
        // Alt let go with a character: that was typed by its number
        return if vk == VK_MENU && unit != 0 {
            Record::Other
        } else {
            Record::Nothing
        };
    }
    let other = LEFT_ALT_PRESSED | RIGHT_ALT_PRESSED | LEFT_CTRL_PRESSED | RIGHT_CTRL_PRESSED;
    if held & other != 0 {
        return Record::Other;
    }
    let mods = if held & SHIFT_PRESSED != 0 {
        KeyModifiers::SHIFT
    } else {
        KeyModifiers::NONE
    };
    match (vk, unit) {
        (VK_SHIFT, 0) => Record::Nothing,
        (VK_CONTROL | VK_MENU, _) => Record::Other,
        (VK_RETURN, _) if mods.is_empty() => Record::Key(KeyCode::Enter, mods),
        (VK_TAB, _) if mods.is_empty() => Record::Key(KeyCode::Tab, mods),
        (_, 0..=0x1F | 0x7F) => Record::Other,
        _ => match char::from_u32(u32::from(unit)) {
            Some(c) => Record::Key(KeyCode::Char(c), mods),
            None => Record::Half(unit, mods),
        },
    }
}

#[cfg(test)]
mod tests {
    use winapi::um::wincontypes::{FOCUS_EVENT, NUMLOCK_ON};
    use winapi::um::winuser::{VK_BACK, VK_ESCAPE, VK_LEFT};

    use super::*;

    fn record(down: bool, vk: i32, unit: u16, held: u32) -> INPUT_RECORD {
        // SAFETY: all of an INPUT_RECORD may be zero, and a key is what is written
        unsafe {
            let mut record: INPUT_RECORD = std::mem::zeroed();
            record.EventType = KEY_EVENT;
            let key = record.Event.KeyEvent_mut();
            key.bKeyDown = i32::from(down);
            key.wVirtualKeyCode = vk as u16;
            key.dwControlKeyState = held;
            *key.uChar.UnicodeChar_mut() = unit;
            record
        }
    }

    #[test]
    fn only_keys_that_write_text_are_taken_and_every_other_is_left_to_crossterm() {
        let (none, shift) = (KeyModifiers::NONE, KeyModifiers::SHIFT);
        let altgr = LEFT_CTRL_PRESSED | RIGHT_ALT_PRESSED;
        let cases = [
            (true, 0x41, 'a' as u16, 0, Record::Key(KeyCode::Char('a'), none)),
            (true, 0x41, 'A' as u16, SHIFT_PRESSED, Record::Key(KeyCode::Char('A'), shift)),
            (true, 0x41, 'a' as u16, NUMLOCK_ON, Record::Key(KeyCode::Char('a'), none)),
            (true, 0, '珠' as u16, 0, Record::Key(KeyCode::Char('珠'), none)),
            (true, VK_RETURN, 13, 0, Record::Key(KeyCode::Enter, none)),
            (true, VK_TAB, 9, 0, Record::Key(KeyCode::Tab, none)),
            (false, 0x41, 'a' as u16, 0, Record::Nothing),
            (true, VK_SHIFT, 0, SHIFT_PRESSED, Record::Nothing),
            // shift+enter and shift+tab, ctrl+c, AltGr, a character typed by its number
            (true, VK_RETURN, 13, SHIFT_PRESSED, Record::Other),
            (true, VK_TAB, 9, SHIFT_PRESSED, Record::Other),
            (true, 0x43, 3, LEFT_CTRL_PRESSED, Record::Other),
            (true, 0x51, '@' as u16, altgr, Record::Other),
            (false, VK_MENU, 'é' as u16, 0, Record::Other),
            (true, VK_BACK, 8, 0, Record::Other),
            (true, VK_ESCAPE, 27, 0, Record::Other),
            (true, VK_LEFT, 0, 0, Record::Other),
            (true, 0, 0xD83D, 0, Record::Half(0xD83D, none)),
            (false, 0, 0xD83D, 0, Record::Nothing),
        ];
        for (down, vk, unit, held, expected) in cases {
            let what = format!("down {down}, key {vk}, unit {unit:#x}, held {held:#x}");
            assert_eq!(known(&record(down, vk, unit, held)), expected, "{what}");
        }
        let mut focus = record(true, 0x41, 'a' as u16, 0);
        focus.EventType = FOCUS_EVENT;
        assert_eq!(known(&focus), Record::Other);
    }

    #[test]
    fn the_halves_of_a_character_are_put_together_over_the_releases_between_them() {
        let mut waiting = Waiting { console: None, records: Vec::new(), half: None };
        let units = "a🐉b"
            .encode_utf16()
            .flat_map(|unit| [(true, unit), (false, unit)]);
        let written: String = units
            .filter_map(|(down, unit)| waiting.key(known(&record(down, 0, unit, 0))))
            .map(|ev| match ev {
                InputEv::Input(Input::Key { code: KeyCode::Char(c), .. }) => c,
                _ => '?',
            })
            .collect();
        assert_eq!(written, "a🐉b");
    }
}

//! Key chords such as `ctrl+t`, `alt+enter` or `f2`, parsed from bindings and matched to keys.

use std::fmt;

use crossterm::event::{KeyCode, KeyModifiers};

/// A key plus modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    code: KeyCode,
    mods: KeyModifiers,
}

impl Chord {
    /// Parses `mod+mod+key`; None for an unknown key or modifier.
    pub fn parse(s: &str) -> Option<Chord> {
        let lower = s.trim().to_lowercase();
        // the plus sign is a key too, at the end
        let (mods, key) = match lower.strip_suffix("++") {
            Some(mods) => (mods, "+"),
            None if lower == "+" => ("", "+"),
            None => lower.rsplit_once('+').unwrap_or(("", &lower)),
        };
        let parts = mods.split('+').filter(|_| !mods.is_empty());
        if key.is_empty() {
            return None;
        }

        let mut mods = KeyModifiers::NONE;
        for m in parts {
            mods |= match m {
                "ctrl" | "control" => KeyModifiers::CONTROL,
                "alt" | "meta" | "option" => KeyModifiers::ALT,
                "shift" => KeyModifiers::SHIFT,
                _ => return None,
            };
        }

        let code = match key {
            "enter" | "return" => KeyCode::Enter,
            "esc" | "escape" => KeyCode::Esc,
            "tab" => KeyCode::Tab,
            "backtab" => KeyCode::BackTab,
            "backspace" => KeyCode::Backspace,
            "delete" | "del" => KeyCode::Delete,
            "up" => KeyCode::Up,
            "down" => KeyCode::Down,
            "left" => KeyCode::Left,
            "right" => KeyCode::Right,
            "home" => KeyCode::Home,
            "end" => KeyCode::End,
            "pageup" => KeyCode::PageUp,
            "pagedown" => KeyCode::PageDown,
            "space" => KeyCode::Char(' '),
            f if f.len() > 1 && f.starts_with('f') => KeyCode::F(f[1..].parse().ok()?),
            c if c.chars().count() == 1 => KeyCode::Char(c.chars().next()?),
            _ => return None,
        };
        Some(Chord { code, mods })
    }

    /// The chord of a key as pressed; None for a key that has no name.
    pub fn of(code: KeyCode, mods: KeyModifiers) -> Option<Chord> {
        let known = KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SHIFT;
        let mut chord = Chord { code, mods: mods & known };
        if let KeyCode::Char(c) = code {
            chord.code = KeyCode::Char(c.to_lowercase().next()?);
            chord.mods -= KeyModifiers::SHIFT;
        }
        (Chord::parse(&chord.to_string()) == Some(chord)).then_some(chord)
    }

    /// The key and modifiers, for synthesizing the key in tests.
    pub fn parts(&self) -> (KeyCode, KeyModifiers) {
        (self.code, self.mods)
    }

    /// Whether a key event is this chord. Letters ignore case and shift.
    pub fn matches(&self, code: KeyCode, mods: KeyModifiers) -> bool {
        match (self.code, code) {
            (KeyCode::Char(a), KeyCode::Char(b)) => {
                let strip = |m: KeyModifiers| m - KeyModifiers::SHIFT;
                a.to_lowercase().eq(b.to_lowercase()) && strip(self.mods) == strip(mods)
            }
            (a, b) => a == b && self.mods == mods,
        }
    }
}

impl fmt::Display for Chord {
    /// As `parse` reads it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = [
            (KeyModifiers::CONTROL, "ctrl+"),
            (KeyModifiers::ALT, "alt+"),
            (KeyModifiers::SHIFT, "shift+"),
        ];
        for (_, name) in names.iter().filter(|(m, _)| self.mods.contains(*m)) {
            f.write_str(name)?;
        }
        f.write_str(match self.code {
            KeyCode::Enter => "enter",
            KeyCode::Esc => "esc",
            KeyCode::Tab => "tab",
            KeyCode::BackTab => "backtab",
            KeyCode::Backspace => "backspace",
            KeyCode::Delete => "delete",
            KeyCode::Up => "up",
            KeyCode::Down => "down",
            KeyCode::Left => "left",
            KeyCode::Right => "right",
            KeyCode::Home => "home",
            KeyCode::End => "end",
            KeyCode::PageUp => "pageup",
            KeyCode::PageDown => "pagedown",
            KeyCode::Char(' ') => "space",
            KeyCode::Char(c) => return write!(f, "{c}"),
            KeyCode::F(n) => return write!(f, "f{n}"),
            _ => return write!(f, "?{:?}", self.code),
        })
    }
}

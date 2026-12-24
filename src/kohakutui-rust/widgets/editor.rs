//! Multi-line text buffer with a grapheme-safe caret, shared by every text input, and the
//! editing keys of a shell's line.

use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;

use crate::text::{display_width, source};

/// Changes that can be undone.
const UNDO_STEPS: usize = 100;

/// Text plus a caret at a byte offset that always sits on a grapheme boundary.
#[derive(Debug, Default, Clone)]
pub struct TextEditor {
    text: String,
    cursor: usize,
    /// What was deleted last by the word or the line, for ctrl+y.
    killed: String,
    /// The text and the caret before each change, the newest last.
    before: Vec<(String, usize)>,
    /// The last change typed a character: the next one belongs to the same step.
    typing: bool,
}

impl TextEditor {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn set(&mut self, text: &str) {
        self.text = normalize(text);
        self.cursor = self.text.len();
        self.before.clear();
    }

    pub fn clear(&mut self) {
        self.set("");
    }

    /// The text and the caret as they are become a step of the undo.
    fn keep(&mut self) {
        self.before.push((self.text.clone(), self.cursor));
        let over = self.before.len().saturating_sub(UNDO_STEPS);
        self.before.drain(..over);
        self.typing = false;
    }

    pub fn insert(&mut self, s: &str) {
        self.keep();
        self.put(s);
    }

    fn put(&mut self, s: &str) {
        let s = normalize(s);
        self.text.insert_str(self.cursor, &s);
        self.cursor += s.len();
    }

    /// Inserts `s` where there is one line only.
    pub fn insert_in_line(&mut self, s: &str) {
        self.insert(&normalize(s).replace('\n', " "));
    }

    fn prev_boundary(&self) -> usize {
        self.text[..self.cursor]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next_boundary(&self) -> usize {
        self.cursor
            + self.text[self.cursor..]
                .graphemes(true)
                .next()
                .map_or(0, str::len)
    }

    pub fn backspace(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        let start = self.prev_boundary();
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
        true
    }

    pub fn delete(&mut self) -> bool {
        let end = self.next_boundary();
        if end == self.cursor {
            return false;
        }
        self.text.replace_range(self.cursor..end, "");
        true
    }

    pub fn left(&mut self) {
        self.cursor = self.prev_boundary();
    }

    pub fn right(&mut self) {
        self.cursor = self.next_boundary();
    }

    fn line_start(&self) -> usize {
        self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self) -> usize {
        self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |i| self.cursor + i)
    }

    pub fn home(&mut self) {
        self.cursor = self.line_start();
    }

    pub fn end(&mut self) {
        self.cursor = self.line_end();
    }

    /// Moves to the line above at the same display column; false on the first line.
    pub fn up(&mut self) -> bool {
        let start = self.line_start();
        if start == 0 {
            return false;
        }
        let col = display_width(&self.text[start..self.cursor]);
        let prev_end = start - 1;
        let prev_start = self.text[..prev_end].rfind('\n').map_or(0, |i| i + 1);
        self.cursor = at_column(&self.text, prev_start, prev_end, col);
        true
    }

    /// Moves to the line below at the same display column; false on the last line.
    pub fn down(&mut self) -> bool {
        let end = self.line_end();
        if end == self.text.len() {
            return false;
        }

        let col = display_width(&self.text[self.line_start()..self.cursor]);
        let next_start = end + 1;
        let next_end = self.text[next_start..]
            .find('\n')
            .map_or(self.text.len(), |i| next_start + i);
        self.cursor = at_column(&self.text, next_start, next_end, col);
        true
    }

    /// Where what stands before the caret begins, up to the space or line before it.
    fn blank_before(&self) -> usize {
        let trimmed = self.before().trim_end_matches(' ');
        trimmed.rfind([' ', '\n']).map_or(0, |i| i + 1)
    }

    /// Replaces the `n` bytes before the caret with `s` (a completed word, a pasted block).
    pub fn replace_before(&mut self, n: usize, s: &str) {
        self.keep();
        let start = self.cursor.saturating_sub(n);
        let s = normalize(s);
        self.text.replace_range(start..self.cursor, &s);
        self.cursor = start + s.len();
    }

    /// The text before the caret.
    pub fn before(&self) -> &str {
        &self.text[..self.cursor]
    }

    /// The start of the word before the caret.
    fn word_start(&self) -> usize {
        self.before()
            .split_word_bound_indices()
            .rev()
            .find(|(_, w)| w.contains(char::is_alphanumeric))
            .map_or(0, |(i, _)| i)
    }

    /// The end of the word after the caret.
    fn word_end(&self) -> usize {
        self.text[self.cursor..]
            .split_word_bound_indices()
            .find(|(_, w)| w.contains(char::is_alphanumeric))
            .map_or(self.text.len(), |(i, w)| self.cursor + i + w.len())
    }

    /// Deletes `from..to`, which ctrl+y brings back.
    fn kill(&mut self, from: usize, to: usize) {
        if from < to {
            self.killed = self.text[from..to].to_owned();
            self.text.replace_range(from..to, "");
            self.cursor = from;
        }
    }

    fn undo(&mut self) {
        if let Some((text, cursor)) = self.before.pop() {
            (self.text, self.cursor) = (text, cursor);
        }
        self.typing = false;
    }

    /// Does what an editing key does; false for a key that is none.
    pub fn edit_key(&mut self, code: KeyCode, mods: KeyModifiers) -> bool {
        let ctrl = mods.contains(KeyModifiers::CONTROL);
        let alt = mods.contains(KeyModifiers::ALT);
        let undoes = match code {
            KeyCode::Char('z' | '_' | '/' | '-') => ctrl && !alt,
            // how a terminal without the newer key reports sends ctrl+_ and ctrl+/
            KeyCode::Char('7') => ctrl && !alt,
            _ => false,
        };
        if undoes {
            self.undo();
            return true;
        }

        let typed = matches!(code, KeyCode::Char(_)) && ctrl == alt;
        let goes_on = typed && self.typing;
        if !goes_on {
            self.keep();
        }
        let used = self.does(code, ctrl, alt);
        if !goes_on && self.before.last().is_some_and(|(t, _)| *t == self.text) {
            self.before.pop();
        }
        self.typing = typed && used;
        used
    }

    fn does(&mut self, code: KeyCode, ctrl: bool, alt: bool) -> bool {
        let by_word = ctrl || alt;
        match code {
            KeyCode::Backspace if by_word => self.kill(self.word_start(), self.cursor),
            KeyCode::Backspace => _ = self.backspace(),
            KeyCode::Delete if by_word => self.kill(self.cursor, self.word_end()),
            KeyCode::Delete => _ = self.delete(),
            KeyCode::Left if by_word => self.cursor = self.word_start(),
            KeyCode::Left => self.left(),
            KeyCode::Right if by_word => self.cursor = self.word_end(),
            KeyCode::Right => self.right(),
            KeyCode::Home => self.home(),
            KeyCode::End => self.end(),
            KeyCode::Char(c) if ctrl == alt => self.put(c.encode_utf8(&mut [0; 4])),
            KeyCode::Char(c) if ctrl => match c {
                'a' => self.home(),
                'b' => self.left(),
                'd' => return self.delete(),
                'e' => self.end(),
                'f' => self.right(),
                // the backspace key of some terminals
                'h' => _ = self.backspace(),
                'k' => self.kill(self.cursor, self.line_end()),
                'u' => self.kill(self.line_start(), self.cursor),
                'w' => self.kill(self.blank_before(), self.cursor),
                'y' => self.put(&self.killed.clone()),
                _ => return false,
            },
            KeyCode::Char(c) => match c {
                'b' => self.cursor = self.word_start(),
                'd' => self.kill(self.cursor, self.word_end()),
                'f' => self.cursor = self.word_end(),
                // alt adds nothing to what another keyboard layout writes with it
                c if !c.is_ascii() => self.put(c.encode_utf8(&mut [0; 4])),
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    /// Lines wrapped by grapheme at `width`, and the caret as (row, col).
    pub fn render(&self, width: usize, style: Style) -> (Vec<Line<'static>>, (u16, u16)) {
        let width = width.max(1);
        // (text, whether it goes on in the next row)
        let mut rows: Vec<(String, bool)> = Vec::new();
        let mut caret = (0usize, 0usize);
        let mut offset = 0;
        for logical in self.text.split('\n') {
            let mut row = String::new();
            let mut w = 0;
            for (i, g) in logical.grapheme_indices(true) {
                let gw = display_width(g);
                if w + gw > width && w > 0 {
                    rows.push((std::mem::take(&mut row), true));
                    w = 0;
                }
                if offset + i == self.cursor {
                    caret = (rows.len(), w);
                }
                row.push_str(g);
                w += gw;
            }
            if offset + logical.len() == self.cursor {
                if w >= width {
                    rows.push((std::mem::take(&mut row), true));
                    w = 0;
                }
                caret = (rows.len(), w);
            }
            rows.push((row, false));
            offset += logical.len() + 1;
        }
        let lines = rows
            .into_iter()
            .map(|(text, goes_on)| {
                let mut spans = vec![Span::styled(text, style)];
                if goes_on {
                    spans.extend(source::wrapped(&[]));
                }
                Line::from(spans)
            })
            .collect();
        (lines, (caret.0 as u16, caret.1 as u16))
    }
}

/// `s` with one kind of line end.
pub fn normalize(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Byte offset in `text[start..end]` closest to display column `col`.
fn at_column(text: &str, start: usize, end: usize, col: usize) -> usize {
    let mut w = 0;
    for (i, g) in text[start..end].grapheme_indices(true) {
        if w >= col {
            return start + i;
        }
        w += display_width(g);
    }
    end
}

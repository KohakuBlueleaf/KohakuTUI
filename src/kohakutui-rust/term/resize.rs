//! Finding the inline viewport again after the terminal changed its size.
//!
//! A terminal moves what it shows when it is resized: a lower one pushes rows into scrollback, a
//! higher one may pull them back, a narrower one may wrap them. The cursor moves along with its
//! row, so the terminal is asked where it is, and the viewport starts as many rows above it as
//! the last frame had there. All rows above that are finished lines and stay as they are.

use std::io::{self, IsTerminal, Write};

use crossterm::cursor::MoveTo;
use crossterm::queue;
use crossterm::terminal::{self, Clear, ClearType};
use ratatui::buffer::Buffer;

use super::{Out, Term};
use crate::text::display_width;

/// The inline frame a terminal showed before it was resized.
pub(super) struct Shown {
    pub frame: Buffer,
    /// Where the cursor stood in it: (column, row).
    pub caret: (u16, u16),
    /// The size of the terminal.
    pub size: (u16, u16),
}

impl Shown {
    /// How many rows the frame takes above the cursor in a terminal of `cols` columns.
    fn above(&self, cols: u16, wraps: bool) -> u16 {
        let (x, y) = self.caret;
        let rows = self.frame.area.y..y;
        if !wraps {
            return rows.len() as u16;
        }
        rows.map(|row| self.rows_of(row, cols)).sum::<u16>() + x / cols
    }

    /// How many rows the text of `row` takes when it is wrapped at `cols` columns.
    fn rows_of(&self, row: u16, cols: u16) -> u16 {
        let area = self.frame.area;
        let (mut rows, mut used, mut blank) = (1, 0, 0);
        let mut x = area.x;
        while x < area.right() {
            let Some(cell) = self.frame.cell((x, row)) else {
                break;
            };
            let w = display_width(cell.symbol()).max(1) as u16;
            x += w;
            if cell.symbol() == " " {
                blank += 1;
                continue;
            }
            for w in std::iter::repeat_n(1, std::mem::take(&mut blank)).chain([w]) {
                if used + w > cols {
                    (rows, used) = (rows + 1, 0);
                }
                used += w;
            }
        }
        rows
    }

    /// The row the cursor is on in a terminal of `rows` rows that does not say: the rows below
    /// it go first, then the top ones.
    fn guess(&self, rows: u16) -> u16 {
        self.caret.1.min(rows.saturating_sub(1))
    }
}

/// Whether the terminal wraps the rows it shows when it becomes narrower: most do, xterm, GNU
/// screen and the Linux console cut them.
pub(super) fn wraps() -> bool {
    let set = |name| std::env::var_os(name).is_some();
    set("TMUX")
        || !(set("XTERM_VERSION")
            || set("STY")
            || std::env::var("TERM").is_ok_and(|term| term == "linux"))
}

impl Term {
    /// Takes the new size; the viewport is found again when the next frame begins.
    pub fn resize(&mut self, cols: u16, rows: u16) -> io::Result<()> {
        if self.is_plain() {
            self.cols = cols;
            return Ok(());
        }
        if !self.fullscreen && self.moved.is_none() {
            self.moved = self.shown();
        }
        self.adrift = None;
        self.cols = cols.max(8);
        self.rows = rows.max(3);
        self.vt = self.vt.min(self.rows.saturating_sub(1));
        self.prev = None;
        if self.fullscreen {
            self.vt = 0;
            self.vh = self.rows;
            queue!(self.out, MoveTo(0, 0), Clear(ClearType::All))?;
        }
        Ok(())
    }

    /// The frame on the screen, if one was drawn.
    pub(super) fn shown(&mut self) -> Option<Shown> {
        let frame = self.prev.take()?;
        Some(Shown { frame, caret: self.caret, size: (self.cols, self.rows) })
    }

    /// After a resize: puts the viewport where the terminal moved it to, and clears it.
    pub(super) fn settle(&mut self) -> io::Result<()> {
        let Some(shown) = self.moved.take() else {
            return Ok(());
        };
        if self.is_tty() {
            // it may have changed again since the last report
            if let Ok((cols, rows)) = terminal::size() {
                (self.cols, self.rows) = (cols.max(8), rows.max(3));
            }
        }
        if shown.size != (self.cols, self.rows) {
            let row = match self.cursor_row()? {
                Some(row) => row.min(self.rows.saturating_sub(1)),
                None => shown.guess(self.rows),
            };
            self.vt = row.saturating_sub(shown.above(self.cols, self.wraps));
        }
        queue!(self.out, MoveTo(0, self.vt), Clear(ClearType::FromCursorDown))?;
        self.vh = 0;
        self.prev = None;
        Ok(())
    }

    /// The row the terminal has the cursor on. One that does not answer is not asked again.
    fn cursor_row(&mut self) -> io::Result<Option<u16>> {
        self.out.flush()?;
        if let Out::Test(screen, _) = &self.out {
            return Ok(Some(screen.cursor().0));
        }
        // crossterm asks through stdout on Unix: only safe when stdout is the terminal
        // and while the terminal is being asked, whoever listens would hear the answer
        let deaf = !self.answers || self.asking.is_some();
        if deaf || !(cfg!(windows) || io::stdout().is_terminal()) {
            return Ok(None);
        }
        let row = crossterm::cursor::position().ok().map(|(_, row)| row);
        self.answers = row.is_some();
        Ok(row)
    }
}

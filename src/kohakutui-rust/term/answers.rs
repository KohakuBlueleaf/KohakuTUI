//! What the terminal answers, at the start and after it, and what changes with it.

use std::io::{self, IsTerminal, Write};
use std::time::Instant;

use crossterm::cursor::MoveTo;
use crossterm::{queue, terminal};

use super::ask::{Around, Round, Tty, AT_ONCE};
use super::guard::mark_keys;
use super::{Out, Pictures, Term, Terminal};
use crate::picture;
use crate::text::narrow;

/// What a round of questions brought.
#[derive(Debug, Clone, PartialEq)]
pub struct Answers {
    pub terminal: Terminal,
    /// The column and row the cursor was at when the round began.
    pub cursor: Option<(u16, u16)>,
}

impl Term {
    /// Asks the terminal what it can do, and says where the cursor is, if that is known in time.
    /// A round that is not over by then goes on (`round`).
    pub(super) fn ask(&mut self) -> Option<(u16, u16)> {
        self.out.flush().ok()?;
        let round = Tty::open().and_then(|line| {
            let mut round = Round::begin(line, Around::detect())?;
            round.wait(AT_ONCE)?;
            Ok(round)
        });
        let cursor = match &round {
            Ok(round) => {
                self.terminal = round.terminal();
                round.cursor()
            }
            Err(_) => position(),
        };
        self.round = round.ok();
        self.asking = self
            .round
            .as_ref()
            .filter(|r| !r.is_whole())
            .map(Round::begun);
        self.answers = cursor.is_some();
        cursor
    }

    /// When the round began whose end was not heard yet.
    pub fn asking(&self) -> Option<Instant> {
        self.asking
    }

    /// The round of questions, with what was typed in it: over, or still to be listened to.
    pub fn round(&mut self) -> Option<Round<Tty>> {
        self.round.take()
    }

    /// Takes the word of a test for the terminal's, and of the app for how pictures are shown.
    /// `KOHAKUTUI_PICTURES` says it where the app does not.
    pub fn told(&mut self, told: &Terminal, pictures: Option<Option<Pictures>>) {
        let by_user = std::env::var("KOHAKUTUI_PICTURES").ok();
        let by_user = by_user.and_then(|name| match name.as_str() {
            "blocks" => Some(None),
            name => Pictures::parse(name).map(Some),
        });
        self.chosen = pictures.or(by_user.filter(|_| self.is_tty()));
        let known = match self.out {
            Out::Test(..) => told.clone(),
            _ => self.terminal.clone(),
        };
        self.know(known);
    }

    fn know(&mut self, terminal: Terminal) {
        self.terminal = terminal;
        if let Some(pictures) = self.chosen {
            self.terminal.pictures = pictures;
        }
        if self.terminal.pictures.is_some() && self.terminal.cell.is_none() && self.is_tty() {
            let size = terminal::window_size().ok();
            self.terminal.cell = size
                .filter(|s| s.width > 0 && s.height > 0 && s.columns > 0 && s.rows > 0)
                .map(|s| (s.width / s.columns, s.height / s.rows));
        }
        picture::set_shown(self.picture_cell());
        narrow::set_lines_are_wide(self.terminal.wide_lines);
    }

    /// What the terminal says it can do.
    pub fn terminal(&self) -> &Terminal {
        &self.terminal
    }

    /// Takes answers that came while the app was shown already; whether pictures or line
    /// characters are written another way now. `away`: another program has the terminal.
    pub fn answered(&mut self, said: Answers, away: bool) -> io::Result<bool> {
        let before = self.terminal.clone();
        self.know(said.terminal);
        self.asking = None;
        if before.keyboard.is_none() && self.terminal.keyboard.is_some() && self.raw {
            mark_keys(self.terminal.keyboard);
            if !away {
                self.keys(true)?;
                self.main_lacks_keys = self.fullscreen;
            }
        }
        if let Some((col, row)) = said.cursor {
            self.answers = true;
            self.close_gap(row + u16::from(col > 0))?;
        }
        let shown = |t: &Terminal| (t.pictures, t.cell, t.wide_lines);
        let other = shown(&before) != shown(&self.terminal);
        if other && !away {
            self.repaint()?;
        }
        Ok(other)
    }

    /// The cursor is nowhere known: the app begins at the bottom, below whatever is there.
    pub(super) fn unplaced(&mut self) {
        self.vt = self.rows.saturating_sub(1);
        self.adrift = Some(self.vt.into());
    }

    /// The main screen moved up by `rows`.
    pub(super) fn scrolled(&mut self, rows: u16) {
        if let Some(first) = &mut self.adrift {
            *first -= i32::from(rows);
        }
    }

    /// Takes out the empty rows between `row`, where the cursor was, and what was drawn from the
    /// bottom on because that was not known.
    fn close_gap(&mut self, row: u16) -> io::Result<()> {
        let Some(first) = self.adrift.take() else {
            return Ok(());
        };
        let gone = i32::from(self.rows) - 1 - first;
        let begin = (i32::from(row) - gone).max(0);
        let Some(empty) = u16::try_from(first - begin).ok().filter(|n| *n > 0) else {
            return Ok(());
        };
        if self.fullscreen {
            // nothing was drawn on the main screen yet, or it stays where it is
            if self.parked.is_none() {
                self.saved_vt = self.saved_vt.saturating_sub(empty);
            }
            return Ok(());
        }
        queue!(self.out, MoveTo(0, begin as u16))?;
        write!(self.out, "\x1b[{empty}M")?;
        self.vt = self.vt.saturating_sub(empty);
        self.prev = None;
        Ok(())
    }
}

/// Where the cursor is, (column, row). crossterm asks through stdout on Unix, which is only safe
/// when that is the terminal.
pub(super) fn position() -> Option<(u16, u16)> {
    if cfg!(windows) || io::stdout().is_terminal() {
        crossterm::cursor::position().ok()
    } else {
        None
    }
}

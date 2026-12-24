//! Opening the terminal, sizing the inline viewport, drawing frames and switching modes.

use std::io::{self, IsTerminal, Write};

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::queue;
use crossterm::style::Colored;
use crossterm::terminal::{self, Clear, ClearType};
use ratatui::backend::{Backend as _, CrosstermBackend};
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

use super::clipboard::{self, Clipboard};
use super::guard::{mark_active, mark_fullscreen, restore_bytes};
use super::out::TtyOut;
use super::{resize, Backend, History, Out, Term, TermError};
use crate::text::{display_width, link, source, theme};

/// Prints changed cells; each run of cells sharing a link sits between OSC 8 open and close,
/// and the mark (`underline_color`, see `text::link`) is stripped before the cell is printed.
/// Without colours (`NO_COLOR`) the selection is reversed instead of coloured.
pub(crate) fn draw_cells(out: &mut impl Write, cells: Vec<(u16, u16, &Cell)>) -> io::Result<()> {
    let theme = theme::current();
    let colourless = Colored::ansi_color_disabled_memoized();
    let selection = theme.color("selection_bg").filter(|c| *c != Color::Reset);
    let mut open: Option<u32> = None;
    let mut run: Vec<(u16, u16, Cell)> = Vec::new();
    let flush = |out: &mut dyn Write, run: &mut Vec<(u16, u16, Cell)>| -> io::Result<()> {
        if !run.is_empty() {
            let mut backend = CrosstermBackend::new(out);
            backend.draw(run.iter().map(|(x, y, c)| (*x, *y, c)))?;
            run.clear();
        }
        Ok(())
    };
    for (x, y, cell) in cells {
        let id = link::id_of(Some(cell.underline_color));
        if id != open {
            flush(out, &mut run)?;
            if open.is_some() {
                out.write_all(link::CLOSE.as_bytes())?;
            }
            if let Some(id) = id {
                out.write_all(link::open(id).as_bytes())?;
            }
            open = id;
        }
        let mut plain = cell.clone();
        plain.fg = theme.written(cell.fg, cell.symbol());
        plain.underline_color = Color::Reset;
        plain.modifier = source::strip(plain.modifier);
        if colourless {
            // text marked on the selection stands out by not being reversed
            if selection == Some(cell.bg) {
                plain.modifier.toggle(Modifier::REVERSED);
            }
            // a colour crossterm drops would be written as a reset of every attribute
            (plain.fg, plain.bg) = (Color::Reset, Color::Reset);
        }
        run.push((x, y, plain));
    }
    flush(out, &mut run)?;
    if open.is_some() {
        out.write_all(link::CLOSE.as_bytes())?;
    }
    Ok(())
}

/// The cells that turn `prev` into `next`. A terminal blanks the second half of a wide character
/// whose first half is written over, in the colours of the new one: that half is written too.
fn changed<'a>(prev: &Buffer, next: &'a Buffer) -> Vec<(u16, u16, &'a Cell)> {
    let mut out = Vec::new();
    let mut cells = prev.diff(next).into_iter().peekable();
    while let Some((mut x, y, mut cell)) = cells.next() {
        loop {
            out.push((x, y, cell));
            let end = x + display_width(cell.symbol()).max(1) as u16;
            let halved = prev
                .cell((end - 1, y))
                .is_some_and(|c| display_width(c.symbol()) > 1);
            if !halved
                || cells
                    .peek()
                    .is_some_and(|(x, row, _)| (*x, *row) == (end, y))
            {
                break;
            }
            let Some(half) = next.cell((end, y)) else {
                break;
            };
            (x, cell) = (end, half);
        }
    }
    out
}

/// SGR-encoded reports of clicks, the wheel, and motion while a button is down (a drag).
#[cfg(not(windows))]
const MOUSE_ON: &[u8] = b"\x1b[?1000h\x1b[?1002h\x1b[?1006h";
#[cfg(not(windows))]
const MOUSE_OFF: &[u8] = b"\x1b[?1002l\x1b[?1000l\x1b[?1006l";

impl Term {
    /// Opens the terminal for `backend`, takes raw mode and anchors the viewport at the cursor.
    pub fn open(backend: &Backend) -> Result<Term, TermError> {
        match backend {
            Backend::Test(screen) => {
                let (cols, rows) = screen.size();
                let (row, col) = screen.cursor();
                let mut term = Term::with(
                    Out::Test(screen.clone(), Vec::new()),
                    cols,
                    rows,
                    History::detect(),
                );
                term.wraps = false;
                term.anchor(row, col)?;
                Ok(term)
            }
            Backend::Plain => Ok(Term::plain()),
            Backend::Auto => Term::tty().or_else(|_| Ok(Term::plain())),
            Backend::Tty => Term::tty(),
        }
    }

    fn with(out: Out, cols: u16, rows: u16, history: History) -> Term {
        Term {
            out,
            cols,
            rows,
            vt: 0,
            vh: 0,
            prev: None,
            caret: (0, 0),
            fullscreen: false,
            saved_vt: 0,
            parked: None,
            moved: None,
            wraps: resize::wraps(),
            answers: true,
            history,
            raw: false,
            mouse: false,
        }
    }

    fn plain() -> Term {
        let cols = std::env::var("COLUMNS")
            .ok()
            .and_then(|c| c.parse().ok())
            .unwrap_or(100);
        Term::with(Out::Plain(io::stdout()), cols, 24, History::Reprint)
    }

    fn tty() -> Result<Term, TermError> {
        let out = TtyOut::open().map_err(|e| TermError::NoTty(e.to_string()))?;
        let (cols, rows) = terminal::size().map_err(|e| TermError::NoTty(e.to_string()))?;
        #[cfg(unix)]
        super::signals::install().map_err(|e| TermError::NoTty(e.to_string()))?;
        terminal::enable_raw_mode().map_err(|e| TermError::NoTty(e.to_string()))?;

        let mut term = Term::with(Out::Tty(out), cols, rows, History::detect());
        term.raw = true;
        mark_active(true);
        if cfg!(unix) {
            // bracketed paste and focus reports
            write!(term.out, "\x1b[?2004h\x1b[?1004h")?;
        }

        // crossterm asks the cursor row through stdout on Unix: only safe when stdout is the tty
        let pos = if cfg!(windows) || io::stdout().is_terminal() {
            crossterm::cursor::position().ok()
        } else {
            None
        };
        let (col, row) = pos.unwrap_or((0, rows.saturating_sub(1)));
        term.anchor(row, col)?;
        Ok(term)
    }

    /// Starts the viewport at the cursor row, on a fresh line if the cursor is mid-line.
    fn anchor(&mut self, row: u16, col: u16) -> io::Result<()> {
        self.vt = row.min(self.rows.saturating_sub(1));
        if col > 0 {
            write!(self.out, "\r\n")?;
            self.vt = (self.vt + 1).min(self.rows.saturating_sub(1));
        }
        Ok(())
    }

    pub fn is_plain(&self) -> bool {
        matches!(self.out, Out::Plain(_))
    }

    pub fn is_tty(&self) -> bool {
        matches!(self.out, Out::Tty(_))
    }

    /// (cols, rows).
    pub fn size(&self) -> (u16, u16) {
        (self.cols, self.rows)
    }

    /// The screen rows the frame occupies.
    pub fn area(&self) -> Rect {
        Rect::new(0, self.vt, self.cols, self.vh)
    }

    /// Starts a frame: the terminal shows nothing until `end_frame` (synchronized output).
    pub fn begin_frame(&mut self) -> io::Result<()> {
        if !self.is_plain() {
            if !self.fullscreen {
                self.settle()?;
            }
            write!(self.out, "\x1b[?2026h")?;
        }
        Ok(())
    }

    pub fn end_frame(&mut self) -> io::Result<()> {
        if !self.is_plain() {
            write!(self.out, "\x1b[?2026l")?;
        }
        self.out.flush()
    }

    /// Sizes the inline viewport to `h` rows, scrolling the screen up when it would not fit.
    pub fn set_viewport(&mut self, h: u16) -> io::Result<()> {
        if self.is_plain() {
            return Ok(());
        }
        if self.fullscreen {
            if self.vh != self.rows || self.vt != 0 {
                self.vt = 0;
                self.vh = self.rows;
                self.prev = None;
            }
            return Ok(());
        }

        let h = h.min(self.rows);
        let mut moved = false;
        if self.vt + h > self.rows {
            let over = self.vt + h - self.rows;
            queue!(self.out, MoveTo(0, self.rows - 1))?;
            for _ in 0..over {
                self.out.write_all(b"\n")?;
            }
            self.vt -= over;
            moved = true;
        }
        if moved || h != self.vh || self.prev.is_none() {
            self.clear_below()?;
            self.prev = None;
        }
        self.vh = h;
        Ok(())
    }

    /// Clears from the viewport's first row down, never the row above it: with the output ending
    /// on the last row, the viewport first gets a row of its own.
    fn clear_below(&mut self) -> io::Result<()> {
        let last = self.rows.saturating_sub(1);
        if self.vt > last {
            queue!(self.out, MoveTo(0, last))?;
            self.out.write_all(b"\n")?;
            self.vt = last;
        }
        queue!(self.out, MoveTo(0, self.vt), Clear(ClearType::FromCursorDown))
    }

    /// Draws `buf` (whose area is `self.area()`) by diffing against the last frame.
    pub fn draw(&mut self, buf: &Buffer, cursor: Option<(u16, u16)>) -> io::Result<()> {
        if self.is_plain() {
            return Ok(());
        }
        let area = self.area();
        let prev = match self.prev.take() {
            Some(p) if p.area == area => p,
            _ => Buffer::empty(area),
        };

        // diffed with the link marks in place, so a cell whose link changed is redrawn
        draw_cells(&mut self.out, changed(&prev, buf))?;
        match cursor {
            Some((x, y)) => queue!(self.out, MoveTo(x, y), Show)?,
            None => queue!(self.out, Hide, MoveTo(area.x, area.y))?,
        }
        self.caret = cursor.unwrap_or((area.x, area.y));
        self.prev = Some(buf.clone());
        Ok(())
    }

    pub fn enter_fullscreen(&mut self) -> io::Result<()> {
        if self.fullscreen || self.is_plain() {
            return Ok(());
        }
        self.saved_vt = self.vt;
        self.parked = self.moved.take().or_else(|| self.shown());
        write!(self.out, "\x1b[?1049h")?;
        queue!(self.out, MoveTo(0, 0), Clear(ClearType::All))?;
        self.fullscreen = true;
        mark_fullscreen(true);
        self.vt = 0;
        self.vh = self.rows;
        self.prev = None;
        Ok(())
    }

    /// Back to the main screen. When the terminal was resized meanwhile, the viewport is found
    /// again as after any other resize.
    pub fn leave_fullscreen(&mut self) -> io::Result<()> {
        if !self.fullscreen {
            return Ok(());
        }
        write!(self.out, "\x1b[?1049l")?;
        self.fullscreen = false;
        mark_fullscreen(false);
        self.vt = self.saved_vt.min(self.rows.saturating_sub(1));
        self.vh = 0;
        self.prev = None;
        self.moved = self.parked.take();
        self.settle()
    }

    /// Turns reports of clicks, drags and the wheel on or off, on a real terminal only: the
    /// emulated test screen must not change the console mode of the process running the tests.
    pub fn set_mouse(&mut self, on: bool) -> io::Result<()> {
        if !self.raw || on == self.mouse {
            return Ok(());
        }
        #[cfg(windows)]
        {
            use super::guard::console;
            if on {
                console::capture()?;
            } else {
                console::release()?;
            }
        }
        #[cfg(not(windows))]
        {
            let seq = if on { MOUSE_ON } else { MOUSE_OFF };
            self.out.write_all(seq)?;
        }
        self.mouse = on;
        Ok(())
    }

    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen
    }

    /// Asks the terminal to put `text` on its clipboard; it never says whether it did.
    pub fn ask_copy(&mut self, clipboard: &Clipboard, text: &str) -> io::Result<()> {
        if self.is_tty() {
            clipboard::send(&mut self.out, clipboard, text)?;
        }
        Ok(())
    }

    /// The window title (OSC 0), on a real terminal only.
    pub fn title(&mut self, text: &str) -> io::Result<()> {
        if self.is_tty() {
            let clean: String = text.chars().filter(|c| !c.is_control()).collect();
            write!(self.out, "\x1b]0;{clean}\x07")?;
            self.out.flush()?;
        }
        Ok(())
    }

    /// A desktop notification: OSC 9 (iTerm2, WezTerm, Windows Terminal's toast-less builds
    /// ignore it) and OSC 777 (kitty, foot, rxvt); terminals without either drop both.
    pub fn alert(&mut self, title: &str, body: &str) -> io::Result<()> {
        if self.is_tty() {
            let clean = |s: &str| -> String {
                s.chars().filter(|c| !c.is_control() && *c != ';').collect()
            };
            let (title, body) = (clean(title), clean(body));
            write!(self.out, "\x1b]9;{body}\x07\x1b]777;notify;{title};{body}\x07")?;
            self.out.flush()?;
        }
        Ok(())
    }

    /// Hands the terminal to another program: no mouse, main screen, cooked mode, caret shown.
    /// Returns whether full screen was on, for `resume`.
    pub fn suspend(&mut self) -> io::Result<bool> {
        let was_full = self.fullscreen;
        if self.is_plain() {
            return Ok(was_full);
        }
        let mouse = self.mouse;
        self.set_mouse(false)?;
        self.mouse = mouse;
        if was_full {
            write!(self.out, "\x1b[?1049l")?;
        } else {
            // the live rows go; the program starts on a clean line where they were
            self.settle()?;
            queue!(self.out, MoveTo(0, self.vt), Clear(ClearType::FromCursorDown))?;
        }
        if cfg!(unix) {
            write!(self.out, "\x1b[?2004l\x1b[?1004l")?;
        }
        queue!(self.out, Show)?;
        self.out.flush()?;
        if self.raw {
            terminal::disable_raw_mode()?;
        }
        Ok(was_full)
    }

    /// Takes the terminal back after `suspend` and forgets the last frame, so all is redrawn.
    pub fn resume(&mut self, was_full: bool) -> io::Result<()> {
        if self.is_plain() {
            return Ok(());
        }
        if self.raw {
            terminal::enable_raw_mode()?;
        }
        if cfg!(unix) {
            write!(self.out, "\x1b[?2004h\x1b[?1004h")?;
        }
        if was_full {
            write!(self.out, "\x1b[?1049h")?;
            queue!(self.out, MoveTo(0, 0), Clear(ClearType::All))?;
        } else if self.is_tty() {
            // the program may have written below the old viewport: start again at the cursor
            let pos = if cfg!(windows) || io::stdout().is_terminal() {
                crossterm::cursor::position().ok()
            } else {
                None
            };
            if let Some((col, row)) = pos {
                self.anchor(row, col)?;
            }
        }
        if self.mouse {
            self.mouse = false;
            self.set_mouse(true)?;
        }
        self.prev = None;
        self.out.flush()
    }

    /// Forgets what the screen shows, so the next frame writes all of it.
    pub fn repaint(&mut self) -> io::Result<()> {
        self.prev = None;
        if self.fullscreen {
            queue!(self.out, MoveTo(0, 0), Clear(ClearType::All))?;
        }
        Ok(())
    }

    pub fn bell(&mut self) -> io::Result<()> {
        if !self.is_plain() {
            write!(self.out, "\x07")?;
        }
        Ok(())
    }

    /// Clears the viewport, leaves the cursor where it started and restores the terminal.
    pub fn close(&mut self) -> io::Result<()> {
        if self.is_plain() {
            return self.out.flush();
        }
        self.set_mouse(false)?;
        self.leave_fullscreen()?;
        self.settle()?;

        // reset first: resetting the scroll region homes the cursor
        self.out.write_all(restore_bytes())?;
        self.clear_below()?;
        queue!(self.out, Show)?;
        self.out.flush()?;
        if self.raw {
            terminal::disable_raw_mode()?;
            self.raw = false;
            mark_active(false);
            #[cfg(unix)]
            super::signals::uninstall();
        }
        Ok(())
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        if self.raw {
            let _ = self.close();
        }
    }
}

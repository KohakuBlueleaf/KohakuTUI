//! Opening the terminal, sizing the inline viewport, drawing frames and switching modes.

use std::collections::HashSet;
use std::io::{self, IsTerminal, Write};

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::queue;
use crossterm::style::Colored;
use crossterm::terminal::{self, Clear, ClearType};
use ratatui::backend::{Backend as _, CrosstermBackend};
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

use super::ask::{self, Around};
use super::clipboard::{self, Clipboard};
use super::guard::{keys_off, keys_on, mark_active, mark_fullscreen, mark_keys, restore_bytes};
use super::out::TtyOut;
use super::pictures::write_mark;
use super::{resize, Backend, History, Out, Pictures, Term, TermError, Terminal};
use crate::picture;
use crate::text::{display_width, link, narrow, source, theme};

/// Prints changed cells; each run of cells sharing a link sits between OSC 8 open and close,
/// and the mark (`underline_color`, see `text::link`) is stripped before the cell is printed.
/// Without colours (`NO_COLOR`) the selection is reversed instead of coloured. The cells of a
/// picture are its marks for kitty, and blank where a strip is painted over them.
pub(crate) fn draw_cells(
    out: &mut impl Write,
    cells: Vec<(u16, u16, &Cell)>,
    pictures: Option<Pictures>,
) -> io::Result<()> {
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
    let mut marked: Option<(u16, u16)> = None;
    for (x, y, cell) in cells {
        let mark = picture::at(cell.symbol());
        if let Some(mark) = mark.filter(|_| pictures == Some(Pictures::Kitty)) {
            flush(out, &mut run)?;
            if marked != Some((x, y)) {
                queue!(out, MoveTo(x, y))?;
            }
            write_mark(out, mark)?;
            marked = Some((x + 1, y));
            continue;
        }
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
        if mark.is_some() {
            plain.set_symbol(" ");
        }
        let wider = narrow::is_wider(cell.symbol());
        if wider {
            plain.set_symbol(narrow::narrow(cell.symbol()));
        }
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
        let moves = wider && narrow::is_wider(plain.symbol());
        run.push((x, y, plain));
        if moves {
            // the next cell is told where it is
            flush(out, &mut run)?;
        }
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
            terminal: Terminal::default(),
            sent: Default::default(),
            typed: String::new(),
            late: false,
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

        let pos = match term.ask() {
            Some(cursor) => cursor,
            None => position(),
        };
        let (col, row) = pos.unwrap_or((0, rows.saturating_sub(1)));
        term.anchor(row, col)?;
        mark_keys(term.terminal.keyboard);
        term.keys(true)?;
        Ok(term)
    }

    /// Asks the terminal what it can do. Where the cursor is, if it was asked: a terminal is
    /// not where `KOHAKUTUI_ASK` is `never`.
    fn ask(&mut self) -> Option<Option<(u16, u16)>> {
        if std::env::var("KOHAKUTUI_ASK").is_ok_and(|v| v == "never") {
            return None;
        }
        self.out.flush().ok()?;
        let asked = ask::Tty::open()
            .and_then(|mut line| ask::ask(&mut line, &Around::detect()))
            .ok()?;
        self.terminal = asked.terminal;
        self.typed = asked.typed;
        self.late = asked.late;
        self.answers = asked.cursor.is_some();
        Some(asked.cursor)
    }

    /// Takes the word of a test for the terminal's, and of the app for how pictures are shown.
    /// `KOHAKUTUI_PICTURES` says it where the app does not.
    pub fn told(&mut self, told: &Terminal, pictures: Option<Option<Pictures>>) {
        if matches!(self.out, Out::Test(..)) {
            self.terminal = told.clone();
        }
        let chosen = std::env::var("KOHAKUTUI_PICTURES").ok();
        let chosen = chosen.and_then(|name| match name.as_str() {
            "blocks" => Some(None),
            name => Pictures::parse(name).map(Some),
        });
        if let Some(pictures) = pictures.or(chosen.filter(|_| self.is_tty())) {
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

    /// What the user typed while the terminal was asked.
    pub fn typed(&mut self) -> String {
        std::mem::take(&mut self.typed)
    }

    /// Whether answers of the terminal may still come.
    pub fn is_late(&self) -> bool {
        self.late
    }

    /// Has the terminal tell keys apart that are one key without it, on the screen it shows now:
    /// the main screen and the alternate one each keep that for themselves.
    fn keys(&mut self, on: bool) -> io::Result<()> {
        if !self.raw {
            return Ok(());
        }
        let bytes = if on { keys_on } else { keys_off };
        self.out.write_all(bytes(self.terminal.keyboard))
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
        self.send_for(buf)?;
        let cells = changed(&prev, buf);
        let written = match self.picture_cell() {
            Some(_) => cells.iter().map(|(x, y, _)| (*x, *y)).collect(),
            None => HashSet::new(),
        };
        draw_cells(&mut self.out, cells, self.terminal.pictures)?;
        self.paint(buf, &written)?;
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
        self.keys(true)?;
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
        self.keys(false)?;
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
            self.keys(false)?;
            write!(self.out, "\x1b[?1049l")?;
        } else {
            // the live rows go; the program starts on a clean line where they were
            self.settle()?;
            queue!(self.out, MoveTo(0, self.vt), Clear(ClearType::FromCursorDown))?;
        }
        self.keys(false)?;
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
        self.keys(true)?;
        if was_full {
            write!(self.out, "\x1b[?1049h")?;
            self.keys(true)?;
            queue!(self.out, MoveTo(0, 0), Clear(ClearType::All))?;
        } else if self.is_tty() {
            // the program may have written below the old viewport: start again at the cursor
            if let Some((col, row)) = position() {
                self.anchor(row, col)?;
            }
        }
        // another program may have thrown the pictures away
        self.sent.clear();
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
        self.keys(false)?;
        self.out.write_all(restore_bytes())?;
        self.clear_below()?;
        queue!(self.out, Show)?;
        self.out.flush()?;
        if self.raw {
            terminal::disable_raw_mode()?;
            self.raw = false;
            mark_active(false);
            mark_keys(None);
            #[cfg(unix)]
            super::signals::uninstall();
        }
        Ok(())
    }
}

/// Where the cursor is, (column, row). crossterm asks through stdout on Unix, which is only safe
/// when that is the terminal.
fn position() -> Option<(u16, u16)> {
    if cfg!(windows) || io::stdout().is_terminal() {
        crossterm::cursor::position().ok()
    } else {
        None
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        if self.raw {
            let _ = self.close();
        }
    }
}

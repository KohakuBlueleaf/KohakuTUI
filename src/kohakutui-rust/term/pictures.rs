//! Showing real pictures where the text has marks for them.
//!
//! Kitty is sent a picture once and then shows it wherever its marks are written, in scrollback
//! too. Every other terminal is painted strips, one row of cells high, over cells that were
//! written blank; a strip is painted again when a cell of it was written.

use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use crossterm::cursor::{Hide, MoveTo};
use crossterm::queue;
use ratatui::buffer::Buffer;
use ratatui::text::Line;

use super::ask::Pictures;
use super::base64::base64;
use super::{Out, Term};
use crate::picture::{self, Mark, USUAL_CELL};
use crate::text::display_width;

/// Kitty takes base64 in pieces of this size.
const PIECE: usize = 4096;

/// The pictures kitty has, with the columns and rows each was last placed in.
pub(super) type Sent = HashMap<u16, (u16, u16)>;

/// Neighbouring cells of one row that show neighbouring cells of one row of a picture.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Run {
    x: u16,
    y: u16,
    first: Mark,
    cols: u16,
}

/// The number kitty knows a picture by. Other programs in the same window have theirs: this one
/// counts from a place of its own.
fn id_of(number: u16) -> u32 {
    static FIRST: OnceLock<u32> = OnceLock::new();
    let first = *FIRST.get_or_init(|| {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |d| d.subsec_nanos() ^ d.as_secs() as u32);
        (now ^ std::process::id().rotate_left(12)) & 0xff_ffff
    });
    ((first + u32::from(number)) & 0xff_ffff).max(1)
}

/// The colour that tells kitty which picture a mark belongs to, then the mark.
pub(super) fn write_mark(out: &mut impl Write, mark: Mark) -> io::Result<()> {
    let [_, r, g, b] = id_of(mark.picture).to_be_bytes();
    let text = picture::kitty_mark(mark);
    write!(out, "\x1b[0;38;2;{r};{g};{b}m{text}\x1b[0m")
}

fn runs_of(cells: impl Iterator<Item = (u16, u16, Mark)>) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for (x, y, mark) in cells {
        match runs.last_mut() {
            Some(run)
                if (run.y, run.x + run.cols) == (y, x)
                    && Mark { col: run.first.col + run.cols, ..run.first } == mark =>
            {
                run.cols += 1;
            }
            _ => runs.push(Run { x, y, first: mark, cols: 1 }),
        }
    }
    runs
}

impl Term {
    /// Whether pictures are painted over the text, rather than being text.
    fn paints(&self) -> bool {
        !matches!(self.terminal.pictures, None | Some(Pictures::Kitty))
    }

    /// Sends what kitty needs for `numbers` before their marks are written.
    fn send(&mut self, numbers: HashSet<u16>) -> io::Result<()> {
        if self.terminal.pictures != Some(Pictures::Kitty) {
            return Ok(());
        }
        for number in numbers {
            let Some(picture) = picture::find(number) else {
                continue;
            };
            let place = picture.place();
            let had = self.sent.insert(number, place);
            if had == Some(place) {
                continue;
            }
            let id = id_of(number);
            if had.is_none() {
                let data = base64(picture.png());
                let count = data.len().div_ceil(PIECE);
                for (i, piece) in data.as_bytes().chunks(PIECE).enumerate() {
                    let more = u8::from(i + 1 < count);
                    match i {
                        0 => write!(self.out, "\x1b_Ga=t,t=d,f=100,i={id},q=2,m={more};")?,
                        _ => write!(self.out, "\x1b_Gq=2,m={more};")?,
                    }
                    self.out.write_all(piece)?;
                    self.out.write_all(b"\x1b\\")?;
                }
            }
            let (cols, rows) = place;
            write!(self.out, "\x1b_Ga=p,U=1,i={id},p=1,c={cols},r={rows},q=2\x1b\\")?;
        }
        Ok(())
    }

    /// Before the cells of a frame are written.
    pub(super) fn send_for(&mut self, buf: &Buffer) -> io::Result<()> {
        if self.terminal.pictures != Some(Pictures::Kitty) {
            return Ok(());
        }
        let marks = buf.content.iter().filter_map(|c| picture::at(c.symbol()));
        self.send(marks.map(|m| m.picture).collect())
    }

    /// Before lines are written into history.
    pub(super) fn send_for_lines(&mut self, lines: &[Line<'static>]) -> io::Result<()> {
        if self.terminal.pictures != Some(Pictures::Kitty) {
            return Ok(());
        }
        let spans = lines.iter().flat_map(|l| &l.spans);
        let marks = spans.filter_map(|s| picture::at(&s.content));
        self.send(marks.map(|m| m.picture).collect())
    }

    /// Paints the strips of a frame in which one of the `written` cells is.
    pub(super) fn paint(&mut self, buf: &Buffer, written: &HashSet<(u16, u16)>) -> io::Result<()> {
        if !self.paints() || written.is_empty() {
            return Ok(());
        }
        let area = buf.area;
        let cells = area
            .rows()
            .flat_map(|row| (area.x..area.right()).map(move |x| (x, row.y)));
        let marks =
            cells.filter_map(|(x, y)| Some((x, y, picture::at(buf.cell((x, y))?.symbol())?)));
        for run in runs_of(marks) {
            if (run.x..run.x + run.cols).any(|x| written.contains(&(x, run.y))) {
                self.strip(run)?;
            }
        }
        Ok(())
    }

    /// Paints the strips of a line that was written on row `y`.
    pub(super) fn paint_line(&mut self, line: &Line<'static>, y: u16) -> io::Result<()> {
        if !self.paints() {
            return Ok(());
        }
        let mut x = 0;
        let mut marks = Vec::new();
        for span in &line.spans {
            if picture::at(&span.content).is_some() {
                for part in cells_of(&span.content) {
                    if let Some(mark) = picture::at(part) {
                        marks.push((x, y, mark));
                    }
                    x += 1;
                }
            } else {
                x += display_width(&span.content) as u16;
            }
        }
        for run in runs_of(marks.into_iter()) {
            self.strip(run)?;
        }
        Ok(())
    }

    fn strip(&mut self, run: Run) -> io::Result<()> {
        let Some(picture) = picture::find(run.first.picture) else {
            return Ok(());
        };
        let cell = self.terminal.cell.unwrap_or(USUAL_CELL);
        let Mark { row, col, .. } = run.first;
        // a cursor that shows would have its cell drawn again, without the picture
        queue!(self.out, Hide, MoveTo(run.x, run.y))?;
        match self.terminal.pictures {
            Some(Pictures::Sixel) => {
                // a band is six pixels high: one that reached below the last row would scroll it
                let last = run.y + 1 >= self.rows;
                let high = if last { cell.1 / 6 * 6 } else { cell.1 };
                if let Some(strip) = picture.strip_sixel(row, col, run.cols, cell, high) {
                    self.out.write_all(&strip)?;
                }
            }
            Some(Pictures::Iterm2) => {
                if let Some(file) = picture.strip_file(row, col, run.cols, cell) {
                    write!(
                        self.out,
                        "\x1b]1337;File=inline=1;size={};width={};height=1;\
                         preserveAspectRatio=0;doNotMoveCursor=1:{}\x07",
                        file.len(),
                        run.cols,
                        base64(&file)
                    )?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// The cell size components draw real pictures for; None where the terminal shows none.
    pub fn picture_cell(&self) -> Option<(u16, u16)> {
        let cell = self.terminal.cell.unwrap_or(USUAL_CELL);
        let plain = matches!(self.out, Out::Plain(_));
        self.terminal.pictures.filter(|_| !plain).map(|_| cell)
    }
}

/// The marks of a text that holds nothing else, one by one.
pub(super) fn cells_of(marks: &str) -> impl Iterator<Item = &str> {
    let starts: Vec<usize> = marks
        .char_indices()
        .filter(|(i, _)| picture::at(&marks[*i..]).is_some())
        .map(|(i, _)| i)
        .collect();
    let ends: Vec<usize> = starts
        .iter()
        .skip(1)
        .copied()
        .chain([marks.len()])
        .collect();
    starts
        .into_iter()
        .zip(ends)
        .map(|(from, to)| &marks[from..to])
}

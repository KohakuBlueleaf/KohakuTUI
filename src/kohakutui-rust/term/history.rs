//! Writing finished lines into scrollback above the inline viewport.
//!
//! Region strategy (after Codex `insert_history.rs`): lines first fill the free rows the
//! viewport would move down into; the rest scroll in through a scroll region spanning the rows
//! above the viewport, so its top rows leave into scrollback. The region needs at least two rows;
//! with fewer, or with `Reprint`, the viewport is cleared, the lines printed in its place and the
//! viewport redrawn below them. Every insertion is followed by a full viewport redraw.

use std::io::{self, Write};

use crossterm::cursor::{MoveTo, MoveToColumn};
use crossterm::queue;
use crossterm::style::{
    Attribute, Print, ResetColor, SetAttribute, SetBackgroundColor, SetForegroundColor,
};
use crossterm::terminal::{Clear, ClearType};
use ratatui::backend::IntoCrossterm;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;

use super::pictures::{cells_of, write_mark};
use super::{History, Out, Pictures, Term};
use crate::picture;
use crate::text::{display_width, narrow, plain, theme};

impl Term {
    /// Writes `lines` (each at most one row wide) into history above the viewport.
    pub fn insert_history(&mut self, lines: &[Line<'static>]) -> io::Result<()> {
        if lines.is_empty() {
            return Ok(());
        }
        if let Out::Plain(stdout) = &mut self.out {
            for line in lines {
                writeln!(stdout, "{}", plain(line).trim_end())?;
            }
            return stdout.flush();
        }

        self.send_for_lines(lines)?;
        match self.history {
            History::Region => self.insert_region(lines)?,
            History::Reprint => self.insert_reprint(lines)?,
        }
        self.prev = None;
        Ok(())
    }

    fn insert_region(&mut self, lines: &[Line<'static>]) -> io::Result<()> {
        let free = self.rows.saturating_sub(self.vt + self.vh);
        let k = (lines.len() as u16).min(free);

        // the viewport moves down k rows; its old rows take the first k lines
        for (j, line) in lines[..k as usize].iter().enumerate() {
            queue!(self.out, MoveTo(0, self.vt + j as u16), Clear(ClearType::UntilNewLine))?;
            write_line(&mut self.out, line, self.terminal.pictures)?;
            self.paint_line(line, self.vt + j as u16)?;
        }
        self.vt += k;

        let rest = &lines[k as usize..];
        if rest.is_empty() {
            return Ok(());
        }
        if self.vt < 2 {
            return self.insert_reprint(rest);
        }

        // each newline at the region's bottom scrolls its top row into scrollback
        write!(self.out, "\x1b[1;{}r", self.vt)?;
        queue!(self.out, MoveTo(0, self.vt - 1))?;
        for (i, line) in rest.iter().enumerate() {
            write!(self.out, "\r\n")?;
            if let Some(above) = i.checked_sub(1) {
                // one row up, where nothing painted can scroll the region
                self.paint_line(&rest[above], self.vt - 2)?;
                queue!(self.out, MoveTo(0, self.vt - 1))?;
            }
            queue!(self.out, Clear(ClearType::UntilNewLine))?;
            write_line(&mut self.out, line, self.terminal.pictures)?;
        }
        write!(self.out, "\x1b[r")?;
        self.scrolled(rest.len() as u16);
        if let Some(last) = rest.last() {
            self.paint_line(last, self.vt - 1)?;
        }
        Ok(())
    }

    fn insert_reprint(&mut self, lines: &[Line<'static>]) -> io::Result<()> {
        queue!(self.out, MoveTo(0, self.vt), Clear(ClearType::FromCursorDown))?;
        let mut row = self.vt;
        for line in lines {
            write_line(&mut self.out, line, self.terminal.pictures)?;
            write!(self.out, "\r\n")?;
            if row + 1 < self.rows {
                row += 1;
            } else {
                self.scrolled(1);
            }
            self.paint_line(line, row.saturating_sub(1))?;
            queue!(self.out, MoveTo(0, row))?;
        }
        self.vt = row;
        self.vh = 0;
        Ok(())
    }
}

/// Writes one styled line at the cursor, then resets the style. The cells of a picture are its
/// marks for kitty, and blank where a strip is painted over them.
pub(crate) fn write_line(
    w: &mut impl Write,
    line: &Line<'static>,
    pictures: Option<Pictures>,
) -> io::Result<()> {
    if !narrow::lines_are_wide() {
        return write_spans(w, line, pictures);
    }
    for (part, col) in narrowed(line) {
        write_spans(w, &part, pictures)?;
        if let Some(col) = col {
            queue!(w, MoveToColumn(col as u16))?;
        }
    }
    Ok(())
}

fn write_spans(
    w: &mut impl Write,
    line: &Line<'static>,
    pictures: Option<Pictures>,
) -> io::Result<()> {
    let theme = theme::current();
    for span in line.spans.iter().filter(|s| !s.content.is_empty()) {
        if picture::at(&span.content).is_some() {
            queue!(w, SetAttribute(Attribute::Reset), ResetColor)?;
            for cell in cells_of(&span.content) {
                match picture::at(cell).filter(|_| pictures == Some(Pictures::Kitty)) {
                    Some(mark) => write_mark(w, mark)?,
                    None => write!(w, " ")?,
                }
            }
            continue;
        }
        let style = line.style.patch(span.style);
        let linked = crate::text::link::id_of(style.underline_color);
        queue!(w, SetAttribute(Attribute::Reset), ResetColor)?;
        let runs = match style.fg {
            Some(fg) => theme.runs(fg, &span.content),
            None => Vec::new(),
        };
        if let Some((fg, _)) = runs.first() {
            queue!(w, SetForegroundColor(fg.into_crossterm()))?;
        }
        if let Some(bg) = style.bg {
            queue!(w, SetBackgroundColor(bg.into_crossterm()))?;
        }
        let attrs = [
            (Modifier::BOLD, Attribute::Bold),
            (Modifier::DIM, Attribute::Dim),
            (Modifier::ITALIC, Attribute::Italic),
            (Modifier::UNDERLINED, Attribute::Underlined),
            (Modifier::REVERSED, Attribute::Reverse),
            (Modifier::CROSSED_OUT, Attribute::CrossedOut),
        ];
        for (m, a) in attrs {
            if style.add_modifier.contains(m) {
                queue!(w, SetAttribute(a))?;
            }
        }
        if let Some(id) = linked {
            queue!(w, Print(crate::text::link::open(id)))?;
        }
        queue!(
            w,
            Print(
                runs.first()
                    .map_or(span.content.as_ref(), |(_, first)| *first)
            )
        )?;
        for (fg, text) in runs.iter().skip(1) {
            queue!(w, SetForegroundColor(fg.into_crossterm()), Print(text))?;
        }
        if linked.is_some() {
            queue!(w, Print(crate::text::link::CLOSE))?;
        }
    }
    queue!(w, SetAttribute(Attribute::Reset), ResetColor)
}

/// The spans `line` is written as where line characters are two columns wide: with narrow ones
/// where there are any. Behind each comes whether the cursor has to be told the column after it.
fn narrowed(line: &Line<'static>) -> Vec<(Line<'static>, Option<usize>)> {
    let mut out: Vec<(Line<'static>, Option<usize>)> = Vec::new();
    let mut col = 0;
    for span in &line.spans {
        let style = line.style.patch(span.style);
        if picture::at(&span.content).is_some() {
            col += display_width(&span.content);
            out.push((Line::from(Span::styled(span.content.clone(), style)), None));
            continue;
        }
        let mut text = String::new();
        for symbol in span.content.graphemes(true) {
            let written = narrow::narrow(symbol);
            col += display_width(symbol);
            text.push_str(written);
            if narrow::is_wider(written) {
                let whole = Span::styled(std::mem::take(&mut text), style);
                out.push((Line::from(whole), Some(col)));
            }
        }
        out.push((Line::from(Span::styled(text, style)), None));
    }
    out
}

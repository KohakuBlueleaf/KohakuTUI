//! `matrix`: who belongs to what, as columns crossed by rows. A row's line runs from its first
//! cell to its last; every column has a line down through all the rows. The cursor is on a cell,
//! on a row's name or on a column's name.

use std::any::Any;
use std::cell::Cell;

use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;

use super::props::{upd_bool, upd_keys, upd_usize};
use super::text::truncate;
use super::{Component, Ctx, Emit, Input, Mouse, MouseAct, WidgetError};
use crate::proto::value::{display, get, map};
use crate::proto::Value;
use crate::text::words::word;
use crate::text::{display_width, source, theme};

/// A column's width: the least before columns go out of view, what details have room in, the most.
const CELL_MIN: usize = 12;
const CELL: usize = 18;
const CELL_MAX: usize = 28;
/// Columns kept at the right for "+N →" when not every column fits.
const MORE: usize = 6;

/// A column or a row: its name and what is drawn with it.
#[derive(Debug, Default, Clone)]
struct Head {
    label: String,
    value: String,
    detail: String,
    icon: String,
    tone: Option<String>,
    icon_tone: Option<String>,
}

#[derive(Debug, Default)]
struct RowOf {
    head: Head,
    /// Glyph by column value.
    cells: Vec<(String, String)>,
    line: Option<String>,
}

/// Where the cursor is; `None`: on the names (of the rows, of the columns).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Spot {
    row: Option<usize>,
    column: Option<usize>,
}

/// How the last frame was laid out (clicks map from it).
#[derive(Debug, Default, Clone, Copy)]
struct Drawn {
    labels: usize,
    cell: usize,
    first: usize,
    shown: usize,
    head: usize,
}

#[derive(Debug)]
pub struct Matrix {
    columns: Vec<Head>,
    rows: Vec<RowOf>,
    at: Spot,
    /// Lines between one row and the next.
    gap: usize,
    report_cursor: bool,
    keys: Vec<(char, String)>,
    first: Cell<usize>,
    drawn: Cell<Drawn>,
}

impl Default for Matrix {
    fn default() -> Self {
        Matrix {
            columns: Vec::new(),
            rows: Vec::new(),
            at: Spot::default(),
            gap: 1,
            report_cursor: false,
            keys: Vec::new(),
            first: Cell::new(0),
            drawn: Cell::new(Drawn::default()),
        }
    }
}

impl Head {
    fn read(item: &Value) -> Head {
        let text = |k: &str| get(item, k).filter(|v| !v.is_nil()).map(display);
        let label = text("label").unwrap_or_else(|| display(item));
        Head {
            value: text("value").unwrap_or_else(|| label.clone()),
            label,
            detail: text("detail").unwrap_or_default(),
            icon: text("icon").unwrap_or_default(),
            tone: text("tone"),
            icon_tone: text("icon_tone"),
        }
    }

    fn width(&self) -> usize {
        display_width(&self.icon) + usize::from(!self.icon.is_empty()) + display_width(&self.label)
    }

    fn style(&self) -> Style {
        self.tone.as_deref().map_or_else(theme::bold, theme::tone)
    }

    /// The icon and the name, from column `x`, in `width` columns; `on` restyles both.
    fn draw(&self, strip: &mut Strip, x: usize, width: usize, on: impl Fn(Style) -> Style) {
        let mut x = x;
        let end = x + width;
        if !self.icon.is_empty() {
            let tone = self.icon_tone.as_deref().or(self.tone.as_deref());
            let style = tone.map(theme::tone).unwrap_or_default();
            strip.put(x, &self.icon, source::decor(on(style)));
            x += display_width(&self.icon) + 1;
        }
        strip.put(x, &truncate(&self.label, end.saturating_sub(x)), on(self.style()));
    }
}

/// One row of the screen, written to by column.
struct Strip {
    cells: Vec<(String, Style)>,
}

impl Strip {
    fn new(width: usize) -> Strip {
        Strip { cells: vec![(" ".to_owned(), Style::default()); width] }
    }

    /// Writes `text` from column `x`; what does not fit is left out.
    fn put(&mut self, x: usize, text: &str, style: Style) {
        let mut x = x;
        for g in text.graphemes(true) {
            let w = display_width(g);
            if w == 0 || x + w > self.cells.len() {
                return;
            }
            self.cells[x] = (g.to_owned(), style);
            for cell in &mut self.cells[x + 1..x + w] {
                *cell = (String::new(), style);
            }
            x += w;
        }
    }

    /// Puts `style` behind `width` columns from `x`; what is written keeps its colours.
    fn tint(&mut self, x: usize, width: usize, style: Style) {
        for (_, s) in self.cells.iter_mut().skip(x).take(width) {
            *s = style.patch(*s);
        }
    }

    fn line(self) -> Line<'static> {
        let mut spans: Vec<Span<'static>> = Vec::new();
        for (text, style) in self.cells {
            match spans.last_mut() {
                Some(last) if last.style == style => last.content.to_mut().push_str(&text),
                _ => spans.push(Span::styled(text, style)),
            }
        }
        Line::from(spans)
    }
}

impl Matrix {
    fn spot_value(&self, at: Spot) -> Vec<(&'static str, Value)> {
        let row = at.row.and_then(|r| self.rows.get(r)).map(|r| &r.head);
        let column = at.column.and_then(|c| self.columns.get(c));
        let value = |head: Option<&Head>| head.map_or(Value::Nil, |h| h.value.as_str().into());
        vec![("row", value(row)), ("column", value(column))]
    }

    /// The nearest place there is to `at`: never the empty corner, unless there is nothing else.
    fn clamped(&self, at: Spot) -> Spot {
        let last = |n: usize| n.checked_sub(1);
        let within = |i: Option<usize>, n: usize| i.and_then(|i| Some(i.min(last(n)?)));
        let at = Spot {
            row: within(at.row, self.rows.len()),
            column: within(at.column, self.columns.len()),
        };
        match (at.row, at.column) {
            (None, None) if !self.rows.is_empty() => Spot { row: Some(0), column: None },
            (None, None) => Spot { row: None, column: last(self.columns.len()).map(|_| 0) },
            _ => at,
        }
    }

    fn go(&mut self, to: Spot, out: &mut Vec<Emit>) {
        if to != self.at {
            self.at = to;
            if self.report_cursor {
                out.push(Emit::Change(map(vec![("cursor", map(self.spot_value(to)))])));
            }
        }
    }

    fn select(&self, out: &mut Vec<Emit>) {
        let index = self.at.row.unwrap_or(0) as u32;
        out.push(Emit::Select { index, value: map(self.spot_value(self.at)) });
    }

    /// Rows the names of the columns and their details take.
    fn head_rows(&self) -> usize {
        let details = |c: &Head| match c.detail.is_empty() {
            true => 0,
            false => c.detail.lines().count(),
        };
        1 + self.columns.iter().map(details).max().unwrap_or(0)
    }

    /// The first screen row of matrix row `row`.
    fn row_at(&self, row: usize) -> usize {
        self.head_rows() + self.gap + row * (1 + self.gap)
    }

    /// Lays the columns out in `width`, scrolled as little as keeps the cursor's in view.
    fn layout(&self, width: usize) -> Drawn {
        let n = self.columns.len();
        let names = self.rows.iter().map(|r| r.head.width()).max().unwrap_or(0);
        let labels = (names + 2).min(width / 3);
        let widest = self.columns.iter().map(Head::width).max().unwrap_or(0);
        let room = width.saturating_sub(labels);
        let wish = (widest + 3).clamp(CELL, CELL_MAX);
        let (cell, shown) = match n {
            0 => (wish, 0),
            _ if CELL_MIN * n <= room => ((room / n).min(wish), n),
            _ => (CELL_MIN, (room.saturating_sub(MORE) / CELL_MIN).clamp(1, n)),
        };
        let mut first = self.first.get().min(n - shown);
        if let Some(c) = self.at.column {
            first = first.clamp((c + 1).saturating_sub(shown), c);
        }
        self.first.set(first);
        Drawn { labels, cell, first, shown, head: self.head_rows() }
    }

    /// The column of a matrix column's line: under the first letter of its name.
    fn line_x(&self, d: Drawn, column: usize) -> usize {
        let icon = self.columns.iter().map(|c| display_width(&c.icon)).max();
        let indent = icon.filter(|w| *w > 0).map_or(0, |w| w + 1);
        d.labels + (column - d.first) * d.cell + indent
    }

    fn head_lines(&self, d: Drawn, width: usize, cursor: Style) -> Vec<Line<'static>> {
        let (mut names, mut out) = (Strip::new(width), Vec::new());
        for c in d.first..d.first + d.shown {
            let x = d.labels + (c - d.first) * d.cell;
            let head = &self.columns[c];
            let here = self.at == Spot { row: None, column: Some(c) };
            head.draw(&mut names, x, d.cell - 1, |s| if here { on(cursor, s) } else { s });
            if here {
                names.tint(x, head.width().min(d.cell - 1), cursor);
            }
        }
        let note = source::decor(theme::accent());
        if d.first > 0 {
            names.put(0, &format!("← {}", d.first), note);
        }
        let after = self.columns.len() - d.first - d.shown;
        if after > 0 {
            names.put(d.labels + d.shown * d.cell, &format!("+{after} →"), note);
        }
        out.push(names.line());
        for i in 0..d.head - 1 {
            let mut strip = Strip::new(width);
            for c in d.first..d.first + d.shown {
                let x = self.line_x(d, c);
                let room = (d.labels + (c + 1 - d.first) * d.cell).saturating_sub(x + 1);
                let detail = self.columns[c].detail.lines().nth(i).unwrap_or("");
                strip.put(x, &truncate(detail, room), theme::muted());
            }
            out.push(strip.line());
        }
        out
    }

    /// The columns' lines alone.
    fn between(&self, d: Drawn, width: usize) -> Strip {
        let mut strip = Strip::new(width);
        for c in d.first..d.first + d.shown {
            strip.put(self.line_x(d, c), "│", source::decor(theme::faint()));
        }
        strip
    }

    fn row_line(&self, r: usize, d: Drawn, width: usize, cursor: Style) -> Line<'static> {
        let row = &self.rows[r];
        let mut strip = self.between(d, width);
        let tone = row.head.tone.as_deref().or(row.head.icon_tone.as_deref());
        let tone = tone.unwrap_or("accent");
        let glyph = |c: usize| {
            let value = &self.columns[c].value;
            let cell = row.cells.iter().find(|(column, _)| column == value);
            cell.map(|(_, glyph)| glyph.as_str())
                .filter(|g| !g.is_empty())
        };

        // the line runs on to the edge of what is shown when it goes on past it
        let held: Vec<usize> = (0..self.columns.len())
            .filter(|c| glyph(*c).is_some())
            .collect();
        let last_shown = d.first + d.shown;
        if let (Some(&from), Some(&to)) = (held.first(), held.last()) {
            let left = self.line_x(d, from.clamp(d.first, last_shown - 1));
            let right = match to < last_shown {
                true => self.line_x(d, to.max(d.first)),
                false => (d.labels + d.shown * d.cell).saturating_sub(1),
            };
            if from < last_shown && to >= d.first {
                let line = row.line.as_deref().unwrap_or("━");
                let style = source::decor(theme::tone(tone));
                (left..=right).for_each(|x| strip.put(x, line, style));
            }
        }

        let here = |column| self.at == Spot { row: Some(r), column };
        let name_w = d.labels.saturating_sub(1);
        row.head
            .draw(&mut strip, 0, name_w, |s| if here(None) { on(cursor, s) } else { s });
        if here(None) {
            strip.tint(0, name_w, cursor);
        }
        for c in d.first..last_shown {
            let (x, at) = (self.line_x(d, c), here(Some(c)));
            let style = theme::tone(tone).patch(theme::bold());
            match glyph(c) {
                Some(g) => strip.put(x, g, if at { on(cursor, style) } else { style }),
                None if at => strip.put(x, "·", source::decor(on(cursor, theme::muted()))),
                None => {}
            }
            if at {
                let from = x.saturating_sub(1);
                strip.tint(from, x + 2 - from, cursor);
            }
        }
        let after = d.labels + d.shown * d.cell;
        if last_shown == self.columns.len() && after + display_width(&row.head.detail) <= width {
            strip.put(after, &row.head.detail, theme::muted());
        }
        strip.line()
    }
}

/// `style` for text the cursor (drawn in `cursor`) is on.
fn on(cursor: Style, style: Style) -> Style {
    match cursor.fg {
        Some(_) => theme::on_selection(style),
        None => style,
    }
}

impl Component for Matrix {
    fn kind(&self) -> &'static str {
        "matrix"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        // the cursor stays on its row and its column when they move
        let value = |h: &Head| h.value.clone();
        let row = self
            .at
            .row
            .and_then(|r| self.rows.get(r))
            .map(|r| value(&r.head));
        let column = self.at.column.and_then(|c| self.columns.get(c)).map(value);
        if let Some(v) = get(p, "columns") {
            self.columns = v.as_array().into_iter().flatten().map(Head::read).collect();
        }
        if let Some(v) = get(p, "rows") {
            let read = |item: &Value| RowOf {
                head: Head::read(item),
                cells: match get(item, "cells") {
                    Some(Value::Map(cells)) => cells
                        .iter()
                        .map(|(k, v)| (display(k), display(v)))
                        .collect(),
                    _ => Vec::new(),
                },
                line: get(item, "line").filter(|v| !v.is_nil()).map(display),
            };
            self.rows = v.as_array().into_iter().flatten().map(read).collect();
        }
        if let Some(r) = self
            .rows
            .iter()
            .position(|r| Some(&r.head.value) == row.as_ref())
        {
            self.at.row = Some(r);
        }
        if let Some(c) = self
            .columns
            .iter()
            .position(|c| Some(&c.value) == column.as_ref())
        {
            self.at.column = Some(c);
        }
        if let Some(v) = get(p, "selected").filter(|v| !v.is_nil()) {
            let named = |k: &str| get(v, k).filter(|v| !v.is_nil()).map(display);
            let (row, column) = (named("row"), named("column"));
            self.at = Spot {
                row: self
                    .rows
                    .iter()
                    .position(|r| Some(&r.head.value) == row.as_ref()),
                column: self
                    .columns
                    .iter()
                    .position(|c| Some(&c.value) == column.as_ref()),
            };
        }
        self.at = self.clamped(self.at);
        upd_usize(p, "gap", &mut self.gap, 1);
        self.gap = self.gap.min(5);
        upd_bool(p, "report_cursor", &mut self.report_cursor, false);
        upd_keys(p, &mut self.keys);
        Ok(())
    }

    fn lines(&self, width: u16, ctx: &Ctx) -> Vec<Line<'static>> {
        let width = width as usize;
        if self.columns.is_empty() && self.rows.is_empty() {
            return vec![Line::from(Span::styled(word("(empty)"), theme::faint()))];
        }
        let d = self.layout(width);
        self.drawn.set(d);
        let cursor = match ctx.focused {
            true => theme::selection(),
            false => theme::inked(theme::current_row()),
        };
        let mut out = self.head_lines(d, width, cursor);
        for r in 0..self.rows.len() {
            out.extend((0..self.gap).map(|_| self.between(d, width).line()));
            out.push(self.row_line(r, d, width, cursor));
        }
        out
    }

    fn focusable(&self) -> bool {
        true
    }

    fn focus_row(&self) -> Option<u16> {
        Some(self.at.row.map_or(0, |r| self.row_at(r)) as u16)
    }

    fn on_input(&mut self, input: &Input, out: &mut Vec<Emit>) -> bool {
        let Input::Key { code, mods, .. } = input else {
            return false;
        };
        let Spot { row, column } = self.at;
        let plain = !mods.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        if let KeyCode::Char(c) = code {
            let Some((_, name)) = self.keys.iter().find(|(k, _)| k == c && plain) else {
                return false;
            };
            let mut pressed = vec![("key", name.as_str().into())];
            pressed.extend(self.spot_value(self.at));
            out.push(Emit::Change(map(pressed)));
            return true;
        }
        // one step back from the first is onto the names
        let back = |i: usize| i.checked_sub(1);
        let next = |i: Option<usize>, n: usize| Some(i.map_or(0, |i| i + 1)).filter(|i| *i < n);
        let last = self.columns.len().checked_sub(1);
        let to = match code {
            KeyCode::Up => row.map(|r| Spot { row: back(r), column }),
            KeyCode::Left => column.map(|c| Spot { row, column: back(c) }),
            KeyCode::Down => next(row, self.rows.len()).map(|r| Spot { row: Some(r), column }),
            KeyCode::Right => {
                next(column, self.columns.len()).map(|c| Spot { row, column: Some(c) })
            }
            KeyCode::Home if row.is_some() => Some(Spot { row, column: None }),
            KeyCode::Home => Some(Spot { row, column: Some(0) }),
            KeyCode::End => Some(Spot { row, column: last }),
            KeyCode::Enter => {
                self.select(out);
                return true;
            }
            _ => None,
        };
        match to {
            Some(to) if to != (Spot { row: None, column: None }) => {
                self.go(to, out);
                true
            }
            _ => false,
        }
    }

    fn on_mouse(&mut self, m: &Mouse, out: &mut Vec<Emit>) -> bool {
        if m.act != MouseAct::Click {
            return false;
        }
        let d = self.drawn.get();
        let (y, x) = (m.row as usize, m.col as usize);
        let row = match y < d.head {
            true => None,
            false => {
                let Some(r) = (0..self.rows.len()).find(|r| self.row_at(*r) == y) else {
                    return false;
                };
                Some(r)
            }
        };
        let column = match x.checked_sub(d.labels) {
            None => None,
            Some(x) if x < d.shown * d.cell => Some(d.first + x / d.cell.max(1)),
            Some(_) => return false,
        };
        let to = Spot { row, column };
        if to == (Spot { row: None, column: None }) {
            return false;
        }
        match to == self.at {
            true => self.select(out),
            false => self.go(to, out),
        }
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

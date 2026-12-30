//! `tree`: an expandable outline (files, a graph), with lazily loaded children.

use std::any::Any;

use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::text::{Line, Span};

use super::props::{upd_bool, upd_keys, upd_opt_str, upd_usize};
use super::scroll::WHEEL;
use super::text::truncate;
use super::{Component, Ctx, Emit, Input, Mouse, MouseAct, WidgetError};
use crate::proto::value::{display, get, map};
use crate::proto::Value;
use crate::text::words::word;
use crate::text::{clip, display_width, source, theme};

/// One row of a [`Tree`]: its depth, label, value and whether it can open.
#[derive(Debug, Clone)]
struct Row {
    depth: usize,
    label: String,
    detail: Option<String>,
    note: Option<String>,
    icon: Option<String>,
    value: String,
    /// None: a leaf; Some(open).
    open: Option<bool>,
    tone: Option<String>,
    icon_tone: Option<String>,
}

/// An outline: items `[{label, value, detail?, note?, icon?, tone?, icon_tone?, children?,
/// open?}]`. A `note` stands at the right end of its row.
/// ↑↓ move, → opens (or steps in), ← closes (or steps out), enter selects (`select` with the
/// value); a click selects, a click on ▸/▾ toggles. With a `height` the wheel scrolls the rows
/// and leaves the cursor where it is. The cursor stays on its item when the items change. An item with `children: true` (no list) can open and reports `change` with `{"expand": value}` so the app can load its children.
///
/// Opt-in: `report_cursor` (`change` `{"cursor": value}` when the user moves to another item),
/// `keys` (`{"s": "stop"}`: that character is `change` `{"key": "stop", "value": value}`),
/// `detail_align: "right"`, `cursor_mark` (a glyph before the item the cursor is on), and
/// `label_min` (rows are cut to fit: this much of a label stays, the detail goes first).
#[derive(Debug)]
pub struct Tree {
    items: Value,
    /// Values the user opened or closed, overriding `open` in the items.
    toggled: std::collections::HashMap<String, bool>,
    cursor: usize,
    height: usize,
    top: std::cell::Cell<usize>,
    /// The first row on the last draw (clicks map from it).
    drawn_top: std::cell::Cell<usize>,
    report_cursor: bool,
    keys: Vec<(char, String)>,
    detail_right: bool,
    cursor_mark: Option<String>,
    label_min: Option<usize>,
}

/// What of a label stays beside a note.
const LABEL_MIN: usize = 10;

impl Default for Tree {
    fn default() -> Self {
        Tree {
            items: Value::Array(Vec::new()),
            toggled: std::collections::HashMap::new(),
            cursor: 0,
            height: 0,
            top: std::cell::Cell::new(0),
            drawn_top: std::cell::Cell::new(0),
            report_cursor: false,
            keys: Vec::new(),
            detail_right: false,
            cursor_mark: None,
            label_min: None,
        }
    }
}

impl Tree {
    fn rows(&self) -> Vec<Row> {
        let mut out = Vec::new();
        fn walk(t: &Tree, items: &Value, depth: usize, out: &mut Vec<Row>) {
            for item in items.as_array().into_iter().flatten() {
                let text = |k: &str| get(item, k).filter(|v| !v.is_nil()).map(display);
                let label = text("label").unwrap_or_else(|| display(item));
                let value = text("value").unwrap_or_else(|| label.clone());
                let kids = get(item, "children");
                let has = kids.is_some_and(|k| {
                    k.as_bool().unwrap_or(false) || k.as_array().is_some_and(|a| !a.is_empty())
                });
                let default_open = get(item, "open").and_then(Value::as_bool).unwrap_or(false);
                let open = has.then(|| *t.toggled.get(&value).unwrap_or(&default_open));
                out.push(Row {
                    depth,
                    label,
                    detail: text("detail"),
                    note: text("note").filter(|n| !n.is_empty()),
                    icon: text("icon"),
                    value,
                    open,
                    tone: text("tone"),
                    icon_tone: text("icon_tone"),
                });
                if open == Some(true) {
                    if let Some(k) = kids.filter(|k| k.as_array().is_some()) {
                        walk(t, k, depth + 1, out);
                    }
                }
            }
        }
        walk(self, &self.items, 0, &mut out);
        out
    }

    fn set_open(&mut self, row: &Row, open: bool, out: &mut Vec<Emit>) {
        self.toggled.insert(row.value.clone(), open);
        if open {
            out.push(Emit::Change(map(vec![("expand", row.value.as_str().into())])));
        }
    }

    /// Reports the item the cursor came to from row `before`.
    fn moved(&self, before: usize, rows: &[Row], out: &mut Vec<Emit>) {
        if let Some(r) = rows
            .get(self.cursor)
            .filter(|_| self.report_cursor && self.cursor != before)
        {
            out.push(Emit::Change(map(vec![("cursor", r.value.as_str().into())])));
        }
    }

    /// Columns the cursor mark takes before every row.
    fn gutter(&self) -> usize {
        self.cursor_mark
            .as_ref()
            .map_or(0, |mark| display_width(mark) + 1)
    }

    fn row_line(&self, r: &Row, at_cursor: bool, focused: bool, width: usize) -> Line<'static> {
        let on = |style| match at_cursor && focused {
            true => theme::on_selection(style),
            false => style,
        };
        let mark = match r.open {
            Some(true) => "▾ ",
            Some(false) => "▸ ",
            None => "  ",
        };
        let mut spans = Vec::new();
        if let Some(cursor) = &self.cursor_mark {
            spans.push(match at_cursor {
                true => Span::styled(format!("{cursor} "), source::decor(on(theme::accent()))),
                false => source::blank(self.gutter()),
            });
        }
        spans.push(Span::raw("  ".repeat(r.depth)));
        spans.push(Span::styled(mark, source::decor(on(theme::faint()))));

        let tone = on(r.tone.as_deref().map(theme::tone).unwrap_or_default());
        if let Some(icon) = &r.icon {
            let own = r.icon_tone.as_deref().map(theme::tone);
            spans.push(Span::styled(format!("{icon} "), source::decor(own.map_or(tone, on))));
        }

        let detail = r.detail.as_deref().filter(|d| !d.is_empty());
        let muted = on(theme::muted());
        if r.note.is_some() || self.label_min.is_some() {
            let used: usize = spans.iter().map(|s| display_width(&s.content)).sum();
            let (label, rest) = self.fitted(r, width.saturating_sub(used));
            spans.push(Span::styled(label, tone));
            spans.push(Span::styled(rest, muted));
            return clip(Line::from(spans), width);
        }
        match detail {
            Some(d) if self.detail_right => {
                // short of room the detail keeps up to half of it, and the label the rest
                let used: usize = spans.iter().map(|s| display_width(&s.content)).sum();
                let room = width.saturating_sub(used);
                let (label_w, detail_w) = (display_width(&r.label), display_width(d));
                let detail =
                    truncate(d, detail_w.min((room / 2).max(room.saturating_sub(label_w + 2))));
                let left = room.saturating_sub(display_width(&detail) + 2);
                let label = truncate(&r.label, left);
                let gap = (left + 2).saturating_sub(display_width(&label));
                spans.push(Span::styled(label, tone));
                spans.push(source::blank(gap));
                spans.push(Span::styled(detail, muted));
            }
            Some(d) => {
                spans.push(Span::styled(r.label.clone(), tone));
                spans.push(Span::styled(format!("  {d}"), muted));
            }
            None => spans.push(Span::styled(r.label.clone(), tone)),
        }
        clip(Line::from(spans), width)
    }

    /// The label and what follows it, cut to `room`: the detail first, then the note.
    fn fitted(&self, r: &Row, room: usize) -> (String, String) {
        const GAP: usize = 2;
        let cut = |text: &str, cells: usize| match cells {
            _ if display_width(text) <= cells => text.to_owned(),
            0..=3 => String::new(),
            _ => {
                let short = truncate(text, cells);
                format!("{}…", short.trim_end_matches('…').trim_end())
            }
        };
        let note = r.note.as_deref().unwrap_or_default();
        let least = self.label_min.unwrap_or(LABEL_MIN);
        let label = cut(
            &r.label,
            least
                .max(room.saturating_sub(display_width(note) + GAP))
                .min(room),
        );
        let room = room.saturating_sub(display_width(&label) + GAP);
        let note = cut(note, room);
        let note_w = display_width(&note);
        let beside = if note.is_empty() { 0 } else { note_w + GAP };
        let detail = r.detail.as_deref().unwrap_or_default();
        let detail = cut(detail, room.saturating_sub(beside));
        if note.is_empty() && detail.is_empty() {
            return (label, String::new());
        }
        let gap = match note.is_empty() {
            true => 0,
            false => room - note_w - display_width(&detail),
        };
        (label, format!("{}{detail}{}{note}", " ".repeat(GAP), " ".repeat(gap)))
    }

    /// The first row shown of `count`.
    fn first_row(&self, count: usize) -> usize {
        match self.height {
            0 => 0,
            height => self.top.get().min(count.saturating_sub(height)),
        }
    }

    /// Whether the cursor's row is among the ones shown of `count`.
    fn cursor_shown(&self, count: usize) -> bool {
        let first = self.first_row(count);
        self.height == 0 || (first..first + self.height).contains(&self.cursor)
    }

    /// Scrolls as little as brings the cursor's row into view.
    fn reveal_cursor(&self, count: usize) {
        if self.height > 0 {
            let first = self.first_row(count);
            let least = (self.cursor + 1).saturating_sub(self.height);
            self.top.set(first.clamp(least, self.cursor));
        }
    }

    /// Scrolls by a step of the wheel; returns whether it moved.
    fn wheel(&self, up: bool, count: usize) -> bool {
        let first = self.first_row(count);
        let next = match up {
            true => first.saturating_sub(WHEEL),
            false => first + WHEEL,
        };
        self.top.set(next);
        self.top.set(self.first_row(count));
        self.top.get() != first
    }

    fn select(&mut self, rows: &[Row], out: &mut Vec<Emit>) {
        if let Some(r) = rows.get(self.cursor) {
            out.push(Emit::Select { index: self.cursor as u32, value: r.value.as_str().into() });
        }
    }
}

impl Component for Tree {
    fn kind(&self) -> &'static str {
        "tree"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        let before = self.rows();
        let on = before.get(self.cursor).map(|r| r.value.clone());
        let mut follow = self.cursor_shown(before.len());
        if let Some(v) = get(p, "items") {
            self.items = v.clone();

            // the cursor stays on its item; of several with its value, on the nearest
            let rows = self.rows();
            let same = |i: &usize| Some(&rows[*i].value) == on.as_ref();
            if let Some(i) = (0..rows.len())
                .filter(same)
                .min_by_key(|i| i.abs_diff(self.cursor))
            {
                self.cursor = i;
            }
        }
        upd_bool(p, "report_cursor", &mut self.report_cursor, false);
        upd_keys(p, &mut self.keys);
        upd_opt_str(p, "cursor_mark", &mut self.cursor_mark);
        if let Some(v) = get(p, "detail_align") {
            self.detail_right = v.as_str() == Some("right");
        }
        upd_usize(p, "height", &mut self.height, 0);
        if let Some(v) = get(p, "label_min") {
            self.label_min = v.as_u64().map(|n| n as usize);
        }
        if let Some(v) = get(p, "selected").filter(|v| !v.is_nil()) {
            let want = display(v);
            if let Some(i) = self.rows().iter().position(|r| r.value == want) {
                follow |= i != self.cursor || on != Some(want);
                self.cursor = i;
            }
        }
        let count = self.rows().len();
        self.cursor = self.cursor.min(count.saturating_sub(1));
        // a row the wheel left stays out of view until the application or a key moves to one
        if follow {
            self.reveal_cursor(count);
        }
        Ok(())
    }

    fn lines(&self, width: u16, ctx: &Ctx) -> Vec<Line<'static>> {
        let rows = self.rows();
        if rows.is_empty() {
            return vec![Line::from(Span::styled(word("(empty)"), theme::faint()))];
        }
        let (start, end) = if self.height > 0 && rows.len() > self.height {
            let first = self.first_row(rows.len());
            (first, first + self.height)
        } else {
            (0, rows.len())
        };
        self.drawn_top.set(start);
        rows[start..end]
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let at = start + i;
                let mut line = self.row_line(r, at == self.cursor, ctx.focused, width as usize);
                if at == self.cursor {
                    let style = match ctx.focused {
                        true => theme::selection(),
                        false => theme::inked(theme::current_row()),
                    };
                    // on its own text: what a container draws before it is not of the row
                    for span in &mut line.spans {
                        span.style = style.patch(span.style);
                    }
                }
                line
            })
            .collect()
    }

    fn focusable(&self) -> bool {
        true
    }

    fn focus_row(&self) -> Option<u16> {
        let row = self.cursor.saturating_sub(self.drawn_top.get());
        let last = self.height.checked_sub(1).unwrap_or(row);
        Some(row.min(last) as u16)
    }

    fn reveal(&mut self) {
        self.reveal_cursor(self.rows().len());
    }

    fn on_input(&mut self, input: &Input, out: &mut Vec<Emit>) -> bool {
        let Input::Key { code, mods, .. } = input else {
            return false;
        };
        let rows = self.rows();
        let before = self.cursor;
        let Some(row) = rows.get(self.cursor).cloned() else {
            return false;
        };
        let plain = !mods.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let action = |c: &char| self.keys.iter().find(|(k, _)| k == c && plain);
        match code {
            KeyCode::Char(c) if action(c).is_some() => {
                let name = action(c).map_or("", |(_, name)| name.as_str());
                let pressed = vec![("key", name.into()), ("value", row.value.as_str().into())];
                out.push(Emit::Change(map(pressed)));
            }
            KeyCode::Up if self.cursor > 0 => self.cursor -= 1,
            KeyCode::Down if self.cursor + 1 < rows.len() => self.cursor += 1,
            KeyCode::Up | KeyCode::Down if !self.cursor_shown(rows.len()) => {}
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = rows.len() - 1,
            KeyCode::Right if row.open == Some(false) => self.set_open(&row, true, out),
            KeyCode::Right if row.open == Some(true) && self.cursor + 1 < rows.len() => {
                self.cursor += 1;
            }
            KeyCode::Left if row.open == Some(true) => self.set_open(&row, false, out),
            KeyCode::Left if row.depth > 0 => {
                // step out to the parent row
                if let Some(p) = rows[..self.cursor]
                    .iter()
                    .rposition(|r| r.depth < row.depth)
                {
                    self.cursor = p;
                }
            }
            KeyCode::Enter => self.select(&rows, out),
            KeyCode::Char(' ') if row.open.is_some() => {
                self.set_open(&row, row.open != Some(true), out)
            }
            _ => return false,
        }
        self.moved(before, &rows, out);
        self.reveal();
        true
    }

    fn on_mouse(&mut self, m: &Mouse, out: &mut Vec<Emit>) -> bool {
        let rows = self.rows();
        match m.act {
            MouseAct::ScrollUp => return self.wheel(true, rows.len()),
            MouseAct::ScrollDown => return self.wheel(false, rows.len()),
            MouseAct::Middle => return false,
            MouseAct::Click => {}
        }
        let at = self.drawn_top.get() + m.row as usize;
        let Some(row) = rows.get(at).cloned() else {
            return false;
        };
        let before = std::mem::replace(&mut self.cursor, at);
        self.moved(before, &rows, out);
        let mark = self.gutter() + row.depth * 2;
        if row.open.is_some() && (mark..mark + 2).contains(&(m.col as usize)) {
            self.set_open(&row, row.open != Some(true), out);
        } else {
            self.select(&rows, out);
        }
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

//! Data components: `kv` (aligned fields), `table` and `footer`.

use std::any::Any;

use crossterm::event::KeyCode;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::props::{upd_bool, upd_str, upd_usize};
use super::text::truncate;
use super::{Component, Ctx, Emit, Input, Mouse, MouseAct, WidgetError};
use crate::proto::value::{display, get, str_of};
use crate::proto::Value;
use crate::text::words::fill;
use crate::text::{display_width, source, theme, wrap_spans};

/// Label/value rows with the labels aligned.
#[derive(Debug, Default)]
pub struct Kv {
    fields: Vec<(String, String)>,
}

impl Component for Kv {
    fn kind(&self) -> &'static str {
        "kv"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        match get(p, "fields") {
            Some(Value::Array(items)) => {
                self.fields = items
                    .iter()
                    .map(|f| {
                        let label = str_of(f, "label").unwrap_or_default().to_owned();
                        let value = get(f, "value").map(display).unwrap_or_default();
                        (label, value)
                    })
                    .collect();
            }
            Some(Value::Map(entries)) => {
                self.fields = entries
                    .iter()
                    .map(|(k, v)| (display(k), display(v)))
                    .collect();
            }
            Some(_) => self.fields.clear(),
            None => {}
        }
        Ok(())
    }

    fn lines(&self, width: u16, _ctx: &Ctx) -> Vec<Line<'static>> {
        let lw = self
            .fields
            .iter()
            .map(|(l, _)| display_width(l))
            .max()
            .unwrap_or(0)
            .min(width as usize / 2);
        let mut out = Vec::new();
        for (label, value) in &self.fields {
            let pad = lw.saturating_sub(display_width(label));
            let head = format!("{}{}  ", truncate(label, lw), " ".repeat(pad));
            let avail = (width as usize).saturating_sub(lw + 2).max(1);
            for (i, line) in wrap_spans(&[Span::raw(value.clone())], avail)
                .into_iter()
                .enumerate()
            {
                let lead = if i == 0 {
                    Span::styled(head.clone(), theme::muted())
                } else {
                    source::blank(lw + 2)
                };
                let mut spans = vec![lead];
                spans.extend(line.spans);
                out.push(Line::from(spans));
            }
        }
        out
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// One column: its key and header, and whether its cells stand at the right.
#[derive(Debug, Default, Clone)]
struct TableColumn {
    key: String,
    label: String,
    right: bool,
}

/// Rows under a header; rows are arrays or maps keyed by column key. `borders: false` leaves
/// blanks between the columns. `sortable` makes the header focusable: ←/→ move over the names,
/// enter or a click emits `select` with the column's key; `sorted` (`{key, desc}`) marks the
/// column the owner sorted by.
#[derive(Debug)]
pub struct Table {
    columns: Vec<TableColumn>,
    rows: Vec<Vec<String>>,
    max_rows: usize,
    borders: bool,
    sortable: bool,
    sorted: Option<(String, bool)>,
    /// The column name the keys are on.
    at: usize,
    /// Where each column was drawn last (clicks map from it).
    drawn: std::cell::RefCell<Vec<usize>>,
}

impl Default for Table {
    fn default() -> Self {
        Table {
            columns: Vec::new(),
            rows: Vec::new(),
            max_rows: 0,
            borders: true,
            sortable: false,
            sorted: None,
            at: 0,
            drawn: Default::default(),
        }
    }
}

impl Table {
    /// A header with room for the sort mark where it can appear.
    fn header(&self, column: &TableColumn) -> String {
        let mark = match &self.sorted {
            Some((key, desc)) if *key == column.key => [" ▴", " ▾"][usize::from(*desc)],
            _ if self.sortable => "  ",
            _ => "",
        };
        format!("{}{mark}", column.label)
    }

    fn pick(&self, out: &mut Vec<Emit>) {
        if let Some(column) = self.columns.get(self.at) {
            let value = Value::from(column.key.as_str());
            out.push(Emit::Select { index: self.at as u32, value });
        }
    }

    fn row_of(&self, row: &Value) -> Vec<String> {
        match row {
            Value::Array(cells) => cells.iter().map(display).collect(),
            Value::Map(_) => self
                .columns
                .iter()
                .map(|c| get(row, &c.key).map(display).unwrap_or_default())
                .collect(),
            other => vec![display(other)],
        }
    }
}

impl Component for Table {
    fn kind(&self) -> &'static str {
        "table"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        if let Some(cols) = get(p, "columns") {
            self.columns = cols
                .as_array()
                .map(|cols| {
                    cols.iter()
                        .map(|c| match c {
                            Value::Map(_) => {
                                let key = str_of(c, "key").unwrap_or_default().to_owned();
                                let label = str_of(c, "label").map_or(key.clone(), str::to_owned);
                                let right = str_of(c, "align") == Some("right");
                                TableColumn { key, label, right }
                            }
                            other => TableColumn {
                                key: display(other),
                                label: display(other),
                                right: false,
                            },
                        })
                        .collect()
                })
                .unwrap_or_default();
        }
        if let Some(rows) = get(p, "rows") {
            let rows: Vec<Value> = rows.as_array().cloned().unwrap_or_default();
            self.rows = rows.iter().map(|r| self.row_of(r)).collect();
        }
        upd_usize(p, "max_rows", &mut self.max_rows, 0);
        upd_bool(p, "borders", &mut self.borders, true);
        upd_bool(p, "sortable", &mut self.sortable, false);
        if let Some(v) = get(p, "sorted") {
            let desc = get(v, "desc").and_then(Value::as_bool).unwrap_or(false);
            self.sorted = str_of(v, "key").map(|key| (key.to_owned(), desc));
        }
        self.at = self.at.min(self.columns.len().saturating_sub(1));
        Ok(())
    }

    fn focusable(&self) -> bool {
        self.sortable && !self.columns.is_empty()
    }

    fn on_input(&mut self, input: &Input, out: &mut Vec<Emit>) -> bool {
        let Input::Key { code, .. } = input else {
            return false;
        };
        match code {
            KeyCode::Left => self.at = self.at.saturating_sub(1),
            KeyCode::Right => self.at = (self.at + 1).min(self.columns.len().saturating_sub(1)),
            KeyCode::Enter | KeyCode::Char(' ') => self.pick(out),
            _ => return false,
        }
        true
    }

    fn on_mouse(&mut self, m: &Mouse, out: &mut Vec<Emit>) -> bool {
        if !self.sortable || m.act != MouseAct::Click || m.row != 0 {
            return false;
        }
        let at = self
            .drawn
            .borrow()
            .iter()
            .rposition(|x| *x <= m.col as usize);
        self.at = at.unwrap_or(0).min(self.columns.len().saturating_sub(1));
        self.pick(out);
        true
    }

    fn append(&mut self, data: &Value) -> Result<(), WidgetError> {
        match data {
            Value::Array(items) if items.iter().all(|i| i.is_array() || i.is_map()) => {
                let rows: Vec<Vec<String>> = items.iter().map(|r| self.row_of(r)).collect();
                self.rows.extend(rows);
            }
            row => {
                let row = self.row_of(row);
                self.rows.push(row);
            }
        }
        Ok(())
    }

    fn lines(&self, width: u16, ctx: &Ctx) -> Vec<Line<'static>> {
        let ncols = self
            .columns
            .len()
            .max(self.rows.iter().map(Vec::len).max().unwrap_or(0));
        if ncols == 0 {
            return Vec::new();
        }
        let header: Vec<String> = (0..ncols)
            .map(|i| {
                self.columns
                    .get(i)
                    .map(|c| self.header(c))
                    .unwrap_or_default()
            })
            .collect();
        let skip = match self.max_rows {
            0 => 0,
            n => self.rows.len().saturating_sub(n),
        };
        let rows = &self.rows[skip..];
        let mut widths: Vec<usize> = header.iter().map(|h| display_width(h).max(1)).collect();
        for row in rows {
            for (i, cell) in row.iter().enumerate().take(ncols) {
                widths[i] = widths[i].max(display_width(cell));
            }
        }
        let budget = (width as usize).saturating_sub(3 * (ncols - 1)).max(ncols);
        while widths.iter().sum::<usize>() > budget {
            let (i, _) = widths.iter().enumerate().max_by_key(|(_, w)| **w).unwrap();
            if widths[i] <= 3 {
                break;
            }
            widths[i] -= 1;
        }
        *self.drawn.borrow_mut() = widths
            .iter()
            .scan(0, |x, w| Some(std::mem::replace(x, *x + w + 3)))
            .collect();
        // `on`: the column whose cell is drawn as the selection
        let render = |cells: &[String], style: Style, on: Option<usize>| {
            let mut spans = Vec::new();
            for (i, w) in widths.iter().enumerate() {
                match i {
                    0 => {}
                    _ if self.borders => spans.extend(source::column_border(theme::muted())),
                    _ => spans.push(source::blank(3)),
                }
                let cell = truncate(cells.get(i).map(String::as_str).unwrap_or(""), *w);
                let pad = source::blank(w.saturating_sub(display_width(&cell)));
                let style = match on == Some(i) {
                    true => style.patch(theme::selection()),
                    false => style,
                };
                let cell = Span::styled(cell, style);
                match self.columns.get(i).is_some_and(|c| c.right) {
                    true => spans.extend([pad, cell]),
                    false => spans.extend([cell, pad]),
                }
            }
            Line::from(spans)
        };
        let on = (ctx.focused && self.sortable).then_some(self.at);
        let mut out = vec![render(&header, theme::bold(), on)];
        let join = if self.borders {
            "─┼─"
        } else {
            "───"
        };
        let sep = widths
            .iter()
            .map(|w| "─".repeat(*w))
            .collect::<Vec<_>>()
            .join(join);
        out.push(Line::from(Span::styled(sep, source::rule(theme::muted()))));
        if skip > 0 {
            out.push(Line::from(Span::styled(
                fill("… {n} earlier rows", &[("n", &skip)]),
                theme::muted(),
            )));
        }
        for row in rows {
            out.push(render(row, Style::default(), None));
        }
        out
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// One status line: left text, right text aligned to the edge.
#[derive(Debug, Default)]
pub struct Footer {
    left: String,
    right: String,
}

impl Component for Footer {
    fn kind(&self) -> &'static str {
        "footer"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        upd_str(p, "left", &mut self.left);
        upd_str(p, "right", &mut self.right);
        Ok(())
    }

    fn lines(&self, width: u16, _ctx: &Ctx) -> Vec<Line<'static>> {
        let width = width as usize;
        let right = truncate(&self.right, width / 2);
        let rw = display_width(&right);
        let left = truncate(&self.left, width.saturating_sub(rw + 1));
        let gap = width.saturating_sub(display_width(&left) + rw);
        vec![Line::from(vec![
            Span::styled(left, theme::muted()),
            Span::raw(" ".repeat(gap)),
            Span::styled(right, theme::muted()),
        ])]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

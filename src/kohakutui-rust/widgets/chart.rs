//! `chart`: a multi-row braille line chart that keeps a whole run, not a sliding window; or
//! (`mode: "scatter"`) the points of two measures against each other.
//!
//! Each series keeps every value until `max_points`, then halves itself by averaging pairs, so
//! memory stays bounded while the curve still spans step 1 to now. Rendering buckets the values
//! into two dot columns per cell and joins neighbouring columns with vertical strokes. A scatter
//! draws one mark per cell, a heavier one where several points share it. An area
//! (`mode: "area"`) fills what is under each line, in eighths of a cell.
//!
//! `labels` names the places under the plot; `end_labels` writes each series' name and last value
//! at the end of its line instead of in the legend, while the plot leaves room for them.

use std::any::Any;
use std::collections::VecDeque;

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::palette::Palette;
use super::props::{upd_bool, upd_opt_num, upd_str, upd_strings, upd_usize};
use super::{Component, Ctx, WidgetError};
use crate::proto::value::{display, get, num};
use crate::proto::Value;
use crate::text::words::word;
use crate::text::{clip, display_width, source, theme};

/// Braille dot bits for (column 0..2, row 0..4) inside one cell.
const DOT: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Mode {
    #[default]
    Line,
    Area,
    Scatter,
}

/// A cell filled from below, by eighths.
const FILL: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

#[derive(Debug, Default)]
struct Series {
    name: String,
    values: Vec<f64>,
    /// How many appended values each kept value stands for.
    stride: u64,
    count: u64,
    last: Option<f64>,
    nans: u64,
    /// What a scatter draws, oldest first.
    points: VecDeque<(f64, f64)>,
}

impl Series {
    fn push(&mut self, v: f64, cap: usize) {
        self.count += 1;
        self.last = Some(v);
        if v.is_nan() {
            self.nans += 1;
        }
        self.values.push(v);
        if self.values.len() > cap.max(16) {
            self.values = self.values.chunks(2).map(mean).collect();
            self.stride = self.stride.max(1) * 2;
        }
    }
}

/// The finite values' lowest and highest, widened when they are one point; `min` and `max`
/// override either end. None without any value.
fn range(
    values: impl Iterator<Item = f64>,
    min: Option<f64>,
    max: Option<f64>,
) -> Option<(f64, f64)> {
    let (lo, hi) = values
        .filter(|v| v.is_finite())
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
    if !lo.is_finite() {
        return None;
    }
    let (mut lo, mut hi) = (min.unwrap_or(lo), max.unwrap_or(hi));
    if hi <= lo {
        let pad = if lo == 0.0 { 1.0 } else { lo.abs() * 0.1 };
        lo -= pad;
        hi += pad;
    }
    Some((lo, hi))
}

/// Mean of the finite values, NaN when there are none.
fn mean(vals: &[f64]) -> f64 {
    let finite: Vec<f64> = vals.iter().copied().filter(|v| v.is_finite()).collect();
    match finite.len() {
        0 => f64::NAN,
        n => finite.iter().sum::<f64>() / n as f64,
    }
}

/// The row `v` falls on of `rows`, counted from the top.
fn row_of(v: f64, (lo, hi): (f64, f64), rows: usize) -> usize {
    let t = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
    rows - 1 - (t * (rows - 1) as f64).round() as usize
}

/// `labels` at even steps over `width` columns, the first and the last at its ends and the others
/// centred on their place; one that would touch its neighbour is left out.
fn spread(labels: &[String], width: usize) -> String {
    let last = labels.len() - 1;
    let start = |i: usize| {
        let w = display_width(&labels[i]);
        let at = (i * width.saturating_sub(1)).checked_div(last).unwrap_or(0);
        at.saturating_sub(if i == 0 { 0 } else { w / 2 })
            .min(width.saturating_sub(w))
    };
    let mut out = String::new();
    for (i, label) in labels.iter().enumerate() {
        let used = display_width(&out);
        let fits = |from: usize| from == 0 || start(i) > from;
        let clear = i == last || start(i) + display_width(label) < start(last);
        if fits(used) && clear {
            out.push_str(&" ".repeat(start(i) - used));
            out.push_str(label);
        }
    }
    out
}

#[derive(Debug)]
pub struct Chart {
    label: String,
    unit: String,
    height: usize,
    digits: usize,
    max_points: usize,
    y_min: Option<f64>,
    y_max: Option<f64>,
    series: Vec<Series>,
    mode: Mode,
    labels: Vec<String>,
    end_labels: bool,
    colors: Palette,
}

/// The plot being drawn: a glyph and the series that drew it last, per cell.
struct Plot {
    width: usize,
    height: usize,
    cells: Vec<Vec<Option<(char, usize)>>>,
}

impl Default for Chart {
    fn default() -> Self {
        Chart {
            label: String::new(),
            unit: String::new(),
            height: 8,
            digits: 4,
            max_points: 20_000,
            y_min: None,
            y_max: None,
            series: Vec::new(),
            mode: Mode::Line,
            labels: Vec::new(),
            end_labels: false,
            colors: Palette::default(),
        }
    }
}

impl Chart {
    fn series_mut(&mut self, name: &str) -> &mut Series {
        let i = match self.series.iter().position(|s| s.name == name) {
            Some(i) => i,
            None => {
                self.series
                    .push(Series { name: name.to_owned(), stride: 1, ..Series::default() });
                self.series.len() - 1
            }
        };
        &mut self.series[i]
    }

    fn push(&mut self, name: &str, data: &Value) -> Result<(), WidgetError> {
        let scatter = self.mode == Mode::Scatter;
        let bad = || WidgetError::BadProp {
            prop: "data",
            reason: match scatter {
                true => "a scatter chart takes [x, y], lists of them or {series: points}",
                false => "chart append takes numbers, lists of numbers or {series: numbers}",
            }
            .into(),
        };
        let cap = self.max_points;
        if scatter {
            let points = &mut self.series_mut(name).points;
            // one [x, y], or a list of them
            let items = data.as_array().ok_or_else(bad)?;
            let one = items.first().is_some_and(|v| v.as_array().is_none());
            for item in if one {
                std::slice::from_ref(data)
            } else {
                items
            } {
                let xy: Vec<f64> = item
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(num)
                    .collect();
                let &[x, y] = xy.as_slice() else {
                    return Err(bad());
                };
                points.push_back((x, y));
            }
            let over = points.len().saturating_sub(cap.max(16));
            points.drain(..over);
            return Ok(());
        }
        match data {
            Value::Array(items) => {
                for v in items {
                    let v = num(v).ok_or_else(bad)?;
                    self.series_mut(name).push(v, cap);
                }
            }
            v => {
                let v = num(v).ok_or_else(bad)?;
                self.series_mut(name).push(v, cap);
            }
        }
        Ok(())
    }

    fn fmt(&self, v: f64) -> String {
        self.with_digits(v, self.digits)
    }

    /// The top, middle and bottom of the axis, with as many decimals as tell them apart.
    fn ticks(&self, lo: f64, hi: f64) -> [String; 3] {
        let written = |digits| [hi, (hi + lo) / 2.0, lo].map(|v| self.with_digits(v, digits));
        (self.digits..self.digits + 4)
            .map(written)
            .find(|[top, middle, bottom]| top != middle && middle != bottom)
            .unwrap_or_else(|| written(self.digits))
    }

    fn with_digits(&self, v: f64, digits: usize) -> String {
        if !v.is_finite() {
            return format!("{v}");
        }
        let a = v.abs();
        if a != 0.0 && !(1e-3..1e6).contains(&a) {
            format!("{v:.2e}")
        } else {
            format!("{v:.prec$}", prec = digits)
        }
    }

    /// The label, then (`legend`) every series; without the legend only those with NaNs.
    fn header(&self, width: usize, legend: bool) -> Line<'static> {
        let mut spans = vec![Span::styled(self.label.clone(), theme::bold())];
        for (i, s) in self.series.iter().enumerate() {
            if !legend && s.nans == 0 {
                continue;
            }
            let value = s.last.map(|v| self.fmt(v)).unwrap_or_default();
            spans.push(Span::raw("  "));
            spans.push(Span::styled("■ ", self.colors.style(i)));
            let value_style = match s.last {
                Some(v) if !v.is_finite() => theme::danger(),
                _ => Style::default(),
            };
            spans.push(Span::styled(format!("{} ", s.name), theme::muted()));
            spans.push(Span::styled(value, value_style));
            if s.nans > 0 {
                spans.push(Span::styled(format!(" ({} nan)", s.nans), theme::danger()));
            }
        }
        clip(Line::from(spans), width)
    }

    fn y_range(&self) -> Option<(f64, f64)> {
        let lines = self.series.iter().flat_map(|s| s.values.iter().copied());
        let points = self.series.iter().flat_map(|s| s.points.iter());
        match self.mode {
            Mode::Scatter => {
                let drawn = points.filter(|(x, y)| x.is_finite() && y.is_finite());
                range(drawn.map(|p| p.1), self.y_min, self.y_max)
            }
            // the filled part is read from zero
            Mode::Area => range(lines.chain([0.0]), self.y_min, self.y_max),
            Mode::Line => range(lines, self.y_min, self.y_max),
        }
    }

    /// Where each series ends, as (row, series, text), one per row and close to its line; empty
    /// when they are not asked for or leave the plot less than half of `room`.
    fn ends(
        &self,
        room: usize,
        height: usize,
        (lo, hi): (f64, f64),
    ) -> Vec<(usize, usize, String)> {
        let mut out: Vec<(usize, usize, String)> = Vec::new();
        if !self.end_labels || self.mode == Mode::Scatter || self.series.len() > height {
            return out;
        }
        for (i, s) in self.series.iter().enumerate() {
            let Some(last) = s.values.iter().rev().find(|v| v.is_finite()) else {
                continue;
            };
            let shown = s.last.map(|v| self.fmt(v)).unwrap_or_default();
            let at = row_of(*last, (lo, hi), height * 4) / 4;
            let free = |row: &usize| out.iter().all(|(taken, _, _)| taken != row);
            if let Some(row) = (0..height).filter(free).min_by_key(|r| r.abs_diff(at)) {
                out.push((row, i, format!("{} {shown}", s.name)));
            }
        }
        let widest = out.iter().map(|(_, _, t)| display_width(t) + 1).max();
        if widest.is_some_and(|w| w * 2 > room) {
            out.clear();
        }
        out
    }

    fn draw_lines(&self, plot: &mut Plot, y_range: (f64, f64)) {
        let mut bits = vec![vec![0u8; plot.width]; plot.height];
        for (si, s) in self.series.iter().enumerate() {
            let mut prev: Option<usize> = None;
            for (x, v) in Self::columns(&s.values, plot.width * 2)
                .into_iter()
                .enumerate()
            {
                let Some(v) = v else {
                    prev = None;
                    continue;
                };
                let y = row_of(v, y_range, plot.height * 4);
                let (a, b) = match prev {
                    Some(p) => (p.min(y), p.max(y)),
                    None => (y, y),
                };
                for yy in a..=b {
                    let (cx, cy) = (x / 2, yy / 4);
                    bits[cy][cx] |= DOT[x % 2][yy % 4];
                    let glyph = char::from_u32(0x2800 + u32::from(bits[cy][cx])).unwrap_or(' ');
                    plot.cells[cy][cx] = Some((glyph, si));
                }
                prev = Some(y);
            }
        }
    }

    /// Fills what is under each series, the highest one first, so a lower one stays in sight.
    fn draw_areas(&self, plot: &mut Plot, y_range: (f64, f64)) {
        let mut order: Vec<usize> = (0..self.series.len()).collect();
        let height = |i: &usize| mean(&self.series[*i].values);
        order.sort_by(|a, b| height(b).total_cmp(&height(a)));
        let eighths = plot.height * 8;
        for si in order {
            let values = Self::columns(&self.series[si].values, plot.width);
            for (x, v) in values.into_iter().enumerate() {
                let Some(v) = v else { continue };
                let filled = eighths - row_of(v, y_range, eighths);
                for (row, cells) in plot.cells.iter_mut().rev().enumerate() {
                    let here = filled.saturating_sub(row * 8).min(8);
                    if here > 0 {
                        cells[x] = Some((FILL[here - 1], si));
                    }
                }
            }
        }
    }

    /// Draws the points; returns the range of their x.
    fn draw_points(&self, plot: &mut Plot, y_range: (f64, f64)) -> (f64, f64) {
        let drawn = |s: &'_ Series| -> Vec<(f64, f64)> {
            let finite = |(x, y): &&(f64, f64)| x.is_finite() && y.is_finite();
            s.points.iter().filter(finite).copied().collect()
        };
        let all = self.series.iter().flat_map(drawn);
        let x_range = range(all.map(|p| p.0), None, None).unwrap_or((0.0, 1.0));
        for (si, s) in self.series.iter().enumerate() {
            for (x, y) in drawn(s) {
                let cx = plot.width - 1 - row_of(x, x_range, plot.width);
                let cell = &mut plot.cells[row_of(y, y_range, plot.height)][cx];
                let glyph = if cell.is_some() { '●' } else { '•' };
                *cell = Some((glyph, si));
            }
        }
        x_range
    }

    /// What stands under a plot of `width` columns: `labels` spread over it, else its two ends.
    fn x_axis(&self, width: usize, x_range: Option<(f64, f64)>) -> String {
        if !self.labels.is_empty() {
            return spread(&self.labels, width);
        }
        let (left, right) = match x_range {
            Some((lo, hi)) => (self.fmt(lo), self.fmt(hi)),
            None => {
                let count = self.series.iter().map(|s| s.count).max().unwrap_or(0);
                ("1".to_owned(), count.to_string())
            }
        };
        let right = match self.unit.as_str() {
            "" => right,
            unit => format!("{right} {unit}"),
        };
        let gap = width.saturating_sub(display_width(&left) + display_width(&right));
        format!("{left}{}{right}", " ".repeat(gap))
    }

    /// Per dot column, the series value there (None for no data or all-NaN).
    fn columns(values: &[f64], dots: usize) -> Vec<Option<f64>> {
        let n = values.len();
        let mut out = vec![None; dots];
        if n == 0 || dots == 0 {
            return out;
        }
        if n <= dots {
            // fewer points than columns: each lands on its column and neighbours are joined by
            // a straight line, so a short series reads as a curve, not scattered dots
            let x_of = |i: usize| if n == 1 { 0 } else { i * (dots - 1) / (n - 1) };
            for (i, pair) in values.windows(2).enumerate() {
                let (a, b) = (pair[0], pair[1]);
                if !(a.is_finite() && b.is_finite()) {
                    continue;
                }
                let (x0, x1) = (x_of(i), x_of(i + 1));
                for (x, slot) in out.iter_mut().enumerate().take(x1 + 1).skip(x0) {
                    let t = if x1 == x0 {
                        0.0
                    } else {
                        (x - x0) as f64 / (x1 - x0) as f64
                    };
                    *slot = Some(a + (b - a) * t);
                }
            }
            for (i, v) in values.iter().enumerate() {
                if v.is_finite() {
                    out[x_of(i)] = Some(*v);
                }
            }
            return out;
        }
        for (x, slot) in out.iter_mut().enumerate() {
            let start = x * n / dots;
            let end = ((x + 1) * n / dots).max(start + 1);
            let m = mean(&values[start..end]);
            *slot = m.is_finite().then_some(m);
        }
        out
    }
}

impl Component for Chart {
    fn kind(&self) -> &'static str {
        "chart"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        upd_str(p, "label", &mut self.label);
        upd_str(p, "unit", &mut self.unit);
        upd_usize(p, "height", &mut self.height, 8);
        upd_usize(p, "digits", &mut self.digits, 4);
        upd_usize(p, "max_points", &mut self.max_points, 20_000);
        upd_opt_num(p, "y_min", &mut self.y_min);
        upd_opt_num(p, "y_max", &mut self.y_max);
        if let Some(v) = get(p, "mode") {
            self.mode = match v.as_str() {
                Some("scatter") => Mode::Scatter,
                Some("area") => Mode::Area,
                _ => Mode::Line,
            };
        }
        upd_strings(p, "labels", &mut self.labels);
        upd_bool(p, "end_labels", &mut self.end_labels, false);
        self.colors.update(p);
        if get(p, "clear").and_then(Value::as_bool) == Some(true) {
            self.series.clear();
        }
        Ok(())
    }

    fn append(&mut self, data: &Value) -> Result<(), WidgetError> {
        match data {
            Value::Map(entries) => {
                for (k, v) in entries {
                    self.push(&display(k), v)?;
                }
                Ok(())
            }
            other => {
                let name = if self.label.is_empty() {
                    "value".to_owned()
                } else {
                    self.label.clone()
                };
                self.push(&name, other)
            }
        }
    }

    fn lines(&self, width: u16, _ctx: &Ctx) -> Vec<Line<'static>> {
        let width = width as usize;
        let height = self.height.clamp(2, 60);
        let Some((lo, hi)) = self.y_range() else {
            let empty =
                Line::from(Span::styled(format!("  {}", word("no data yet")), theme::muted()));
            return vec![self.header(width, true), clip(empty, width)];
        };

        let labels = self.ticks(lo, hi);
        let axis_w = labels.iter().map(|l| display_width(l)).max().unwrap_or(1) + 1;
        let room = width.saturating_sub(axis_w + 1).max(4);
        let ends = self.ends(room, height, (lo, hi));
        let ends_w = ends.iter().map(|(_, _, t)| display_width(t) + 1).max();
        let plot_w = room - ends_w.unwrap_or(0);
        let mut plot = Plot { width: plot_w, height, cells: vec![vec![None; plot_w]; height] };
        let mut x_range = None;
        match self.mode {
            Mode::Scatter => x_range = Some(self.draw_points(&mut plot, (lo, hi))),
            Mode::Area => self.draw_areas(&mut plot, (lo, hi)),
            Mode::Line => self.draw_lines(&mut plot, (lo, hi)),
        }

        let mut out = vec![self.header(width, ends.is_empty())];
        for (row, cells) in plot.cells.iter().enumerate() {
            let label = match row {
                0 => labels[0].clone(),
                r if r == height - 1 => labels[2].clone(),
                r if r == height / 2 && height >= 5 => labels[1].clone(),
                _ => String::new(),
            };
            let pad = axis_w - 1 - display_width(&label);
            let tick = if label.is_empty() { "│" } else { "┤" };
            let axis = format!("{}{label} {tick}", " ".repeat(pad));
            let mut spans = vec![Span::styled(axis, theme::muted())];
            spans.extend(cells.iter().map(|cell| match cell {
                Some((glyph, series)) => {
                    Span::styled(glyph.to_string(), self.colors.style(*series))
                }
                None => Span::raw(" "),
            }));
            if let Some((_, series, text)) = ends.iter().find(|(at, _, _)| *at == row) {
                spans.push(source::blank(1));
                spans.push(Span::styled(text.clone(), self.colors.style(*series)));
            }
            out.push(Line::from(spans));
        }
        let axis = format!("{}└{}", " ".repeat(axis_w), self.x_axis(plot_w, x_range));
        out.push(Line::from(Span::styled(axis, theme::muted())));
        out.into_iter().map(|l| clip(l, width)).collect()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

//! `heatmap`: a grid of values, each cell shaded by where its value lies between the lowest and
//! the highest. The background carries the shade; a scheme of the terminal's own 16 colours has
//! no shades, so there a block glyph (░▒▓█) does.

use std::any::Any;

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::props::{upd_bool, upd_opt_num, upd_opt_str, upd_strings};
use super::text::truncate;
use super::{Component, Ctx, WidgetError};
use crate::proto::value::{get, num};
use crate::proto::Value;
use crate::text::words::word;
use crate::text::{clip, display_width, source, theme};

const SHADES: [&str; 5] = [" ", "░", "▒", "▓", "█"];
/// Columns of a cell drawn without its value.
const BARE: usize = 2;

#[derive(Debug, Default)]
pub struct Heatmap {
    columns: Vec<String>,
    rows: Vec<String>,
    values: Vec<Vec<f64>>,
    min: Option<f64>,
    max: Option<f64>,
    /// Decimals; unset: none when every value is whole, else two.
    digits: Option<usize>,
    /// Draw the cells without their values.
    bare: bool,
    tone: Option<String>,
}

impl Heatmap {
    fn finite(&self) -> impl Iterator<Item = f64> + '_ {
        self.values
            .iter()
            .flatten()
            .copied()
            .filter(|v| v.is_finite())
    }

    fn value(&self, row: usize, column: usize) -> Option<f64> {
        let v = *self.values.get(row)?.get(column)?;
        v.is_finite().then_some(v)
    }

    /// Where `v` lies in the range, 0 to 1; the middle when the range is a point.
    fn level(&self, v: f64) -> f64 {
        let lo = self
            .min
            .unwrap_or_else(|| self.finite().fold(f64::INFINITY, f64::min));
        let hi = self
            .max
            .unwrap_or_else(|| self.finite().fold(f64::NEG_INFINITY, f64::max));
        match hi > lo {
            true => ((v - lo) / (hi - lo)).clamp(0.0, 1.0),
            false => 0.5,
        }
    }

    fn cell(&self, text: &str, level: Option<f64>, width: usize) -> Span<'static> {
        let Some(level) = level else {
            return Span::raw(format!("{text:^width$}"));
        };
        let tone = self.tone.as_deref().unwrap_or("accent");
        match theme::shade(tone, level) {
            Some(style) => Span::styled(centred(text, width), style),
            None if text.is_empty() => {
                Span::styled(shade_glyph(level).repeat(width), source::decor(theme::tone(tone)))
            }
            None => Span::styled(
                centred(&format!("{}{text}", shade_glyph(level)), width),
                Style::default(),
            ),
        }
    }
}

fn shade_glyph(level: f64) -> &'static str {
    SHADES[(level * (SHADES.len() - 1) as f64).round() as usize]
}

fn centred(text: &str, width: usize) -> String {
    let room = width.saturating_sub(display_width(text));
    let left = room / 2;
    format!("{}{text}{}", " ".repeat(left), " ".repeat(room - left))
}

impl Component for Heatmap {
    fn kind(&self) -> &'static str {
        "heatmap"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        upd_strings(p, "columns", &mut self.columns);
        upd_strings(p, "rows", &mut self.rows);
        if let Some(v) = get(p, "values") {
            let numbers = |row: &Value| match row.as_array() {
                Some(row) => row.iter().map(|v| num(v).unwrap_or(f64::NAN)).collect(),
                None => Vec::new(),
            };
            self.values = v.as_array().into_iter().flatten().map(numbers).collect();
        }
        upd_opt_num(p, "min", &mut self.min);
        upd_opt_num(p, "max", &mut self.max);
        if let Some(v) = get(p, "digits") {
            self.digits = num(v).filter(|d| *d >= 0.0).map(|d| (d as usize).min(10));
        }
        let mut shown = !self.bare;
        upd_bool(p, "show_values", &mut shown, true);
        self.bare = !shown;
        upd_opt_str(p, "tone", &mut self.tone);
        Ok(())
    }

    fn lines(&self, width: u16, _ctx: &Ctx) -> Vec<Line<'static>> {
        let width = width as usize;
        let n = self
            .values
            .iter()
            .map(Vec::len)
            .chain([self.columns.len()])
            .max()
            .unwrap_or(0);
        let rows = self.values.len().max(self.rows.len());
        if n == 0 || rows == 0 {
            return vec![clip(
                Line::from(Span::styled(word("no data"), theme::muted())),
                width,
            )];
        }
        let whole = self.finite().all(|v| v.fract() == 0.0);
        let digits = self.digits.unwrap_or(if whole { 0 } else { 2 });
        let text = |r, c| self.value(r, c).map(|v| format!("{v:.digits$}"));

        let label_w = self.rows.iter().map(|l| display_width(l)).max();
        let label_w = label_w.unwrap_or(0).min(width / 3);
        let gap = usize::from(label_w > 0);
        let room = width.saturating_sub(label_w + gap);

        // cells as wide as the longest value (and, where there is room, column name); without
        // room for the values the cells are drawn bare
        let longest = (0..rows)
            .flat_map(|r| (0..n).filter_map(move |c| text(r, c)))
            .map(|t| display_width(&t))
            .max()
            .unwrap_or(0);
        let names = self
            .columns
            .iter()
            .map(|c| display_width(c))
            .max()
            .unwrap_or(0);
        let with_values = longest + 3;
        let values = !self.bare && with_values * n <= room;
        let least = if values { with_values } else { BARE };
        let cell_w = least.max((names + 2).min(room / n));
        let shown = (room / cell_w).clamp(1, n);

        let mut out = Vec::new();
        if !self.columns.is_empty() {
            let mut head = vec![source::blank(label_w + gap)];
            for name in (0..shown).map(|c| self.columns.get(c).map_or("", String::as_str)) {
                let name = truncate(name, cell_w.saturating_sub(1).max(1));
                head.push(Span::styled(centred(&name, cell_w), theme::muted()));
            }
            if shown < n {
                head.push(Span::styled("…", source::decor(theme::faint())));
            }
            out.push(Line::from(head));
        }
        for r in 0..rows {
            let label = truncate(self.rows.get(r).map_or("", String::as_str), label_w);
            let pad = label_w + gap - display_width(&label).min(label_w);
            let mut spans = vec![Span::styled(label, theme::muted()), source::blank(pad)];
            for c in 0..shown {
                let level = self.value(r, c).map(|v| self.level(v));
                let text = text(r, c).filter(|_| values).unwrap_or_default();
                spans.push(self.cell(&text, level, cell_w));
            }
            out.push(Line::from(spans));
        }
        out.into_iter().map(|line| clip(line, width)).collect()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

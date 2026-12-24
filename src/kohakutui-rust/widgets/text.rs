//! Plain-text components: `text`, `code` and `log`.

use std::any::Any;

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::props::{upd_bool, upd_opt_str, upd_str, upd_usize};
use super::{Component, Ctx, WidgetError};
use crate::proto::value::{display, get, str_of};
use crate::proto::Value;
use crate::text::words::fill;
use crate::text::{
    display_width, highlight, link, source, theme, wrap_code, wrap_spans, wrap_text,
};

fn text_data(kind: &'static str, data: &Value) -> Result<String, WidgetError> {
    match data {
        Value::String(_) => Ok(display(data)),
        _ => Err(WidgetError::BadProp {
            prop: "data",
            reason: format!("{kind} append takes a string"),
        }),
    }
}

/// Wrapped text in one style; with `link`, the whole text is a link to that URL. `spans` are
/// runs with a style each, drawn instead of `value`; `hang` indents the rows after the first.
/// `code` wraps every line as one of code or of a diff: its later rows keep its indentation.
#[derive(Debug, Default)]
pub struct Text {
    value: String,
    spans: Vec<(Text, Option<String>)>,
    hang: usize,
    code: bool,
    tone: String,
    bold: bool,
    dim: bool,
    italic: bool,
    link: Option<String>,
}

impl Text {
    fn style(&self) -> Style {
        let mut s = theme::tone(&self.tone);
        if self.bold {
            s = s.add_modifier(Modifier::BOLD);
        }
        if self.dim {
            s = s.add_modifier(Modifier::DIM);
        }
        if self.italic {
            s = s.add_modifier(Modifier::ITALIC);
        }
        match &self.link {
            // a tone keeps its colour; otherwise links take the theme's link colour
            Some(url) if self.tone.is_empty() => s.patch(link::style(url)),
            Some(url) => s.add_modifier(Modifier::UNDERLINED).patch(link::mark(url)),
            None => s,
        }
    }

    /// The text as shown: with links written as text, the URL follows (unless it is the text).
    fn shown(&self) -> String {
        match &self.link {
            Some(url) if !link::osc8() && !url.is_empty() && *url != self.value => {
                format!("{} ({url})", self.value)
            }
            _ => self.value.clone(),
        }
    }

    /// Every run on its background, if it has one.
    fn runs(&self) -> Vec<Span<'static>> {
        if self.spans.is_empty() {
            return vec![Span::styled(self.shown(), self.style())];
        }
        let base = self.style();
        self.spans
            .iter()
            .map(|(run, background)| {
                let under = background.as_deref().map(theme::layer).unwrap_or_default();
                let style = base.patch(theme::inked(under)).patch(run.style());
                Span::styled(run.shown(), style)
            })
            .collect()
    }
}

/// `spans` cut at their line ends.
fn split_lines(spans: Vec<Span<'static>>) -> Vec<Vec<Span<'static>>> {
    let mut lines = vec![Vec::new()];
    for span in spans {
        for (i, part) in span.content.split('\n').enumerate() {
            if i > 0 {
                lines.push(Vec::new());
            }
            let line = lines.last_mut().expect("a line");
            line.push(Span::styled(part.to_owned(), span.style));
        }
    }
    lines
}

/// The first `columns` of `spans`, and the rest.
fn split_at(spans: Vec<Span<'static>>, columns: usize) -> [Vec<Span<'static>>; 2] {
    let (mut head, mut rest, mut used) = (Vec::new(), Vec::new(), 0);
    for span in spans {
        let mut cut = 0;
        for (at, c) in span.content.char_indices() {
            if used >= columns {
                break;
            }
            cut = at + c.len_utf8();
            used += display_width(&span.content[at..cut]);
        }
        let (a, b) = span.content.split_at(cut);
        for (part, text) in [(&mut head, a), (&mut rest, b)] {
            if !text.is_empty() {
                part.push(Span::styled(text.to_owned(), span.style));
            }
        }
    }
    [head, rest]
}

impl Component for Text {
    fn kind(&self) -> &'static str {
        "text"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        upd_str(p, "value", &mut self.value);
        upd_str(p, "tone", &mut self.tone);
        upd_bool(p, "bold", &mut self.bold, false);
        upd_bool(p, "dim", &mut self.dim, false);
        upd_bool(p, "italic", &mut self.italic, false);
        upd_opt_str(p, "link", &mut self.link);
        upd_usize(p, "hang", &mut self.hang, 0);
        upd_bool(p, "code", &mut self.code, false);
        if let Some(v) = get(p, "spans") {
            self.spans.clear();
            for run in v.as_array().into_iter().flatten() {
                let mut text = Text::default();
                match run {
                    Value::Map(_) => {
                        text.update(run)?;
                        text.value = get(run, "text").map(display).unwrap_or_default();
                    }
                    plain => text.value = display(plain),
                }
                let background = str_of(run, "background").map(str::to_owned);
                self.spans.push((text, background));
            }
        }
        Ok(())
    }

    fn append(&mut self, data: &Value) -> Result<(), WidgetError> {
        self.value.push_str(&text_data("text", data)?);
        Ok(())
    }

    fn lines(&self, width: u16, _ctx: &Ctx) -> Vec<Line<'static>> {
        let width = width as usize;
        if self.code {
            let lines = split_lines(self.runs());
            return lines.iter().flat_map(|l| wrap_code(l, width)).collect();
        }
        if self.spans.is_empty() && self.hang == 0 {
            return wrap_text(&self.shown(), self.style(), width);
        }
        let hang = if self.hang * 2 > width { 0 } else { self.hang };
        let mut out = Vec::new();
        for line in split_lines(self.runs()) {
            let [head, rest] = split_at(line, hang);
            let mut rows = wrap_spans(&rest, width.saturating_sub(hang));
            for (i, row) in rows.iter_mut().enumerate().filter(|_| hang > 0) {
                let lead = match i {
                    0 => head.clone(),
                    _ => vec![source::blank(hang)],
                };
                row.spans.splice(0..0, lead);
            }
            out.extend(rows);
        }
        out
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Monospace text behind a gutter, keywords and comments of `lang` set apart; `max_lines` keeps
/// the tail.
#[derive(Debug, Default)]
pub struct Code {
    value: String,
    lang: Option<String>,
    max_lines: usize,
}

impl Component for Code {
    fn kind(&self) -> &'static str {
        "code"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        upd_str(p, "value", &mut self.value);
        upd_opt_str(p, "lang", &mut self.lang);
        upd_usize(p, "max_lines", &mut self.max_lines, 0);
        Ok(())
    }

    fn append(&mut self, data: &Value) -> Result<(), WidgetError> {
        self.value.push_str(&text_data("code", data)?);
        Ok(())
    }

    fn lines(&self, width: u16, _ctx: &Ctx) -> Vec<Line<'static>> {
        let avail = (width as usize).saturating_sub(2).max(1);
        let src: Vec<&str> = self.value.trim_end_matches('\n').split('\n').collect();
        let skip = match self.max_lines {
            0 => 0,
            n => src.len().saturating_sub(n),
        };
        let mut out = Vec::new();
        if skip > 0 {
            let style = source::rule(theme::muted());
            out.push(Line::from(Span::styled(
                format!("│ {}", fill("… {n} more lines", &[("n", &skip)])),
                style,
            )));
        }
        for line in &src[skip..] {
            for wrapped in wrap_code(&highlight::code(line, self.lang.as_deref()), avail) {
                let mut spans = vec![Span::styled("│ ", source::decor(theme::muted()))];
                spans.extend(wrapped.spans);
                out.push(Line::from(spans));
            }
        }
        out
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A scrolling line log: `\n` ends a line, `\r` rewrites the current one (progress bars).
#[derive(Debug)]
pub struct Log {
    title: Option<String>,
    max_lines: usize,
    height: usize,
    lines: Vec<String>,
    current: String,
}

impl Default for Log {
    fn default() -> Self {
        Log {
            title: None,
            max_lines: 1000,
            height: 10,
            lines: Vec::new(),
            current: String::new(),
        }
    }
}

impl Log {
    fn push_text(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '\n' => self.lines.push(std::mem::take(&mut self.current)),
                '\r' => self.current.clear(),
                c => self.current.push(c),
            }
        }
        let excess = self.lines.len().saturating_sub(self.max_lines);
        self.lines.drain(..excess);
    }
}

impl Component for Log {
    fn kind(&self) -> &'static str {
        "log"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        upd_opt_str(p, "title", &mut self.title);
        upd_usize(p, "max_lines", &mut self.max_lines, 1000);
        upd_usize(p, "height", &mut self.height, 10);
        Ok(())
    }

    fn append(&mut self, data: &Value) -> Result<(), WidgetError> {
        let text = text_data("log", data)?;
        self.push_text(&text);
        Ok(())
    }

    fn lines(&self, width: u16, _ctx: &Ctx) -> Vec<Line<'static>> {
        let width = width as usize;
        let mut all: Vec<&str> = self.lines.iter().map(String::as_str).collect();
        if !self.current.is_empty() {
            all.push(&self.current);
        }
        let shown = &all[all.len().saturating_sub(self.height.max(1))..];
        let mut out = Vec::new();
        if let Some(t) = &self.title {
            out.push(Line::from(Span::styled(
                format!("{t} ({})", all.len()),
                theme::muted().add_modifier(Modifier::BOLD),
            )));
        }
        for l in shown {
            out.push(Line::from(Span::raw(truncate(l, width))));
        }
        out
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// `s` cut to `width` columns with an ellipsis when it is longer.
pub(crate) fn truncate(s: &str, width: usize) -> String {
    if display_width(s) <= width {
        return s.to_owned();
    }
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = display_width(c.encode_utf8(&mut [0; 4]));
        if w + cw + 1 > width {
            break;
        }
        out.push(c);
        w += cw;
    }
    out.push('…');
    out
}

//! Layout components: `stack` (and the five regions), `frame`, `columns`, `tabs` and `divider`.

use std::any::Any;

use crossterm::event::KeyCode;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::props::{upd_bool, upd_opt_str, upd_strings, upd_usize};
use super::text::truncate;
use super::{Component, Ctx, Emit, Input, Mouse, MouseAct, WidgetError};
use crate::proto::value::get;
use crate::proto::Value;
use crate::text::{clip, display_width, source, theme, wrap_text};

/// Vertical container; children are laid out by the view with `gap` blank lines between them.
#[derive(Debug, Default)]
pub struct Stack {
    pub title: Option<String>,
    pub gap: usize,
    /// tab enters the last child first, then the ones before it.
    pub tab_newest: bool,
    align_labels: bool,
}

impl Component for Stack {
    fn kind(&self) -> &'static str {
        "stack"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        upd_opt_str(p, "title", &mut self.title);
        upd_usize(p, "gap", &mut self.gap, 0);
        if let Some(v) = get(p, "tab_order") {
            self.tab_newest = v.as_str() == Some("newest");
        }
        upd_bool(p, "align_labels", &mut self.align_labels, false);
        Ok(())
    }

    fn lines(&self, _width: u16, _ctx: &Ctx) -> Vec<Line<'static>> {
        match &self.title {
            Some(t) => vec![Line::from(Span::styled(t.clone(), theme::bold()))],
            None => Vec::new(),
        }
    }

    fn container(&self) -> bool {
        true
    }

    fn aligns_labels(&self) -> bool {
        self.align_labels
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Children behind a left edge, under a rule with `title` and, at its right end, `note`; the
/// right side stays open. `tone` colours the edge, `note_tone` the note.
#[derive(Debug, Default)]
pub struct Frame {
    title: Option<String>,
    note: Option<String>,
    tone: Option<String>,
    note_tone: Option<String>,
    align_labels: bool,
    bar: bool,
}

impl Frame {
    /// Columns the edge and the air after it take.
    const EDGE: u16 = 3;
    /// The same with only a bar at the left.
    const BAR: u16 = 2;

    fn edge(&self) -> Style {
        source::decor(self.tone.as_deref().map_or_else(theme::border, theme::tone))
    }
}

impl Component for Frame {
    fn kind(&self) -> &'static str {
        "frame"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        upd_opt_str(p, "title", &mut self.title);
        upd_opt_str(p, "note", &mut self.note);
        upd_opt_str(p, "tone", &mut self.tone);
        upd_opt_str(p, "note_tone", &mut self.note_tone);
        upd_bool(p, "align_labels", &mut self.align_labels, false);
        upd_bool(p, "bar", &mut self.bar, false);
        Ok(())
    }

    fn lines(&self, width: u16, _ctx: &Ctx) -> Vec<Line<'static>> {
        if self.bar {
            let tone = self.tone.as_deref().map(theme::tone).unwrap_or_default();
            let style = tone.add_modifier(Modifier::BOLD);
            let title = self.title.as_deref().filter(|t| !t.is_empty());
            let room = (width as usize).saturating_sub(Self::BAR as usize);
            let wrapped = title.map(|t| wrap_text(t, style, room)).unwrap_or_default();
            return self.frame_children(wrapped, width);
        }
        // the corner and its dash, and at least one dash after the title
        let room = (width as usize).saturating_sub(3);
        let padded = |text: &Option<String>, room: usize| match text.as_deref() {
            Some(t) if !t.is_empty() && room > 3 => format!(" {} ", truncate(t, room - 2)),
            _ => String::new(),
        };
        let title = padded(&self.title, room);
        let left = room.saturating_sub(display_width(&title));
        // the title keeps its place: a note that does not fit whole beside it is left out
        let note = match self.note.as_deref() {
            Some(n) if !n.is_empty() && display_width(n) < left => format!(" {n}"),
            _ => String::new(),
        };
        let dashes = 1 + left.saturating_sub(display_width(&note));
        let note_style = self
            .note_tone
            .as_deref()
            .map_or_else(theme::muted, theme::tone);
        vec![clip(
            Line::from(vec![
                Span::styled("╭─", self.edge()),
                Span::styled(title, theme::bold()),
                Span::styled("─".repeat(dashes), self.edge()),
                Span::styled(note, source::decor(note_style)),
            ]),
            width as usize,
        )]
    }

    fn container(&self) -> bool {
        true
    }

    fn inset(&self) -> u16 {
        match self.bar {
            true => Self::BAR,
            false => Self::EDGE,
        }
    }

    fn frame_children(&self, children: Vec<Line<'static>>, width: u16) -> Vec<Line<'static>> {
        if self.bar {
            return children
                .into_iter()
                .map(|mut line| {
                    line.spans.insert(0, Span::styled("▌ ", self.edge()));
                    clip(line, width as usize)
                })
                .collect();
        }
        let foot = Line::from(Span::styled("╰─", source::rule(self.edge())));
        children
            .into_iter()
            .map(|mut line| {
                line.spans.insert(0, Span::styled("│  ", self.edge()));
                line
            })
            .chain([foot])
            .map(|line| clip(line, width as usize))
            .collect()
    }

    fn aligns_labels(&self) -> bool {
        self.align_labels
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A horizontal rule with an optional label: written into it, or (`heading`) before it.
#[derive(Debug, Default)]
pub struct Divider {
    label: Option<String>,
    heading: bool,
}

impl Component for Divider {
    fn kind(&self) -> &'static str {
        "divider"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        upd_opt_str(p, "label", &mut self.label);
        upd_bool(p, "heading", &mut self.heading, false);
        Ok(())
    }

    fn lines(&self, width: u16, _ctx: &Ctx) -> Vec<Line<'static>> {
        let width = width as usize;
        if let (true, Some(label)) = (self.heading, &self.label) {
            let label = truncate(label, width);
            let rest = width.saturating_sub(display_width(&label) + 1);
            return vec![Line::from(vec![
                Span::styled(label, theme::bold()),
                source::blank(usize::from(rest > 0)),
                Span::styled("─".repeat(rest), source::decor(theme::border())),
            ])];
        }
        let text = match &self.label {
            Some(l) if display_width(l) + 6 <= width => {
                let rest = width - display_width(l) - 4;
                format!("── {l} {}", "─".repeat(rest))
            }
            _ => "─".repeat(width),
        };
        vec![Line::from(Span::styled(text, theme::muted()))]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Children side by side, `count` per row (0: all in one row), `gap` columns apart. Too narrow
/// for that (a column under `min_width`), the children stack instead. With `pack` each child
/// keeps its own width (a row of badges or buttons) and the row wraps when it is full.
#[derive(Debug)]
pub struct Columns {
    pub count: usize,
    pub gap: usize,
    pub min_width: usize,
    pub pack: bool,
    /// A thin line between the columns.
    pub rule: bool,
}

impl Default for Columns {
    fn default() -> Self {
        Columns { count: 0, gap: 3, min_width: 16, pack: false, rule: false }
    }
}

impl Component for Columns {
    fn kind(&self) -> &'static str {
        "columns"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        upd_usize(p, "count", &mut self.count, 0);
        upd_usize(p, "gap", &mut self.gap, 3);
        upd_usize(p, "min_width", &mut self.min_width, 16);
        if let Some(v) = get(p, "pack") {
            self.pack = v.as_bool().unwrap_or(false);
        }
        upd_bool(p, "rule", &mut self.rule, false);
        Ok(())
    }

    fn lines(&self, _width: u16, _ctx: &Ctx) -> Vec<Line<'static>> {
        Vec::new()
    }

    fn container(&self) -> bool {
        true
    }

    fn side_by_side(&self) -> Option<(usize, usize)> {
        Some((self.count, self.gap))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A row of tab labels over its children, one pane per child; only the `active` one is drawn.
/// While focused ←/→ (or a click on a label) switch, emitting `change` with the new index.
#[derive(Debug, Default)]
pub struct Tabs {
    labels: Vec<String>,
    pub active: usize,
}

impl Tabs {
    fn spans(&self, focused: bool) -> Vec<(usize, Span<'static>)> {
        let mut out = Vec::new();
        for (i, label) in self.labels.iter().enumerate() {
            let style = match (i == self.active, focused) {
                (true, true) => theme::selection().add_modifier(Modifier::BOLD),
                (true, false) => match theme::layer("raised") {
                    // a scheme without layers underlines it
                    flat if flat.bg.is_none() => {
                        theme::accent().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                    }
                    raised => theme::inked(raised).add_modifier(Modifier::BOLD),
                },
                _ => theme::muted(),
            };
            out.push((i, Span::styled(format!(" {label} "), style)));
        }
        out
    }

    fn choose(&mut self, at: usize, out: &mut Vec<Emit>) {
        if at < self.labels.len() && at != self.active {
            self.active = at;
            out.push(Emit::Change(Value::from(at as u64)));
        }
    }
}

impl Component for Tabs {
    fn kind(&self) -> &'static str {
        "tabs"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        upd_strings(p, "labels", &mut self.labels);
        upd_usize(p, "active", &mut self.active, 0);
        Ok(())
    }

    fn lines(&self, width: u16, ctx: &Ctx) -> Vec<Line<'static>> {
        let mut spans: Vec<Span<'static>> = Vec::new();
        for (i, span) in self.spans(ctx.focused) {
            if i > 0 {
                spans.push(Span::styled("│", theme::faint()));
            }
            spans.push(span);
        }
        if ctx.focused {
            spans.push(Span::styled("  ←/→", theme::faint()));
        }
        vec![clip(Line::from(spans), width as usize)]
    }

    fn container(&self) -> bool {
        true
    }

    fn shows_child(&self, index: usize) -> bool {
        index == self.active.min(self.labels.len().saturating_sub(1))
    }

    fn focusable(&self) -> bool {
        self.labels.len() > 1
    }

    fn on_input(&mut self, input: &Input, out: &mut Vec<Emit>) -> bool {
        match input {
            Input::Key { code: KeyCode::Left, .. } => {
                self.choose(self.active.saturating_sub(1), out);
                true
            }
            Input::Key { code: KeyCode::Right, .. } => {
                self.choose(self.active + 1, out);
                true
            }
            _ => false,
        }
    }

    fn on_mouse(&mut self, m: &Mouse, out: &mut Vec<Emit>) -> bool {
        if m.act != MouseAct::Click || m.row != 0 {
            return false;
        }
        let mut col = 0;
        for (i, span) in self.spans(false) {
            let w = display_width(&span.content) + usize::from(i > 0);
            if (m.col as usize) < col + w {
                self.choose(i, out);
                return true;
            }
            col += w;
        }
        false
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

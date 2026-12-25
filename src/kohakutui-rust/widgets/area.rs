//! What belongs to the frame and not to a conversation: `area` (a named part of the screen,
//! which scrolls by itself) and `hints` (the keys that work now).

use std::any::Any;

use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use super::{Component, Ctx, WidgetError};
use crate::proto::value::get;
use crate::proto::Value;
use crate::text::{display_width, theme};

/// A named part of the screen; the layout says where it is and what it looks like.
#[derive(Debug, Default)]
pub struct Area;

impl Component for Area {
    fn kind(&self) -> &'static str {
        "area"
    }

    fn update(&mut self, _p: &Value) -> Result<(), WidgetError> {
        Ok(())
    }

    fn lines(&self, _width: u16, _ctx: &Ctx) -> Vec<Line<'static>> {
        Vec::new()
    }

    fn container(&self) -> bool {
        true
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A key that does something now, and the word for that.
#[derive(Debug, Clone, PartialEq)]
pub struct Hint {
    /// The command it is of.
    pub name: String,
    pub key: String,
    pub word: String,
}

impl Hint {
    fn width(&self) -> usize {
        display_width(&self.key) + 1 + display_width(&self.word)
    }
}

/// Commands by name, or all of them.
#[derive(Debug, Default)]
enum Which {
    #[default]
    None,
    All,
    These(Vec<String>),
}

impl Which {
    fn update(&mut self, p: &Value, key: &str) {
        let Some(v) = get(p, key) else { return };
        let names = v.as_array().map(|list| {
            let names = list.iter().filter_map(Value::as_str);
            Which::These(names.map(str::to_owned).collect())
        });
        *self = match v.as_bool() {
            Some(true) => Which::All,
            _ => names.unwrap_or_default(),
        };
    }

    fn has(&self, name: &str) -> bool {
        match self {
            Which::None => false,
            Which::All => true,
            Which::These(names) => names.iter().any(|n| n == name),
        }
    }
}

/// One line of the keys that do something now, each with a word for it: as many as fit, whole.
/// The engine fills it from the table of commands. `right` names those at the right end (`true`:
/// all), `keep` those that go last when there is too little room; `look: "plain"` writes the
/// keys as their words.
#[derive(Debug, Default)]
pub struct Hints {
    entries: Vec<Hint>,
    right: Which,
    keep: Which,
    plain: bool,
}

/// Columns between two entries.
const BETWEEN: usize = 3;

fn width_of(list: &[&Hint]) -> usize {
    let own: usize = list.iter().map(|h| h.width()).sum();
    own + BETWEEN * list.len().saturating_sub(1)
}

impl Hints {
    /// Shows these; false when it does already.
    pub fn show(&mut self, entries: Vec<Hint>) -> bool {
        let new = self.entries != entries;
        self.entries = entries;
        new
    }

    /// As many of `list` as `room` has place for.
    fn fit<'a>(&self, list: &[&'a Hint], room: usize) -> Vec<&'a Hint> {
        let mut kept = list.to_vec();
        while width_of(&kept) > room {
            let last = kept.iter().rposition(|h| !self.keep.has(&h.name));
            kept.remove(last.unwrap_or(kept.len() - 1));
        }
        kept
    }

    /// What stands at the left end and at the right one, which gets a third of the line, and up
    /// to half of it where the left end leaves room or for what has to stay.
    fn ends(&self, width: usize) -> (Vec<&Hint>, Vec<&Hint>) {
        let all = self.entries.iter();
        let (right, left): (Vec<&Hint>, Vec<&Hint>) = all.partition(|h| self.right.has(&h.name));
        if left.is_empty() {
            return (left, self.fit(&right, width));
        }
        let beside = |list: &[&Hint]| match list.is_empty() {
            true => 0,
            false => width_of(list) + BETWEEN,
        };
        let mut end = self.fit(&right, width / 3);
        if end.is_empty() {
            let stay = right.iter().filter(|h| self.keep.has(&h.name));
            end = self.fit(&stay.copied().collect::<Vec<_>>(), width / 2);
        }
        let start = self.fit(&left, width.saturating_sub(beside(&end)));
        let rest = width.saturating_sub(beside(&start));
        let end = self.fit(&right, rest.min(width / 2));
        (start, end)
    }

    fn spans(&self, list: &[&Hint]) -> Vec<Span<'static>> {
        let key = match self.plain {
            true => theme::muted(),
            false => theme::muted().add_modifier(Modifier::BOLD),
        };
        let mut spans = Vec::new();
        for (i, h) in list.iter().enumerate() {
            let gap = if i > 0 { BETWEEN } else { 0 };
            spans.push(Span::raw(" ".repeat(gap)));
            spans.push(Span::styled(h.key.clone(), key));
            spans.push(Span::styled(format!(" {}", h.word), theme::muted()));
        }
        spans
    }
}

impl Component for Hints {
    fn kind(&self) -> &'static str {
        "hints"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        self.right.update(p, "right");
        self.keep.update(p, "keep");
        if let Some(look) = get(p, "look") {
            self.plain = look.as_str() == Some("plain");
        }
        Ok(())
    }

    fn lines(&self, width: u16, _ctx: &Ctx) -> Vec<Line<'static>> {
        let width = usize::from(width);
        let (left, right) = self.ends(width);
        let gap = width - width_of(&left) - width_of(&right);
        let mut spans = self.spans(&left);
        if !right.is_empty() {
            spans.push(Span::raw(" ".repeat(gap)));
            spans.extend(self.spans(&right));
        }
        vec![Line::from(spans)]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

//! What belongs to the frame and not to a conversation: `area` (a named part of the screen,
//! which scrolls by itself) and `hints` (the keys that work now).

use std::any::Any;

use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use super::props::upd_bool;
use super::{Component, Ctx, WidgetError};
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

/// One line of the keys that do something now, each with a word for it: as many as fit, whole.
/// The engine fills it from the table of commands. `right` puts the line at the right end.
#[derive(Debug, Default)]
pub struct Hints {
    entries: Vec<(String, String)>,
    right: bool,
}

impl Hints {
    /// Shows these (key, word) pairs; false when it does already.
    pub fn show(&mut self, entries: Vec<(String, String)>) -> bool {
        let new = self.entries != entries;
        self.entries = entries;
        new
    }
}

impl Component for Hints {
    fn kind(&self) -> &'static str {
        "hints"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        upd_bool(p, "right", &mut self.right, false);
        Ok(())
    }

    fn lines(&self, width: u16, _ctx: &Ctx) -> Vec<Line<'static>> {
        const BETWEEN: usize = 3;
        let width = usize::from(width);
        let mut spans = Vec::new();
        let mut used = 0;
        for (key, word) in &self.entries {
            let own = display_width(key) + 1 + display_width(word);
            let gap = if used > 0 { BETWEEN } else { 0 };
            if used + gap + own > width {
                break;
            }
            spans.push(Span::raw(" ".repeat(gap)));
            spans.push(Span::styled(key.clone(), theme::muted().add_modifier(Modifier::BOLD)));
            spans.push(Span::styled(format!(" {word}"), theme::muted()));
            used += gap + own;
        }
        if self.right {
            spans.insert(0, Span::raw(" ".repeat(width - used)));
        }
        vec![Line::from(spans)]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

//! What is told between the conversation and the input: held dialogs and toasts.

use ratatui::text::{Line, Span};

use super::render::node_lines;
use super::Toast;
use crate::model::Model;
use crate::proto::Level;
use crate::text::words::fill;
use crate::text::{clip, theme};
use crate::widgets::Ctx;

/// Everything there is to tell, and the name of the key that answers a held dialog.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Notices<'a> {
    pub toasts: &'a [Toast],
    pub key: &'a str,
}

impl Notices<'_> {
    /// Its lines, a held dialog in at most `cap` of them.
    pub fn lines(&self, m: &Model, width: u16, ctx: &Ctx, cap: usize) -> Vec<Line<'static>> {
        let mut out = held_lines(m, self.key, width, ctx, cap);
        out.extend(toast_lines(self.toasts, width));
        out
    }
}

/// The toasts, one line each.
fn toast_lines(toasts: &[Toast], width: u16) -> Vec<Line<'static>> {
    toasts
        .iter()
        .map(|t| {
            let (icon, style) = match t.level {
                Level::Info => ("ℹ", theme::accent()),
                Level::Success => ("✓", theme::ok()),
                Level::Warn => ("!", theme::warn()),
                Level::Error => ("✗", theme::danger()),
            };
            let line = Line::from(vec![
                Span::styled(format!("{icon} "), style),
                Span::styled(t.text.clone(), style),
            ]);
            clip(line, width as usize)
        })
        .collect()
}

/// The announcement of held dialogs: how many wait and the key that answers, over the oldest
/// one as it will open (muted, at most `cap` rows) unless a dialog is open already.
fn held_lines(m: &Model, key: &str, width: u16, ctx: &Ctx, cap: usize) -> Vec<Line<'static>> {
    let Some(first) = m.held().next() else {
        return Vec::new();
    };
    let when = if m.top_overlay().is_some() {
        "{n} waiting · {key} to answer after this dialog"
    } else {
        "{n} waiting · {key} to answer"
    };
    let count = m.held().count();
    let head = format!("! {}", fill(when, &[("n", &count), ("key", &key)]));
    let mut out = vec![clip(
        Line::from(Span::styled(head, theme::warn())),
        width as usize,
    )];
    if m.top_overlay().is_some() {
        return out;
    }
    let mut sink = None;
    let width_in = width.saturating_sub(2).max(1);
    let body = node_lines(m, first, width_in, ctx, None, &mut sink);
    let more = body.len() > cap;
    let shown = if more { cap.saturating_sub(1) } else { cap };
    for line in body.into_iter().take(shown) {
        let text = crate::text::plain(&line);
        out.push(clip(
            Line::from(Span::styled(format!("  {}", text.trim_end()), theme::muted())),
            width as usize,
        ));
    }
    if more {
        out.push(Line::from(Span::styled("  …", theme::muted())));
    }
    out
}

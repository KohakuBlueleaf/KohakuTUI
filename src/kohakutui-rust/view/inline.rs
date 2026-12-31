//! The inline viewport: the unflushed transcript tail, live region, toasts, the top overlay and
//! the bottom region, capped below the screen height so history insertion keeps a scroll region.

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::about;
use super::keys::input_target;
use super::notices::Notices;
use super::render::{cell_parts, node_lines, separator, FirstFold};
use super::ViewState;
use crate::model::{FlushState, Model, BOTTOM};
use crate::proto::NodeId;
use crate::text::words::fill;
use crate::text::{clip, display_width, source, theme};
use crate::widgets::Ctx;

/// The inline viewport: its lines, the caret within them, and where the top overlay's content
/// is: (overlay, row, col, width, height), the row possibly above the viewport when cut.
#[derive(Debug, Default)]
pub struct Screen {
    pub lines: Vec<Line<'static>>,
    pub cursor: Option<(u16, u16)>,
    pub overlay: Option<(NodeId, i32, u16, u16, u16)>,
}

/// A node's lines at `width`, and the caret in them.
pub(crate) fn region(
    m: &Model,
    id: NodeId,
    width: u16,
    ctx: &Ctx,
    target: Option<NodeId>,
) -> (Vec<Line<'static>>, Option<(u16, u16)>) {
    let mut cursor = None;
    let lines = node_lines(m, id, width, ctx, target, &mut cursor);
    (lines, cursor)
}

/// Shown in a dialog the user typed away from.
pub(crate) const BLURRED_HINT: &str = "tab returns to this dialog";

/// The colour of a dialog's box.
pub(crate) fn edge_of(focused: bool) -> Style {
    if focused {
        theme::accent()
    } else {
        theme::muted()
    }
}

/// The overlay in a rounded box like the boxed input: ╭─╮ │ … │ ╰─╯, content padded to the
/// inner width. Without the keys it is drawn muted, with a hint, and has no caret.
pub(crate) fn framed(
    m: &Model,
    id: NodeId,
    width: u16,
    ctx: &Ctx,
    focused: bool,
) -> (Vec<Line<'static>>, Option<(u16, u16)>) {
    let w = width.max(5) as usize;
    let inner = w - 4;
    let (mut lines, cursor) = region(m, id, inner as u16, ctx, focused.then_some(id));
    if !focused {
        lines.push(Line::from(Span::styled(BLURRED_HINT, source::rule(theme::muted()))));
    }
    let edge = edge_of(focused);
    let rule = |l: &str, r: &str| {
        let text = format!("{l}{}{r}", "─".repeat(w - 2));
        Line::from(Span::styled(text, source::rule(edge)))
    };
    let mut out = vec![rule("╭", "╮")];
    for l in lines {
        let body = clip(l, inner);
        let used: usize = body.spans.iter().map(|s| display_width(&s.content)).sum();
        let mut spans = vec![Span::styled("│ ", source::decor(edge))];
        spans.extend(body.spans);
        spans.push(Span::raw(" ".repeat(inner.saturating_sub(used))));
        spans.push(Span::styled(" │", source::decor(edge)));
        out.push(Line::from(spans));
    }
    out.push(rule("╰", "╯"));
    (out, cursor.map(|(r, c)| (r + 1, c + 2)))
}

/// Unflushed transcript lines: whole cells, or the unflushed tail of the head cell.
fn transcript_tail(m: &Model, width: u16, ctx: &Ctx) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let mut folds = FirstFold::behind(m.written());
    for &id in m.unwritten() {
        let ctx = &folds.ctx(m, id, ctx);
        match m.flush_state(id) {
            Some(FlushState::Full) => {}
            Some(FlushState::Partial { src_off }) => {
                let parts = cell_parts(m, id, width, ctx);
                let (stable, pending, _) = parts.body.unwrap_or_default();
                out.extend(
                    stable
                        .into_iter()
                        .filter(|l| l.src >= src_off)
                        .map(|l| l.line),
                );
                out.extend(pending);
            }
            None => {
                out.extend(separator(m, id));
                let mut sink = None;
                out.extend(node_lines(m, id, width, ctx, None, &mut sink));
            }
        }
    }
    out
}

/// Composes the inline viewport, at most `rows - 2` lines.
pub fn inline(m: &Model, vs: &ViewState, width: u16, rows: u16, ctx: &Ctx) -> Screen {
    let max_h = rows.saturating_sub(2).max(1) as usize;
    let target = input_target(m, vs);

    // live content keeps one blank line from what is above it, scrollback included
    let mut upper = transcript_tail(m, width, ctx);
    let (live, told_at) = about::live(m, width, ctx);
    if !live.is_empty() {
        upper.push(Line::default());
    }
    let told_at = told_at.map(|row| upper.len() + row);
    upper.extend(live);
    let key = vs.answer_key.as_ref().map_or("", |(_, name)| name.as_str());
    let notices = Notices { toasts: &vs.toasts, key };
    let toasts = notices.lines(m, width, ctx, max_h / 3);
    let mut told = 0;
    if !toasts.is_empty() {
        upper.push(Line::default());
        told = (toasts.len() + 1).min(max_h / 3);
    }
    upper.extend(toasts);

    // the overlay sits between the transcript and the bottom region and outranks the transcript;
    // a docked one takes the bottom region's place instead
    let docked = docked_overlay(m);
    let (mut bottom, mut bottom_cursor) = match docked {
        // its frame and the gap above it take three rows, and what is told stays in sight
        Some(top) => {
            let ctx = &ctx.within(max_h.saturating_sub(3 + told));
            framed(m, top, width, ctx, target == Some(top))
        }
        None => region(m, BOTTOM, width, ctx, target),
    };
    let (mut overlay, mut overlay_cursor) = match m.top_overlay() {
        // its frame takes two rows, and the bottom region has a gap above it
        Some(top) if docked.is_none() => {
            let taken = bottom.len() + usize::from(!bottom.is_empty()) + 2 + told;
            let ctx = &ctx.within(max_h.saturating_sub(taken));
            framed(m, top, width, ctx, target == Some(top))
        }
        _ => (Vec::new(), None),
    };
    if overlay_cursor.is_some() {
        bottom_cursor = None;
    }
    keep_gap_above(&mut bottom, &mut bottom_cursor);

    let mut bottom_cut = 0;
    if bottom.len() > max_h {
        let cut = bottom.len() - max_h;
        bottom_cut = cut;
        bottom.drain(..cut);
        bottom_cursor = bottom_cursor.and_then(|(r, c)| r.checked_sub(cut as u16).map(|r| (r, c)));
    }
    let room = max_h - bottom.len();
    let overlay_rows = overlay.len().saturating_sub(2) as u16;
    let mut overlay_cut = 0;
    if overlay.len() > room {
        let cut = overlay.len() - room;
        overlay_cut = cut;
        overlay.drain(..cut);
        overlay_cursor =
            overlay_cursor.and_then(|(r, c)| r.checked_sub(cut as u16).map(|r| (r, c)));
    }
    let room = room - overlay.len();
    let mut cut = 0;
    if upper.len() > room {
        cut = upper.len() - room + 1;
        upper.drain(..cut.min(upper.len()));
        if room > 0 {
            let marker = fill("⋯ {n} more lines above", &[("n", &cut)]);
            upper.insert(0, Line::from(Span::styled(marker, theme::muted())));
        }
    }

    if let Some(top) = docked.filter(|_| told_at.is_none_or(|row| row < cut)) {
        // in the row of the upper line, or in the first one left of the box
        let at = 1usize.saturating_sub(bottom_cut);
        let line = about::edge(m, top, width, edge_of(target == Some(top)));
        if let (Some(row), Some(line)) = (bottom.get_mut(at), line) {
            *row = line;
        }
    }

    let overlay_at = upper.len() as u16;
    let bottom_at = overlay_at + overlay.len() as u16;
    let cursor = overlay_cursor
        .map(|(r, c)| (overlay_at + r, c))
        .or(bottom_cursor.map(|(r, c)| (bottom_at + r, c)));

    let overlay_hit = match docked {
        // after the gap line and the top rule
        Some(top) => {
            let rows = bottom.len().saturating_sub(3) as u16;
            let row = bottom_at as i32 + 2 - bottom_cut as i32;
            Some((top, row, 2, width.saturating_sub(4).max(1), rows))
        }
        None => m.top_overlay().map(|top| {
            let row = overlay_at as i32 + 1 - overlay_cut as i32;
            (top, row, 2, width.saturating_sub(4).max(1), overlay_rows)
        }),
    };

    let mut lines = upper;
    lines.extend(overlay);
    lines.extend(bottom);
    Screen { lines, cursor, overlay: overlay_hit }
}

/// The top overlay when it asks to sit where the input box is.
pub(crate) fn docked_overlay(m: &Model) -> Option<NodeId> {
    m.top_overlay()
        .filter(|t| m.node(*t).is_some_and(|n| n.comp.docked()))
}

/// The bottom region always keeps one blank line from whatever is above it.
pub(crate) fn keep_gap_above(bottom: &mut Vec<Line<'static>>, cursor: &mut Option<(u16, u16)>) {
    if !bottom.is_empty() {
        bottom.insert(0, Line::default());
        *cursor = cursor.map(|(r, c)| (r + 1, c));
    }
}

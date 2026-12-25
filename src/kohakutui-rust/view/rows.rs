//! Rows of nodes one under another: which of them a window shows, where each part of it is on
//! the screen, and what is at a place of it.

use ratatui::text::Line;

use super::render::{node_lines, Controls, Drawn};
use super::{ControlSpot, Reveal};
use crate::model::Model;
use crate::proto::NodeId;
use crate::widgets::Ctx;

/// The lines of the focused node to bring into a view of `room` rows, among `spots` ((first
/// line, lines, node)): all of it when it just got the keys and fits, else the row they act on.
pub(crate) fn spot(
    m: &Model,
    mut spots: impl Iterator<Item = (usize, usize, NodeId)>,
    target: Option<NodeId>,
    reveal: Reveal,
    room: usize,
) -> Option<(usize, usize)> {
    if reveal == Reveal::Nothing {
        return None;
    }
    let (at, len, id) = spots.find(|(_, _, id)| Some(*id) == target)?;
    let row = m.comp(id).and_then(|c| c.focus_row());
    match row {
        Some(row) if reveal == Reveal::Row || len > room => Some((at + usize::from(row), 1)),
        _ => Some((at, len)),
    }
}

/// The first line of a view of `room` rows, now at `top`, moved as little as shows `spot`.
pub(crate) fn into_view(top: usize, room: usize, (at, len): (usize, usize)) -> usize {
    if at < top {
        at
    } else if at + len > top + room {
        (at + len).saturating_sub(room).min(at)
    } else {
        top
    }
}

/// Children of a node one under another: their lines, the caret of `target` (row, column) when
/// it is one of them, and each child's (first line, lines, node).
#[derive(Debug, Default)]
pub(crate) struct Stacked {
    pub lines: Vec<Line<'static>>,
    pub cursor: Option<(u16, u16)>,
    pub rows: Vec<(usize, usize, NodeId)>,
}

/// The children of `parent` stacked at `width`.
pub(crate) fn stacked(
    m: &Model,
    parent: NodeId,
    width: u16,
    ctx: &Ctx,
    target: Option<NodeId>,
) -> Stacked {
    let mut out = Stacked::default();
    for &child in m.children(parent) {
        if m.hidden(child) {
            continue;
        }
        let mut sink = None;
        let got = node_lines(m, child, width, ctx, target, &mut sink);
        if let Some((r, c)) = sink {
            out.cursor = Some((out.lines.len() as u16 + r, c));
        }
        out.rows.push((out.lines.len(), got.len(), child));
        out.lines.extend(got);
    }
    out
}

/// The part of each child's rows inside the window `[top, top + room)`, placed from screen
/// row `y`: (screen row, rows, node, the node's first row shown).
pub(crate) fn visible_rows(
    rows: &[(usize, usize, NodeId)],
    top: usize,
    room: usize,
    y: u16,
) -> Vec<(u16, u16, NodeId, u16)> {
    rows.iter()
        .filter(|(at, len, _)| at + len > top && *at < top + room)
        .map(|&(at, len, id)| {
            let first = at.max(top);
            let last = (at + len).min(top + room);
            (y + (first - top) as u16, (last - first) as u16, id, (first - at) as u16)
        })
        .collect()
}

/// The part of each control inside the window `[top, top + room)`, placed from screen `(x, y)`.
pub(crate) fn visible_controls(
    controls: &Controls,
    top: usize,
    room: usize,
    (x, y): (u16, u16),
) -> Vec<ControlSpot> {
    let shown = |c: &Drawn| {
        let &(y, rows, id, skip) = visible_rows(&[(c.row, c.rows, c.id)], top, room, y).first()?;
        Some(ControlSpot { id, y, x: x + c.x, rows, width: c.width, skip })
    };
    controls.iter().filter_map(shown).collect()
}

/// The control at screen `(col, row)`, with the row and column in its own coordinates.
pub(crate) fn control_in(
    spots: &[ControlSpot],
    (col, row): (u16, u16),
) -> Option<(NodeId, u16, u16)> {
    spots
        .iter()
        .find(|s| {
            (s.y..s.y + s.rows).contains(&row) && (s.x..s.x.saturating_add(s.width)).contains(&col)
        })
        .map(|s| (s.id, row - s.y + s.skip, col - s.x))
}

/// The node drawn at screen `(col, row)` in a set of recorded rows, with the row and column
/// in the node's own coordinates.
pub(crate) fn node_at(
    rows: &[(u16, u16, NodeId, u16)],
    x0: u16,
    col: u16,
    row: u16,
) -> Option<(NodeId, u16, u16)> {
    rows.iter()
        .find(|(y, h, _, _)| row >= *y && row < y + h)
        .map(|&(y, _, id, skip)| (id, row - y + skip, col.saturating_sub(x0)))
}

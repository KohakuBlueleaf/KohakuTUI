//! Scrollback flushing: which transcript lines are final and may be written above the viewport.
//!
//! Cells flush strictly in order. The head cell may flush partially when it streams: its prefix
//! once, then each stable body line by source offset, then the trailer when it seals (§5.1).

use ratatui::text::Line;

use super::render::{cell_parts, forget, node_lines, separator, FirstFold};
use crate::model::{FlushState, Model};
use crate::proto::NodeId;
use crate::text::theme;
use crate::widgets::{Cell, Ctx};

/// Bounds one flush: at most `lines` lines of whole cells, the newest; `note` (`{n}`: how many)
/// stands for the cells left out.
#[derive(Debug, Clone)]
pub struct Backlog {
    pub lines: usize,
    pub note: String,
}

/// Marks the oldest unwritten cells as written when the ones ready to flush (`all`: every one)
/// exceed the backlog, without laying them out; returns the line that stands for them. The
/// newest cell is kept however long it is, unless the backlog is 0.
fn leave_out(
    m: &mut Model,
    width: u16,
    ctx: &Ctx,
    backlog: Option<&Backlog>,
    all: bool,
) -> Option<Line<'static>> {
    let backlog = backlog?;
    let ready: Vec<NodeId> = m
        .unwritten()
        .iter()
        .copied()
        .filter(|id| m.flush_state(*id).is_none())
        .take_while(|id| all || m.node(*id).is_some_and(|n| n.sealed))
        .collect();
    let (mut kept, mut used, mut newest) = (0, 0, true);
    for &id in ready.iter().rev() {
        let mut sink = None;
        used += separator(m, id).len() + node_lines(m, id, width, ctx, None, &mut sink).len();
        if used > backlog.lines && (!newest || backlog.lines == 0) {
            break;
        }
        newest = newest && m.node(id).is_some_and(|n| n.hidden);
        kept += 1;
    }
    let older = &ready[..ready.len() - kept];
    for &id in older {
        m.set_flush(id, FlushState::Full);
    }
    let left_out = older
        .iter()
        .filter(|id| m.node(**id).is_some_and(|n| !n.hidden))
        .count();
    let note = backlog.note.replace("{n}", &left_out.to_string());
    (left_out > 0).then(|| Line::styled(note, theme::muted()))
}

/// Takes every line that became final since the last call, advancing flush state. A hidden
/// node writes nothing: sealed it is passed over, open it holds back what follows, as every
/// open node does.
pub fn take_flushable(
    m: &mut Model,
    width: u16,
    ctx: &Ctx,
    backlog: Option<&Backlog>,
) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let mut note = leave_out(m, width, ctx, backlog, false);
    // only the shown document reaches scrollback; another one flushes when it is shown
    let (cells, written) = (m.unwritten().to_vec(), m.written());

    let mut folds = FirstFold::behind(written);
    for (i, id) in cells.into_iter().enumerate() {
        if i > 0 {
            // the one before did not end the loop: it is written whole
            m.set_written(folds.written(written.nodes + i));
        }
        let ctx = &folds.ctx(m, id, ctx);
        let state = m.flush_state(id);
        if state == Some(FlushState::Full) {
            continue;
        }
        if state.is_none() {
            out.extend(note.take());
        }
        let sealed = m.node(id).is_some_and(|n| n.sealed);
        let is_cell = m.comp_as::<Cell>(id).is_some();

        // a plain node in the transcript flushes whole, once sealed
        if !is_cell {
            if !sealed {
                break;
            }
            out.extend(separator(m, id));
            let mut sink = None;
            out.extend(node_lines(m, id, width, ctx, None, &mut sink));
            m.set_flush(id, FlushState::Full);
            forget(m, id);
            continue;
        }

        let parts = cell_parts(m, id, width, ctx);
        match (state, sealed) {
            (None, true) => {
                out.extend(separator(m, id));
                out.extend(parts.all());
                m.set_flush(id, FlushState::Full);
                forget(m, id);
            }
            (None, false) => {
                let Some((stable, _, end)) = parts.body else {
                    break;
                };
                if stable.is_empty() {
                    break;
                }
                out.extend(separator(m, id));
                out.extend(parts.prefix);
                out.extend(stable.into_iter().map(|l| l.line));
                m.set_flush(id, FlushState::Partial { src_off: end });
                break;
            }
            (Some(FlushState::Partial { src_off }), _) => {
                let (stable, pending, end) = parts.body.unwrap_or_default();
                let end = end.max(src_off);
                out.extend(
                    stable
                        .into_iter()
                        .filter(|l| l.src >= src_off)
                        .map(|l| l.line),
                );
                if sealed {
                    out.extend(pending);
                    out.extend(parts.trailer);
                    m.set_flush(id, FlushState::Full);
                    forget(m, id);
                } else {
                    m.set_flush(id, FlushState::Partial { src_off: end });
                    break;
                }
            }
            (Some(FlushState::Full), _) => unreachable!("full cells are skipped above"),
        }
    }
    out.extend(note);
    out
}

/// Takes every remaining transcript line as if each cell had sealed, for shutdown.
pub fn flush_all(
    m: &mut Model,
    width: u16,
    ctx: &Ctx,
    backlog: Option<&Backlog>,
) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let mut note = leave_out(m, width, ctx, backlog, true);
    let cells = m.unwritten().to_vec();

    let mut folds = FirstFold::behind(m.written());
    for id in cells {
        let ctx = &folds.ctx(m, id, ctx);
        match m.flush_state(id) {
            Some(FlushState::Full) => continue,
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
                out.extend(parts.trailer);
            }
            None => {
                out.extend(note.take());
                out.extend(separator(m, id));
                let mut sink = None;
                out.extend(node_lines(m, id, width, ctx, None, &mut sink));
            }
        }
        m.set_flush(id, FlushState::Full);
    }
    out
}

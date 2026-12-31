//! What a docked dialog is about, such as the command it asks to run: the application shows it in
//! a node of its own above the dialog (`about_node`). In every frame in which the beginning of
//! that node is not in sight, for want of rows or in the other mode, the `about` of the dialog
//! stands in the upper line of its box.

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::inline::{docked_overlay, region};
use super::render::collect_controls;
use super::ViewState;
use crate::model::{Model, LIVE};
use crate::proto::NodeId;
use crate::text::{display_width, source, theme};
use crate::widgets::{cut_middle, Ctx};

/// The live rows at `width`, and in which of them the node begins that says what the docked
/// dialog is about.
pub(crate) fn live(m: &Model, width: u16, ctx: &Ctx) -> (Vec<Line<'static>>, Option<usize>) {
    let told = docked_overlay(m)
        .and_then(|top| m.node(top))
        .and_then(|n| n.about.node);
    let ctx = Ctx { told, ..*ctx };
    let ((lines, _), drawn) = collect_controls(|| region(m, LIVE, width, &ctx, None));
    let begins = drawn.iter().find(|d| Some(d.id) == told).map(|d| d.row);
    (lines, begins)
}

/// Whether an area on the screen shows the beginning of what dialog `top` is about, now that the
/// areas are drawn; for one in the live rows it is `begins`, the row it begins in, that has to be
/// one of the `rows` there are.
pub(crate) fn in_sight(
    m: &Model,
    vs: &ViewState,
    top: NodeId,
    begins: Option<usize>,
    rows: usize,
) -> bool {
    let Some(node) = m.node(top).and_then(|n| n.about.node) else {
        return false;
    };
    match m.area_of(node) {
        Some(LIVE) => begins.is_some_and(|row| row < rows),
        Some(area) if vs.placed.shows(area) => {
            let view = vs.views.get(&m.shown_in(area));
            view.is_some_and(|v| v.began(m, node))
        }
        _ => false,
    }
}

/// The upper line of the box of dialog `top`, `width` wide in `edge`, with what it is about;
/// None for one that is about nothing.
pub(crate) fn edge(m: &Model, top: NodeId, width: u16, edge: Style) -> Option<Line<'static>> {
    // the corners, a dash and a blank before the text, a blank and a dash after it
    const TAKEN: usize = 6;
    let text = &m.node(top)?.about.text;
    let room = usize::from(width).saturating_sub(TAKEN);
    if text.is_empty() || room == 0 {
        return None;
    }
    let text = cut_middle(text, room);
    let dashes = room + 1 - display_width(&text);
    Some(Line::from(vec![
        Span::styled("╭─ ", source::rule(edge)),
        Span::styled(text, source::rule(theme::bold())),
        Span::styled(format!(" {}╮", "─".repeat(dashes)), source::rule(edge)),
    ]))
}

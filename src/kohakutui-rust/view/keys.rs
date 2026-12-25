//! Which node has the keys, and which one gets them next: an open dialog, the node or area the
//! user went to, else the first input on the screen.

use super::doc::Keep;
use super::ViewState;
use crate::model::{Model, BOTTOM, HEAD, LIVE, OVERLAYS, PANELS, TRANSCRIPT};
use crate::proto::{Mode, NodeId};
use crate::widgets::Stack;

/// The node that receives keys: the top overlay (unless the user typed away from it), else a
/// valid focus, else the first input. An area without an input can have them too.
pub fn input_target(m: &Model, vs: &ViewState) -> Option<NodeId> {
    let top = m.top_overlay();
    if let Some(top) = top.filter(|t| vs.overlay_blur != Some(*t)) {
        return Some(top);
    }
    page_input(m, vs).or(top)
}

/// The input outside the overlays that keys go to: a valid focus (a control in an open
/// transcript cell counts once focused), else the first input outside the transcript.
pub(crate) fn page_input(m: &Model, vs: &ViewState) -> Option<NodeId> {
    let there = vs.areas(m);
    let is_there = |area: NodeId| {
        let side = |a: &NodeId| *a == area || (*a == PANELS && m.is_within(area, PANELS));
        there.as_ref().is_none_or(|list| list.iter().any(side))
    };
    let open = |id: NodeId| {
        takes_keys(m, id) && m.area_of(id).is_some_and(|a| a != OVERLAYS && is_there(a))
    };
    if let Some(f) = vs.focus {
        if open(f) {
            return Some(f);
        }
        if (f == TRANSCRIPT || m.is_area(f)) && vs.mode == Mode::Fullscreen && is_there(f) {
            return Some(control_in(m, vs, f).unwrap_or(f));
        }
    }
    let first = |region: NodeId| m.inputs_in(region).into_iter().find(|id| open(*id));
    if let Some(id) = [BOTTOM, LIVE, PANELS]
        .into_iter()
        .filter(|r| vs.mode == Mode::Inline || vs.shows(*r) || *r == PANELS)
        .find_map(first)
    {
        return Some(id);
    }
    // an application's own layout: the first area on the screen with something to use
    let drawn = vs.placed.areas.iter().filter(|p| !p.strip);
    let drawn: Vec<NodeId> = drawn.map(|p| p.leaf.id).collect();
    let list = if drawn.is_empty() {
        there.clone().unwrap_or_default()
    } else {
        drawn
    };
    let own = |a: &NodeId| vs.layout.is_some() && vs.mode == Mode::Fullscreen && m.is_area(*a);
    list.into_iter()
        .filter(own)
        .find_map(|area| control_in(m, vs, area))
}

/// What has the keys in `area` when the area is given them: the control that had them last,
/// else the first one.
fn control_in(m: &Model, vs: &ViewState, area: NodeId) -> Option<NodeId> {
    let last = vs.last_in.get(&area).copied();
    if let Some(id) = last.filter(|id| takes_keys(m, *id) && m.area_of(*id) == Some(area)) {
        return Some(id);
    }
    let under = m.shown_in(area);
    let mut inside = m.inputs_in(under).into_iter();
    inside.find(|id| *id != under && takes_keys(m, *id))
}

/// Whether `id` can be given the keys: open, on screen and an input.
pub(crate) fn takes_keys(m: &Model, id: NodeId) -> bool {
    m.node(id).is_some_and(|n| !n.sealed && n.comp.focusable())
        && !m.ancestors_sealed(id)
        && !m.hidden(id)
}

/// The areas on the screen of an application's layout, in the order the keys go through them:
/// the conversation first and the input last, the others between them as they stand.
fn in_turn(vs: &ViewState) -> Vec<NodeId> {
    let shown = vs.placed.areas.iter().filter(|p| !p.strip);
    let mut ids: Vec<NodeId> = shown.map(|p| p.leaf.id).collect();
    ids.sort_by_key(|id| match *id {
        TRANSCRIPT => 0,
        LIVE => 1,
        BOTTOM => 3,
        _ => 2,
    });
    ids
}

/// The areas in the order the keys go through them, each with the node its inputs are under.
fn order(m: &Model, vs: &ViewState) -> Vec<NodeId> {
    let full = vs.mode == Mode::Fullscreen;
    if full && vs.layout.is_some() {
        let shown = in_turn(vs).into_iter();
        return shown.map(|id| m.shown_in(id)).collect();
    }
    let mut out = vec![m.doc(), LIVE];
    if full {
        out.extend([HEAD, PANELS]);
    }
    out.push(BOTTOM);
    out
}

fn inputs(m: &Model, vs: &ViewState, under: impl Fn(&Model, NodeId) -> Vec<NodeId>) -> Vec<NodeId> {
    order(m, vs)
        .into_iter()
        .flat_map(|r| under(m, r))
        .filter(|id| takes_keys(m, *id))
        .collect()
}

/// Every open focusable node in layout order: controls in the shown document's open cells
/// (forms in a reply that is still live), the live region, then, in full screen, the head
/// row and the panes, and the bottom region.
pub(crate) fn focusable(m: &Model, vs: &ViewState) -> Vec<NodeId> {
    inputs(m, vs, Model::inputs_in)
}

/// The same nodes in the order tab reaches them: a container with `tab_order: "newest"` gives
/// its last child first, and a document with it comes after the live region under it.
pub(crate) fn in_tab_order(m: &Model, vs: &ViewState) -> Vec<NodeId> {
    fn walk(m: &Model, id: NodeId) -> Vec<NodeId> {
        let kids = m.children(id).iter().copied();
        let newest = m.comp_as::<Stack>(id).is_some_and(|s| s.tab_newest);
        let kids: Vec<NodeId> = if newest {
            kids.rev().collect()
        } else {
            kids.collect()
        };
        let inside = kids.into_iter().flat_map(|kid| walk(m, kid));
        std::iter::once(id).chain(inside).collect()
    }
    let mut found = inputs(m, vs, walk);
    if m.comp_as::<Stack>(m.doc()).is_some_and(|s| s.tab_newest) {
        found.sort_by_key(|id| m.region_of(*id) != Some(LIVE));
    }
    found
}

/// Moves the keys to the next area (the document, the head row, each open pane or area, the
/// input): its first focusable node, or a named area
/// itself when it has none and shows only a part of what is in it.
pub(crate) fn cycle_area(m: &Model, vs: &mut ViewState, back: bool) {
    let inputs = in_tab_order(m, vs);
    let own = vs.layout.is_some();
    let areas: Vec<NodeId> = if own {
        in_turn(vs)
    } else {
        let shown = vs.placed.areas.iter().filter(|p| !p.strip);
        let panes = shown
            .map(|p| p.leaf.id)
            .filter(|id| m.is_within(*id, PANELS));
        let panes = panes.filter(|id| *id != PANELS);
        [TRANSCRIPT, LIVE, HEAD]
            .into_iter()
            .chain(panes)
            .chain([BOTTOM])
            .collect()
    };
    let scrolls = |area: NodeId| {
        let view = vs.views.get(&m.shown_in(area));
        let more = |v: &super::doc::View| {
            v.manner.keep != Keep::Number && v.laid.lines_in_all() > usize::from(v.area.height)
        };
        m.is_area(area) && view.is_some_and(more)
    };
    let stop = |area: NodeId| {
        let under = m.shown_in(area);
        let first = inputs.iter().find(|i| m.is_within(**i, under)).copied();
        if m.is_area(area) {
            return (first.is_some() || scrolls(area)).then_some(area);
        }
        first
    };
    let stops: Vec<(NodeId, NodeId)> = areas
        .into_iter()
        .filter_map(|a| Some((m.shown_in(a), stop(a)?)))
        .collect();
    if stops.is_empty() {
        return;
    }
    let cur = input_target(m, vs);
    let at = stops
        .iter()
        .position(|(a, _)| cur.is_some_and(|t| m.is_within(t, *a)));
    let n = stops.len();
    let next = match (at, back) {
        (Some(i), false) => (i + 1) % n,
        (Some(i), true) => (i + n - 1) % n,
        (None, _) => 0,
    };
    vs.focus = Some(stops[next].1);
}

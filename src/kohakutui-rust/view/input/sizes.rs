//! The sizes of areas: dragging the line between two of them, closing one to a strip and
//! opening it again, with the mouse or with alt+←/→. A side pane keeps its size itself and says
//! so as a `pane` event; of any other area the view keeps it.

use std::time::Instant;

use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEventKind};

use crate::model::{Model, PANELS};
use crate::proto::value::map;
use crate::proto::{Event, NodeId, Value};
use crate::view::frame::titled;
use crate::view::place::{Bar, Key, Owner};
use crate::view::ViewState;
use crate::widgets::Pane;

/// Two presses on a line this close are a double-click.
const DOUBLE_CLICK_MS: u128 = 400;
/// Cells a press of alt+←/→ moves a line.
const STEP: u16 = 2;

/// A line being dragged.
#[derive(Debug, Clone)]
pub(crate) struct Drag {
    pub owner: Owner,
    pub flat: bool,
    /// The size when the drag started: a release without a change reports nothing.
    pub from: usize,
}

/// The side pane whose size `owner` is.
fn pane_of(m: &Model, owner: &Owner) -> Option<NodeId> {
    let first = owner.key.first;
    let pane = m.comp_as::<Pane>(first).is_some() && m.children(PANELS).contains(&first);
    pane.then_some(first)
}

/// The side pane at a place, the line that changes its size included.
pub(super) fn pane_at(m: &Model, vs: &ViewState, at: (u16, u16)) -> Option<NodeId> {
    let bars = &vs.placed.bars;
    let on = |bar: &Bar| bar.at.contains(at.into());
    let mut panes = vs.placed.areas.iter();
    let hit = panes.find(|p| {
        m.comp_as::<Pane>(p.leaf.id).is_some()
            && (p.all.contains(at.into()) || p.bar.is_some_and(|i| on(&bars[i])))
    });
    hit.map(|p| p.leaf.id)
}

/// Whether two presses on the line of `id` make a double-click; remembers this one.
fn double_click(vs: &mut ViewState, id: NodeId) -> bool {
    let now = Instant::now();
    let double = vs.divider_click.is_some_and(|(prev, at)| {
        prev == id && now.duration_since(at).as_millis() <= DOUBLE_CLICK_MS
    });
    vs.divider_click = if double { None } else { Some((id, now)) };
    double
}

/// Sets a pane's width (content columns) or collapsed flag and reports it as a `pane` event.
fn set_pane(
    m: &mut Model,
    id: NodeId,
    width: Option<usize>,
    collapsed: Option<bool>,
    events: &mut Vec<Event>,
) {
    let width = width.map(|w| ("width", Value::from(w as u64)));
    let collapsed = collapsed.map(|c| ("collapsed", Value::from(c)));
    if let Some(n) = m.node_mut(id) {
        let _ = n
            .comp
            .update(&map(width.into_iter().chain(collapsed).collect()));
    }
    m.bump(id);
    if let Some(p) = m.comp_as::<Pane>(id) {
        events.push(Event::Pane { id, width: p.width as u64, collapsed: p.collapsed });
    }
}

/// Closes an area to a strip, or opens it.
fn fold(
    m: &mut Model,
    vs: &mut ViewState,
    key: &Key,
    leaves: &[NodeId],
    closed: bool,
    events: &mut Vec<Event>,
) {
    if m.comp_as::<Pane>(key.first).is_some() {
        set_pane(m, key.first, None, Some(closed), events);
        return;
    }
    vs.changed.change(key, |held| held.folded = Some(closed));
    vs.by_user.extend(leaves);
}

/// The size `owner` has with its line at `at`, a column or a row.
fn dragged(owner: &Owner, at: u16) -> u16 {
    match owner.before {
        true => at.saturating_sub(owner.edge),
        false => owner.edge.saturating_sub(at + 1),
    }
}

/// The mouse on a line, a title or a strip, or while a line is dragged. None: not theirs.
pub(super) fn mouse(
    m: &mut Model,
    vs: &mut ViewState,
    kind: MouseEventKind,
    (col, row): (u16, u16),
    events: &mut Vec<Event>,
) -> Option<bool> {
    // a drag owns the mouse until the release (a press means the release was lost)
    if matches!(kind, MouseEventKind::Down(_)) {
        vs.drag = None;
    }
    if let Some(drag) = vs.drag.clone() {
        let pane = pane_of(m, &drag.owner);
        match kind {
            MouseEventKind::Drag(MouseButton::Left) => {
                let size = dragged(&drag.owner, if drag.flat { row } else { col });
                match pane {
                    Some(id) => {
                        let size = size.min(vs.screen_width / 2);
                        if let Some(n) = m.node_mut(id) {
                            let _ = n
                                .comp
                                .update(&map(vec![("width", Value::from(size as u64))]));
                        }
                        m.bump(id);
                    }
                    None => {
                        let (small, large) = drag.owner.range;
                        let size = size.clamp(small, large);
                        vs.changed
                            .change(&drag.owner.key, |held| held.size = Some(size));
                    }
                }
                return Some(true);
            }
            MouseEventKind::Up(MouseButton::Left) => {
                vs.drag = None;
                let changed = match pane {
                    Some(id) => m.comp_as::<Pane>(id).is_some_and(|p| p.width != drag.from),
                    None => {
                        let now = vs.changed.get(&drag.owner.key).size;
                        now.is_some_and(|n| usize::from(n) != drag.from)
                    }
                };
                if changed {
                    // a drag is not the first half of a double-click
                    vs.divider_click = None;
                    match pane {
                        Some(id) => set_pane(m, id, None, None, events),
                        None => vs.by_user.extend(&drag.owner.leaves),
                    }
                }
                return Some(true);
            }
            _ => {}
        }
    }
    if kind != MouseEventKind::Down(MouseButton::Left) {
        return None;
    }
    press(m, vs, (col, row), events)
}

fn press(
    m: &mut Model,
    vs: &mut ViewState,
    (col, row): (u16, u16),
    events: &mut Vec<Event>,
) -> Option<bool> {
    let bars = vs.placed.bars.iter();
    let bar = bars.rev().find(|b| b.at.contains((col, row).into()));
    if let Some(bar) = bar.cloned() {
        let Some(owner) = bar.owner.clone() else {
            return Some(false);
        };
        let on_title = titled(&bar).is_some_and(|cols| cols.contains(&col))
            && bar.title.as_ref().is_some_and(|t| owner.leaves == [t.1]);
        let closes = on_title || (owner.drags && double_click(vs, owner.key.first));
        if owner.strip {
            fold(m, vs, &owner.key, &owner.leaves, false, events);
        } else if owner.folds && (closes || !owner.drags) {
            fold(m, vs, &owner.key, &owner.leaves, true, events);
        } else if owner.drags {
            let pane = pane_of(m, &owner).and_then(|id| m.comp_as::<Pane>(id));
            let from = pane.map_or(usize::from(owner.size), |p| p.width);
            vs.drag = Some(Drag { owner, flat: bar.flat, from });
        }
        return Some(true);
    }
    let areas = vs.placed.areas.iter();
    let on = |p: &&crate::view::place::Place| {
        (p.strip && p.all.contains((col, row).into()))
            || (p.title == Some(row) && (p.all.x..p.all.right()).contains(&col))
    };
    let place = areas.into_iter().find(on)?.clone();
    match &place.folds {
        Some(key) => fold(m, vs, key, &[place.leaf.id], !place.strip, events),
        None => vs.focus_on(place.leaf.id),
    }
    Some(true)
}

/// alt+←/→ in an area moves the line beside it that changes its size (two columns a press).
pub(super) fn key(
    m: &mut Model,
    vs: &mut ViewState,
    target: Option<NodeId>,
    code: KeyCode,
    mods: KeyModifiers,
    events: &mut Vec<Event>,
) -> bool {
    if !mods.contains(KeyModifiers::ALT) || !matches!(code, KeyCode::Left | KeyCode::Right) {
        return false;
    }
    let Some(area) = target.and_then(|t| m.area_of(t)) else {
        return false;
    };
    let mut owners = vs.placed.bars.iter().filter(|b| !b.flat);
    let owner = owners.find_map(|b| {
        let owner = b.owner.as_ref().filter(|o| o.drags && !o.strip)?;
        owner.leaves.contains(&area).then(|| owner.clone())
    });
    let Some(owner) = owner else {
        return false;
    };
    // the line follows the arrow: right widens what is left of it and narrows what is right
    let wider = (code == KeyCode::Right) == owner.before;
    let Some((id, p)) = pane_of(m, &owner).and_then(|id| Some((id, m.comp_as::<Pane>(id)?))) else {
        let (small, large) = owner.range;
        let size = match wider {
            true => owner.size.saturating_add(STEP),
            false => owner.size.saturating_sub(STEP),
        };
        let size = size.clamp(small, large);
        vs.changed.change(&owner.key, |held| held.size = Some(size));
        vs.by_user.extend(&owner.leaves);
        return true;
    };
    let step = usize::from(STEP);
    let w = if wider {
        p.width + step
    } else {
        p.width.saturating_sub(step).max(p.min)
    };
    let w = w.min(vs.screen_width as usize / 2);
    set_pane(m, id, Some(w), None, events);
    true
}

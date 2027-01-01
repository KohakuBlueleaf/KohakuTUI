//! Which dialog the user saw when they pressed something. A dialog that came meanwhile, and one
//! that has its answer already, take nothing of that.

use std::time::Instant;

use super::{input_target, ViewState};
use crate::model::Model;
use crate::proto::{Event, NodeId};

/// The top overlay on the screen, since when, and the one before.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Seen {
    top: Option<NodeId>,
    since: Instant,
    before: Option<NodeId>,
}

impl Seen {
    pub fn new() -> Self {
        Seen { top: None, since: Instant::now(), before: None }
    }

    /// The frame that begins at `now` has `top` over the others.
    pub fn drawn(&mut self, top: Option<NodeId>, now: Instant) {
        if top != self.top {
            *self = Seen { top, since: now, before: self.top };
        }
    }

    fn at(&self, at: Instant) -> Option<NodeId> {
        if at < self.since {
            self.before
        } else {
            self.top
        }
    }
}

/// Has `handle` take what the user did `at` that time: it goes to the dialog they saw, or to
/// what is under it once that has its answer. Without an input there it goes to the new one.
pub(crate) fn take<R>(
    m: &mut Model,
    vs: &mut ViewState,
    at: Instant,
    events: &mut Vec<Event>,
    handle: impl FnOnce(&mut Model, &mut ViewState, &mut Vec<Event>) -> R,
) -> R {
    let seen = vs.seen.at(at);
    if seen != m.top_overlay() {
        m.pass_by(seen);
        if seen.is_none() && input_target(m, vs).is_none() {
            m.pass_by_none();
        }
    }
    let (top, from) = (m.top_overlay(), events.len());
    let done = handle(m, vs, events);
    for ev in &events[from..] {
        match ev {
            Event::Select { id, .. } => m.raised(*id, "select"),
            Event::Submit { id, .. } => m.raised(*id, "submit"),
            Event::Close { id, .. } => m.raised(*id, "close"),
            _ => {}
        }
    }
    // what the user opened or closed with that is known to them before it is drawn
    let now = m.top_overlay();
    if now != top {
        vs.seen = Seen { top: now, since: at, before: now };
    }
    m.pass_by_none();
    done
}

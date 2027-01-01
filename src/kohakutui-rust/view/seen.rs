//! Which dialog the user saw when they pressed something: one that came meanwhile takes nothing of
//! that, unless it comes in the place of another.

use std::time::{Duration, Instant};

use super::{input_target, ViewState};
use crate::model::Model;
use crate::proto::{Event, NodeId};

/// A dialog that comes so soon after the application took one away is in the place of that.
const IN_ITS_PLACE: Duration = Duration::from_millis(150);

/// The top overlay on the screen, since when, and the one before.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Seen {
    top: Option<NodeId>,
    since: Instant,
    before: Option<NodeId>,
    /// When the application took away the one that was on the screen.
    left: Option<Instant>,
}

impl Seen {
    pub fn new() -> Self {
        Seen { top: None, since: Instant::now(), before: None, left: None }
    }

    /// The frame that begins at `now` shows the overlays as they are.
    pub fn drawn(&mut self, m: &Model, now: Instant) {
        let top = m.top_overlay();
        if top != self.top {
            let gone = self.top.is_some_and(|id| !m.contains(id));
            let left = if gone { Some(now) } else { self.left };
            *self = Seen { top, since: now, before: self.top, left };
        }
    }

    fn just_left(&self, at: Instant) -> bool {
        self.left.is_some_and(|left| at < left + IN_ITS_PLACE)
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
/// what is under it once that is over. Without an input there it goes to the new one.
pub(crate) fn take<R>(
    m: &mut Model,
    vs: &mut ViewState,
    at: Instant,
    events: &mut Vec<Event>,
    handle: impl FnOnce(&mut Model, &mut ViewState, &mut Vec<Event>) -> R,
) -> R {
    let seen = vs.seen.at(at);
    if seen != m.top_overlay() && !vs.seen.just_left(at) {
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
        vs.seen = Seen { top: now, since: at, before: now, left: None };
    }
    m.pass_by_none();
    done
}

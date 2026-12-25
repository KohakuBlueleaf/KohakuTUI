//! Drawing entries: for their heights, and again when the view comes to them.

use std::ops::Range;
use std::time::{Duration, Instant};

use ratatui::text::Line;

use super::{Entry, Laid};
use crate::model::Model;
use crate::proto::NodeId;
use crate::view::render::{
    cell_parts, collect_controls, forget, navigable, node_lines, Controls, Drawn,
};
use crate::widgets::{Cell, Ctx};

/// A frame measures this many entries whatever it takes, and goes on for this long.
const AT_LEAST: usize = 128;
const BUDGET: Duration = Duration::from_millis(8);

/// A child of the document as drawn, with what is in it by its line.
#[derive(Default)]
struct Drawing {
    lines: Vec<Line<'static>>,
    heads: Vec<(usize, NodeId)>,
    scrolls: Vec<(usize, usize, NodeId)>,
    controls: Controls,
    own: usize,
    caret: Option<(u16, u16)>,
}

fn draw_entry(m: &Model, id: NodeId, width: u16, ctx: &Ctx) -> Drawing {
    if m.comp_as::<Cell>(id).is_some() {
        // an open cell's controls (a form in a reply) take clicks where drawn
        let (mut parts, controls) = collect_controls(|| cell_parts(m, id, width, ctx));
        let mut heads = std::mem::take(&mut parts.heads);
        let scrolls = std::mem::take(&mut parts.scrolls);
        if navigable(m, id) {
            heads.insert(0, (0, id));
        }
        return Drawing { lines: parts.all(), heads, scrolls, controls, ..Default::default() };
    }
    // a page's own nodes draw the focus too, containers down to the control
    let mut caret = None;
    let (lines, mut controls) =
        collect_controls(|| node_lines(m, id, width, ctx, ctx.focus, &mut caret));
    let own = controls.iter().find(|d| d.id == id).map_or(0, |d| d.rows);
    controls.retain(|d| d.id != id);
    Drawing { lines, controls, own, caret, ..Default::default() }
}

/// How much time a frame has for entries the view does not show.
pub(super) struct Budget {
    whole: bool,
    done: usize,
    until: Instant,
}

impl Budget {
    /// `whole`: all there is, however long it takes.
    pub fn new(whole: bool) -> Self {
        Budget { whole, done: 0, until: Instant::now() + BUDGET }
    }

    pub fn left(&self) -> bool {
        self.whole || self.done < AT_LEAST || Instant::now() < self.until
    }

    pub fn spend(&mut self) {
        self.done += 1;
    }
}

impl Laid {
    /// Draws entry `i`, and keeps its lines until `release`.
    pub(super) fn measure(&mut self, m: &Model, i: usize) {
        let Some(look) = self.look else {
            return;
        };
        let e = &mut self.entries[i];
        let hint = self.hint.filter(|h| h.0 == e.id).map(|h| h.1);
        let d = draw_entry(m, e.id, look.width, &look.ctx.hinting(hint));

        if std::mem::take(&mut e.stale) {
            self.stale -= 1;
        }
        if e.height != d.lines.len() {
            e.height = d.lines.len();
            self.moved = self.moved.min(i);
        }
        (e.heads, e.scrolls) = match look.folds {
            true => (d.heads.into(), d.scrolls.into()),
            false => Default::default(),
        };
        (e.own, e.caret) = (d.own, d.caret);
        e.controls = d.controls.into();
        e.lines = Some(d.lines);
        self.kept.insert(e.id);
    }

    /// Entry `i` with its height known, its lines too when they are `wanted`; true when that
    /// moved others.
    pub(super) fn ensure(&mut self, m: &Model, i: usize, wanted: bool) -> bool {
        let e = &self.entries[i];
        if e.stale || (wanted && e.lines.is_none()) {
            self.measure(m, i);
        }
        self.moved != usize::MAX
    }

    /// Measures what is not known, from the newest up, as far as the budget goes.
    pub(super) fn measure_on(&mut self, m: &Model, budget: &mut Budget) {
        while self.stale > 0 && self.below > 0 && budget.left() {
            self.below -= 1;
            let i = self.below;
            if self.entries[i].stale {
                self.measure(m, i);
                // the last ones are likely to be on screen
                if budget.done >= AT_LEAST / 2 {
                    self.let_go(m, i);
                }
                budget.spend();
            }
        }
    }

    pub(super) fn let_go(&mut self, m: &Model, i: usize) {
        self.take_lines(m, i);
    }

    /// The lines of entry `i`, which are not kept any longer.
    pub(super) fn take_lines(&mut self, m: &Model, i: usize) -> Option<Vec<Line<'static>>> {
        let e = &mut self.entries[i];
        self.kept.remove(&e.id);
        let lines = e.lines.take()?;
        // an open one is likely to be drawn again
        if e.sealed {
            forget(m, e.id);
        }
        Some(lines)
    }

    /// Lets go of the lines of every entry outside `near` but `other`.
    pub(super) fn release(&mut self, m: &Model, near: Range<usize>, other: Option<usize>) {
        let far = |id: &NodeId| match self.at.get(id) {
            Some(&i) => {
                let e: &Entry = &self.entries[i];
                other != Some(i) && (e.start >= near.end || e.end() <= near.start)
            }
            None => true,
        };
        let gone: Vec<NodeId> = self.kept.iter().copied().filter(far).collect();
        for id in gone {
            match self.at.get(&id) {
                Some(&i) => self.let_go(m, i),
                None => {
                    self.kept.remove(&id);
                }
            }
        }
    }

    /// The entries with a line in `lines`.
    pub(super) fn within(&self, lines: &Range<usize>) -> Range<usize> {
        let first = self.entry_at(lines.start).unwrap_or(0);
        let after = self.entries.partition_point(|e| e.start < lines.end);
        first..after.max(first)
    }

    /// The shown entries of a range.
    pub(super) fn shown(&self, range: &Range<usize>) -> impl Iterator<Item = &Entry> {
        self.entries[range.clone()].iter().filter(|e| e.shown)
    }

    /// The input controls of an entry by their line in the document.
    pub(super) fn controls(e: &Entry) -> impl Iterator<Item = Drawn> + '_ {
        e.controls
            .iter()
            .map(|d| Drawn { row: e.base() + d.row, ..*d })
    }
}

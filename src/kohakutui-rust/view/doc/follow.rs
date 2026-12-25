//! Entries follow the model: what changed is measured anew, what moved gets its new place.

use std::collections::HashMap;

use super::{Entry, Laid, Look, Manner};
use crate::model::{Change, Model};
use crate::proto::NodeId;
use crate::view::render::fold_in;
use crate::widgets::{Cell, Ctx, Role};

/// The height of an entry nobody has measured, while no other tells better.
const GUESS: usize = 3;

/// Puts `i` into the ordered `list`, or takes it out.
fn set(list: &mut Vec<usize>, i: usize, on: bool) {
    match (list.binary_search(&i), on) {
        (Err(at), true) => list.insert(at, i),
        (Ok(at), false) => {
            list.remove(at);
        }
        _ => {}
    }
}

impl Laid {
    /// Brings the entries in line with the document as it is now, drawn at `width` with `ctx`.
    pub(super) fn follow(
        &mut self,
        m: &Model,
        manner: Manner,
        width: u16,
        expand_all: bool,
        ctx: &Ctx,
    ) {
        let expand_all = expand_all && manner.folds;
        let look = Look { width, folds: manner.folds, expand_all, ctx: ctx.expanded(expand_all) };
        if std::mem::replace(&mut self.gap, manner.gap) != manner.gap {
            self.moved = 0;
        }
        let before = self.look.replace(look);
        self.follow_changes(m);

        if let Some(b) = before {
            if b.expand_all != expand_all {
                self.refold(m);
            }
            if (b.width, b.expand_all, b.folds) != (width, expand_all, manner.folds) {
                self.restyle();
            }
            // a control draws otherwise with the keys than without
            if b.ctx.focus != ctx.focus {
                for id in [b.ctx.focus, ctx.focus].into_iter().flatten() {
                    self.stale_with(m, id);
                }
            }
        }
        for id in m.moving() {
            self.stale_with(m, id);
        }

        let hint = self
            .folds
            .last()
            .filter(|_| manner.folds)
            .and_then(|&i| Some((self.entries[i].id, self.entries[i].fold(m, &look)?)));
        if hint != self.hint {
            for (id, _) in [self.hint, hint].into_iter().flatten() {
                self.stale_with(m, id);
            }
            self.hint = hint;
        }
    }

    fn follow_changes(&mut self, m: &Model) {
        let changes = m.changes();
        match self.seen.and_then(|at| changes.since(at)) {
            Some(list) => {
                let mut from = None;
                let mut touched = Vec::new();
                for change in list {
                    match change {
                        Change::Order { doc, from: at } if doc == self.doc => {
                            from = Some(from.map_or(at, |f: usize| f.min(at)));
                        }
                        Change::Node { doc, id } if doc == self.doc => touched.push(id),
                        _ => {}
                    }
                }
                if let Some(from) = from {
                    self.reorder(m, from);
                }
                touched.dedup();
                for id in touched {
                    if let Some(&i) = self.at.get(&id) {
                        self.refresh(m, i);
                    }
                }
            }
            None => {
                self.reorder(m, 0);
                for i in 0..self.entries.len() {
                    let e = &self.entries[i];
                    if m.node(e.id).is_some_and(|n| n.version != e.version) {
                        self.refresh(m, i);
                    }
                }
            }
        }
        self.seen = Some(changes.now());
    }

    /// Takes the document's children from place `from` on as they are now; an entry that only
    /// moved stays as it was.
    fn reorder(&mut self, m: &Model, from: usize) {
        let from = from.min(self.entries.len());
        let mut old: HashMap<NodeId, Entry> = HashMap::new();
        for e in self.entries.drain(from..) {
            self.at.remove(&e.id);
            self.stale -= usize::from(e.stale);
            if let Some(s) = &mut self.search {
                s.leave(&e);
            }
            old.insert(e.id, e);
        }
        self.asks.truncate(self.asks.partition_point(|&i| i < from));
        self.folds
            .truncate(self.folds.partition_point(|&i| i < from));
        self.moved = self.moved.min(from);

        let guess = match self.nodes {
            0 => GUESS,
            n => (self.total / n).max(1),
        };
        for &id in &m.children(self.doc)[from..] {
            let i = self.entries.len();
            self.at.insert(id, i);
            match old.remove(&id) {
                Some(e) => {
                    self.stale += usize::from(e.stale);
                    if let Some(s) = &mut self.search {
                        s.join(&e);
                    }
                    self.entries.push(e);
                    self.list(m, i);
                }
                None => {
                    let e = Entry::new(id, guess);
                    if let Some(s) = &mut self.search {
                        s.join(&e);
                    }
                    self.entries.push(e);
                    self.refresh(m, i);
                }
            }
        }
        let len = self.entries.len();
        self.below = len;
        if let Some(s) = &mut self.search {
            s.below = len;
        }
    }

    /// Notes in which of the ordered lists entry `i` is.
    fn list(&mut self, m: &Model, i: usize) {
        let e = &self.entries[i];
        let asks = e.shown
            && m.comp_as::<Cell>(e.id)
                .is_some_and(|c| c.role == Role::User);
        let folds = self.look.is_some_and(|l| e.fold(m, &l).is_some());
        set(&mut self.asks, i, asks);
        set(&mut self.folds, i, folds);
    }

    /// Reads node of entry `i` anew: it changed.
    fn refresh(&mut self, m: &Model, i: usize) {
        let e = &mut self.entries[i];
        let Some(node) = m.node(e.id) else {
            return;
        };
        e.version = node.version;
        e.sealed = node.sealed;
        e.input = m.comp_as::<Cell>(e.id).is_none() && node.comp.focusable() && !node.sealed;
        if e.shown == node.hidden {
            e.shown = !node.hidden;
            self.moved = self.moved.min(i);
        }
        self.make_stale(i);
        self.list(m, i);
    }

    /// The height of entry `i` is no longer known. A hidden one needs none.
    fn make_stale(&mut self, i: usize) {
        let e = &mut self.entries[i];
        if let Some(s) = &mut self.search {
            s.leave(e);
            (e.text, e.found) = (None, None);
            s.join(e);
            s.below = s.below.max(i + 1);
        }
        e.lines = None;
        self.stale -= usize::from(e.stale);
        e.stale = e.shown;
        self.stale += usize::from(e.stale);
        self.below = self.below.max(i + 1);
    }

    /// Node `id` is drawn otherwise than before, though it did not change.
    fn stale_with(&mut self, m: &Model, id: NodeId) {
        let entry = match self.at.contains_key(&id) {
            true => Some(id),
            false => m.entry_of(self.doc, id),
        };
        if let Some(&i) = entry.and_then(|e| self.at.get(&e)) {
            self.make_stale(i);
        }
    }

    /// Everything is drawn otherwise from now on (another width, theme or language).
    pub fn restyle(&mut self) {
        for i in 0..self.entries.len() {
            self.make_stale(i);
        }
    }

    /// Finds the entries with a folded cell again.
    fn refold(&mut self, m: &Model) {
        for i in 0..self.entries.len() {
            self.list(m, i);
        }
    }

    /// Gives the entries their lines after heights or the order changed.
    pub(super) fn place(&mut self) {
        let from = std::mem::replace(&mut self.moved, usize::MAX);
        if from > self.entries.len() {
            return;
        }
        let (mut line, mut nth) = match from.checked_sub(1).map(|i| &self.entries[i]) {
            Some(e) if e.shown => (e.end(), e.nth + 1),
            Some(e) => (e.start, e.nth),
            None => (0, 0),
        };
        for e in &mut self.entries[from..] {
            (e.start, e.nth) = (line, nth);
            e.lead = if nth > 0 { self.gap } else { 0 };
            if e.shown {
                line = e.end();
                nth += 1;
            }
        }
        (self.total, self.nodes) = (line, nth);
    }
}

impl Entry {
    fn new(id: NodeId, height: usize) -> Self {
        Entry {
            id,
            version: 0,
            start: 0,
            nth: 0,
            lead: 0,
            height,
            stale: false,
            shown: true,
            sealed: false,
            input: false,
            lines: None,
            own: 0,
            caret: None,
            heads: Box::default(),
            scrolls: Box::default(),
            controls: Box::default(),
            text: None,
            found: None,
        }
    }

    /// The newest folded cell in it.
    fn fold(&self, m: &Model, look: &Look) -> Option<NodeId> {
        fold_in(m, self.id, &look.ctx, true)
    }
}

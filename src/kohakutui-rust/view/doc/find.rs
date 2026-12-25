//! Find in the document: which lines hold the query, counted from the newest up.

use super::measure::Budget;
use super::{Entry, Laid};
use crate::model::Model;

/// A query and how far it was looked for.
#[derive(Debug, Default)]
pub(super) struct Search {
    /// In lower case.
    query: String,
    /// The lines found.
    pub total: usize,
    /// How many entries were not looked through; all of them are before place `below`.
    pub left: usize,
    pub below: usize,
}

impl Search {
    /// Entry `e` is no longer counted.
    pub fn leave(&mut self, e: &Entry) {
        match &e.found {
            Some(found) => self.total -= found.len(),
            None => self.left -= 1,
        }
    }

    pub fn join(&mut self, e: &Entry) {
        match &e.found {
            Some(found) => self.total += found.len(),
            None => self.left += 1,
        }
    }
}

impl Laid {
    /// Looks for `query` from now on (None: find is closed).
    pub(super) fn find(&mut self, query: Option<&str>) {
        let query = query.map(str::to_lowercase);
        if self.search.as_ref().map(|s| &s.query) == query.as_ref() {
            return;
        }
        for e in &mut self.entries {
            e.found = None;
            if query.is_none() {
                e.text = None;
            }
        }
        let len = self.entries.len();
        self.search = query.map(|query| Search { query, total: 0, left: len, below: len });
    }

    /// Looks through what is left, from the newest up, as far as the budget goes.
    pub(super) fn find_on(&mut self, m: &Model, budget: &mut Budget) {
        while let Some(s) = self.search.as_mut().filter(|s| s.left > 0 && s.below > 0) {
            if !budget.left() {
                return;
            }
            s.below -= 1;
            let i = s.below;
            if self.entries[i].found.is_none() {
                self.look_through(m, i);
                budget.spend();
            }
        }
    }

    fn look_through(&mut self, m: &Model, i: usize) {
        if self.entries[i].text.is_none() {
            let kept = self.entries[i].lines.is_some();
            self.ensure(m, i, true);
            let lines = self.entries[i].lines.iter().flatten();
            let text = lines.map(|l| crate::text::plain(l).to_lowercase());
            self.entries[i].text = Some(text.collect());
            if !kept {
                self.let_go(m, i);
            }
        }
        let e = &mut self.entries[i];
        let Some(s) = self.search.as_mut().filter(|_| e.found.is_none()) else {
            return;
        };
        let lines = e.text.iter().flatten().enumerate();
        let found = lines.filter(|(_, l)| !s.query.is_empty() && l.contains(&s.query));
        e.found = Some(found.map(|(at, _)| at).collect());
        s.left -= 1;
        s.total += e.found.as_ref().map_or(0, |f| f.len());
    }

    /// How many lines match, as far as was looked.
    pub(super) fn matches(&self) -> usize {
        self.search.as_ref().map_or(0, |s| s.total)
    }

    /// The match number `n` from the newest up: its entry and the line in it.
    pub(super) fn match_at(&self, n: usize) -> Option<(usize, usize)> {
        let mut before = 0;
        for (i, e) in self.entries.iter().enumerate().rev() {
            let found = e.found.as_deref().unwrap_or_default();
            if n < before + found.len() {
                return Some((i, found[found.len() - 1 - (n - before)]));
            }
            before += found.len();
        }
        None
    }
}

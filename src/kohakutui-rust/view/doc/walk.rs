//! The headers transcript navigation stops on, over the whole document.

use super::Laid;
use crate::model::Model;
use crate::proto::NodeId;

impl Laid {
    /// The entry that header `id` is in, and its line there.
    pub(super) fn head(&mut self, m: &Model, id: NodeId) -> Option<(usize, usize)> {
        let i = self.place_of(m.entry_of(self.doc, id)?)?;
        let at = self.heads(m, i).iter().find(|h| h.1 == id)?.0;
        Some((i, at))
    }

    fn heads(&mut self, m: &Model, i: usize) -> &[(usize, NodeId)] {
        if self.entries[i].shown {
            self.ensure(m, i, false);
            return &self.entries[i].heads;
        }
        &[]
    }

    /// The last header of the document.
    pub fn last_head(&mut self, m: &Model) -> Option<NodeId> {
        (0..self.entries.len())
            .rev()
            .find_map(|i| self.heads(m, i).last().map(|h| h.1))
    }

    fn first_head(&mut self, m: &Model) -> Option<NodeId> {
        (0..self.entries.len()).find_map(|i| self.heads(m, i).first().map(|h| h.1))
    }

    /// The header before `id`, itself at the first one.
    pub fn head_before(&mut self, m: &Model, id: NodeId) -> Option<NodeId> {
        let Some((i, _)) = self.head(m, id) else {
            return self.last_head(m);
        };
        let heads = self.heads(m, i);
        let n = heads.iter().position(|h| h.1 == id).unwrap_or(0);
        if n > 0 {
            return Some(heads[n - 1].1);
        }
        let before = (0..i)
            .rev()
            .find_map(|i| self.heads(m, i).last().map(|h| h.1));
        before.or(Some(id))
    }

    /// The header after `id`, itself at the last one.
    pub fn head_after(&mut self, m: &Model, id: NodeId) -> Option<NodeId> {
        let Some((i, _)) = self.head(m, id) else {
            return self.first_head(m);
        };
        let heads = self.heads(m, i);
        let n = heads.iter().position(|h| h.1 == id).unwrap_or(0);
        if let Some(next) = heads.get(n + 1) {
            return Some(next.1);
        }
        let after = i + 1..self.entries.len();
        let after = after
            .into_iter()
            .find_map(|i| self.heads(m, i).first().map(|h| h.1));
        after.or(Some(id))
    }
}

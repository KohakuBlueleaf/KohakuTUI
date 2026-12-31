//! The regions around the transcript, which are as high as what is in them: the head row, the
//! live rows with what is told over them, and the input. Each is laid out once per frame.

use std::collections::HashMap;
use std::rc::Rc;

use ratatui::text::Line;

use super::manner;
use crate::model::{Model, BOTTOM, HEAD, LIVE, TRANSCRIPT};
use crate::proto::NodeId;
use crate::text::display_width;
use crate::view::about;
use crate::view::doc::View;
use crate::view::inline::{docked_overlay, framed, keep_gap_above};
use crate::view::notices::Notices;
use crate::view::place::{Contents, Leaf};
use crate::view::render::node_lines;
use crate::view::rows::stacked;
use crate::widgets::Ctx;

/// A region laid out at one width.
#[derive(Debug, Default)]
pub(super) struct Region {
    pub lines: Vec<Line<'static>>,
    pub cursor: Option<(u16, u16)>,
    /// Its children: (first line, lines, node).
    pub rows: Vec<(usize, usize, NodeId)>,
    /// Of the live rows, the one in which begins what the docked dialog is about.
    pub told_at: Option<usize>,
    /// The first line is the blank one above the input.
    pub gap: bool,
}

pub(super) struct Fixed<'a> {
    m: &'a Model,
    ctx: &'a Ctx,
    target: Option<NodeId>,
    size: (u16, u16),
    notices: Notices<'a>,
    /// The area that notices are told in.
    pub host: Option<NodeId>,
    pub expand_all: bool,
    /// The views, for areas as high as their content.
    pub views: HashMap<NodeId, View>,
    done: HashMap<(NodeId, u16, bool), Rc<Region>>,
}

impl<'a> Fixed<'a> {
    pub fn new(
        m: &'a Model,
        ctx: &'a Ctx,
        target: Option<NodeId>,
        size: (u16, u16),
        notices: Notices<'a>,
        host: Option<NodeId>,
    ) -> Self {
        let (views, done) = Default::default();
        Fixed { m, ctx, target, size, notices, host, expand_all: false, views, done }
    }

    /// The region `id` at `width`; `under_line`: a line is right above it.
    pub fn get(&mut self, id: NodeId, width: u16, under_line: bool) -> Rc<Region> {
        if let Some(done) = self.done.get(&(id, width, under_line)) {
            return done.clone();
        }
        let made = Rc::new(match id {
            HEAD => self.head(width),
            LIVE => self.live_rows(width),
            _ => self.bottom(width, under_line),
        });
        self.done.insert((id, width, under_line), made.clone());
        made
    }

    /// At most three rows across the top.
    fn head(&self, width: u16) -> Region {
        let got = stacked(self.m, HEAD, width, self.ctx, self.target);
        let mut lines = got.lines;
        lines.truncate(3.min(usize::from(self.size.1) / 4));
        Region { lines, rows: got.rows, ..Region::default() }
    }

    fn live_rows(&self, width: u16) -> Region {
        let (mut lines, told_at) = about::live(self.m, width, self.ctx);
        lines.truncate(usize::from(self.size.1 / 3));
        Region { lines, told_at, ..Region::default() }
    }

    fn bottom(&mut self, width: u16, under_line: bool) -> Region {
        // a docked overlay replaces the bottom region, framed, and may take two thirds of the
        // screen
        let docked = docked_overlay(self.m);
        let rows = usize::from(self.size.1);
        let (mut out, cap) = match docked {
            Some(top) => {
                let cap = rows * 2 / 3;
                let ctx = &self.ctx.within(cap.saturating_sub(3));
                let (lines, cursor) = framed(self.m, top, width, ctx, self.target == Some(top));
                (Region { lines, cursor, ..Region::default() }, cap)
            }
            None => {
                let got = stacked(self.m, BOTTOM, width, self.ctx, self.target);
                let (lines, cursor) = (got.lines, got.cursor);
                (Region { lines, cursor, rows: got.rows, ..Region::default() }, rows / 2)
            }
        };
        // the row above the input is kept for the live rows, so a spinner coming and going does
        // not move the transcript: with nothing live it is the blank gap above the input
        if !under_line && self.get(LIVE, width, false).lines.is_empty() {
            keep_gap_above(&mut out.lines, &mut out.cursor);
            out.gap = !out.lines.is_empty();
        }
        out.lines.truncate(cap);
        // a caret cut off with its rows is not shown
        let last = out.lines.len();
        out.cursor = out.cursor.filter(|(r, _)| usize::from(*r) < last);
        out
    }

    /// What is told at `width`.
    pub fn told(&self, width: u16) -> Vec<Line<'static>> {
        let cap = usize::from(self.size.1 / 3);
        self.notices.lines(self.m, width, self.ctx, cap)
    }

    /// The live rows in `rows` of them, under what there is to tell.
    pub fn live(&mut self, width: u16, rows: u16) -> Vec<Line<'static>> {
        let live = self.get(LIVE, width, false);
        let own = live.lines.len().min(usize::from(rows));
        let mut lines = Vec::new();
        if self.host == Some(LIVE) {
            lines = self.told(width);
            lines.truncate(usize::from(rows) - own);
        }
        lines.extend(live.lines.iter().take(own).cloned());
        lines
    }
}

impl Contents for Fixed<'_> {
    fn rows(&mut self, leaf: &Leaf, columns: u16, under_line: bool) -> u16 {
        let rows = match leaf.id {
            HEAD | BOTTOM => self.get(leaf.id, columns, under_line).lines.len(),
            LIVE => {
                let told = match self.host {
                    Some(LIVE) => self.told(columns).len(),
                    _ => 0,
                };
                self.get(LIVE, columns, false).lines.len() + told
            }
            id => {
                let doc = self.m.shown_in(id);
                let view = self.views.entry(doc).or_insert_with(|| View::new(doc));
                let manner = manner(self.m, leaf);
                let told = match self.host {
                    Some(TRANSCRIPT) if id == TRANSCRIPT => {
                        let cap = usize::from(self.size.1 / 3);
                        self.notices.lines(self.m, columns, self.ctx, cap).len()
                    }
                    _ => 0,
                };
                let all = view
                    .laid
                    .height(self.m, manner, columns, self.expand_all, self.ctx);
                all + told
            }
        };
        rows.min(usize::from(u16::MAX)) as u16
    }

    fn columns(&mut self, leaf: &Leaf, most: u16) -> u16 {
        let m = self.m;
        let widest = |lines: Vec<Line<'static>>| {
            let width = |l: &Line| {
                l.spans
                    .iter()
                    .map(|s| display_width(&s.content))
                    .sum::<usize>()
            };
            lines.iter().map(width).max().unwrap_or(0)
        };
        let doc = m.shown_in(leaf.id);
        let kids = m.shown(doc).map(|id| {
            let mut sink = None;
            widest(node_lines(m, id, most, self.ctx, None, &mut sink))
        });
        kids.max().unwrap_or(0).min(usize::from(most)) as u16
    }
}

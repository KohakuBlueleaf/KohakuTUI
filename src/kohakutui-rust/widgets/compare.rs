//! Where the entries of a list stand that are weighed against each other (`picker` with
//! `compare`): as many of them in sight at once as the room allows. Short of columns an entry
//! goes on below its row; short of rows they stand side by side if all of them are whole so, else
//! in the rows around the chosen one.

use ratatui::style::Style;
use unicode_segmentation::UnicodeSegmentation;

use crate::text::{display_width, plain, wrap_text};

/// Columns between two entries side by side.
const GAP: usize = 3;
/// Columns a detail below its label is indented by, and the most lines it takes.
const INDENT: usize = 4;
const MOST_LINES: usize = 8;

/// An entry: the columns of its marks, its label and its detail.
#[derive(Debug, Clone)]
pub(super) struct Entry {
    pub lead: usize,
    pub label: String,
    pub detail: String,
}

/// What stands in one place of the list: an entry, or a line that goes on with its detail.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Part {
    Entry { label: String, detail: String },
    Line(String),
}

/// `part` of entry `at`, in `row` from column `from` up to `to`.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Spot {
    pub at: usize,
    pub row: usize,
    pub from: usize,
    pub to: usize,
    pub part: Part,
}

#[derive(Debug, Default)]
pub(super) struct Laid {
    pub spots: Vec<Spot>,
    pub rows: usize,
    /// The first entry in sight and the one after the last.
    pub shown: (usize, usize),
    pub side_by_side: bool,
}

/// `text` in at most `width` columns of the terminal, with its beginning and its end.
pub(super) fn cut_middle(text: &str, width: usize) -> String {
    if display_width(text) <= width {
        return text.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    let room = width - 1;
    let signs: Vec<&str> = text.graphemes(true).collect();
    let (mut head, mut used) = (0, 0);
    while head < signs.len() && used + display_width(signs[head]) <= room.div_ceil(2) {
        used += display_width(signs[head]);
        head += 1;
    }
    let mut tail = signs.len();
    while tail > head && used + display_width(signs[tail - 1]) <= room {
        tail -= 1;
        used += display_width(signs[tail]);
    }
    let (begin, end) = (signs[..head].concat(), signs[tail..].concat());
    format!("{}…{}", begin.trim_end(), end.trim_start())
}

fn wrapped(text: &str, width: usize) -> Vec<String> {
    let lines = wrap_text(text, Style::default(), width.max(1));
    let mut lines: Vec<String> = lines
        .iter()
        .map(|l| plain(l).trim_end().to_owned())
        .collect();
    if lines.len() > MOST_LINES {
        lines.truncate(MOST_LINES);
        lines[MOST_LINES - 1].push_str(" …");
    }
    lines
}

/// The columns of an entry in one row.
fn columns(e: &Entry) -> usize {
    let detail = display_width(&e.detail);
    e.lead + display_width(&e.label) + if detail > 0 { detail + 2 } else { 0 }
}

/// An entry in one row, its detail cut where it has no room.
fn in_a_row(e: &Entry, width: usize) -> Part {
    let label = cut_middle(&e.label, width.saturating_sub(e.lead));
    let used = e.lead + display_width(&label) + 2;
    let detail = match e.detail.is_empty() || used + 1 > width {
        true => String::new(),
        false => cut_middle(&e.detail.replace('\n', " "), width - used),
    };
    Part::Entry { label, detail }
}

/// Entry `at` from the first row on, whole: its detail goes on under its beginning, or below a
/// label that leaves it little room.
fn whole(at: usize, e: &Entry, width: usize) -> Vec<Spot> {
    let label = cut_middle(&e.label, width.saturating_sub(e.lead));
    let beside = e.lead + display_width(&label) + 2;
    let fits = columns(e) <= width && !e.detail.contains('\n');
    let (mut lines, from) = match (e.detail.is_empty(), fits) {
        (true, _) => (Vec::new(), 0),
        (_, true) => (vec![e.detail.clone()], beside),
        _ if beside * 3 <= width => (wrapped(&e.detail, width - beside), beside),
        _ => (wrapped(&e.detail, width.saturating_sub(INDENT)), INDENT),
    };
    let detail = match from == beside && !lines.is_empty() {
        true => lines.remove(0),
        false => String::new(),
    };
    let first = Spot { at, row: 0, from: 0, to: width, part: Part::Entry { label, detail } };
    let more = lines.into_iter().enumerate().map(|(n, line)| Spot {
        at,
        row: n + 1,
        from,
        to: width,
        part: Part::Line(line),
    });
    std::iter::once(first).chain(more).collect()
}

/// One below the other, as `blocks` of rows that begin with entry `first`.
fn below(first: usize, blocks: Vec<Vec<Spot>>) -> Laid {
    let mut out = Laid { shown: (first, first + blocks.len()), ..Laid::default() };
    for block in blocks {
        let rows = block.len();
        let moved = block
            .into_iter()
            .map(|s| Spot { row: s.row + out.rows, ..s });
        out.spots.extend(moved);
        out.rows += rows;
    }
    out
}

/// One below the other, each of them whole.
pub(super) fn stacked(entries: &[Entry], width: usize) -> Laid {
    let blocks = entries
        .iter()
        .enumerate()
        .map(|(at, e)| whole(at, e, width));
    below(0, blocks.collect())
}

/// Side by side in at most `room` rows; None unless every entry is whole that way.
pub(super) fn side_by_side(entries: &[Entry], width: usize, room: usize) -> Option<Laid> {
    let mut out =
        Laid { shown: (0, entries.len()), side_by_side: true, rows: 1, ..Laid::default() };
    let mut from = 0;
    for (at, e) in entries.iter().enumerate() {
        let own = columns(e);
        if own > width || e.detail.contains('\n') {
            return None;
        }
        if from > 0 && from + own > width {
            (from, out.rows) = (0, out.rows + 1);
        }
        let part = Part::Entry { label: e.label.clone(), detail: e.detail.clone() };
        let row = out.rows - 1;
        out.spots.push(Spot { at, row, from, to: from + own, part });
        from += own + GAP;
    }
    Some(out).filter(|o| o.rows <= room)
}

/// The `selected` entry and those around it, at most `most`, in `room` rows: it is whole if
/// another one is in sight all the same, the others take a row each. Rows that are left go to
/// entries that are cut.
pub(super) fn around(
    entries: &[Entry],
    selected: usize,
    width: usize,
    room: usize,
    most: usize,
) -> Laid {
    let room = room.max(1);
    let one = |at: usize| {
        let part = in_a_row(&entries[at], width);
        vec![Spot { at, row: 0, from: 0, to: width, part }]
    };
    let chosen = whole(selected, &entries[selected], width);
    let chosen = if chosen.len() < room {
        chosen
    } else {
        one(selected)
    };

    let mut left = room - chosen.len();
    let above = selected.min(left).min(most.max(1) - 1);
    left -= above;
    let after = entries.len() - selected - 1;
    let after = after.min(left).min(most.max(1) - 1 - above);
    left -= after;
    let first = selected - above;
    let blocks = (first..=selected + after).map(|at| {
        if at == selected {
            return chosen.clone();
        }
        let all = whole(at, &entries[at], width);
        if all.len() - 1 > left {
            return one(at);
        }
        left -= all.len() - 1;
        all
    });
    let mut out = below(first, blocks.collect());
    // moving on does not change the height
    out.rows = room;
    out
}

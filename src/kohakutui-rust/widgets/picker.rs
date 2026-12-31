//! `picker`: a filterable list. Typing filters by fuzzy subsequence; enter or a click selects;
//! the wheel moves the selection. With `back`, ← at the start of the filter closes it with
//! reason `back` (one level up in a stack of dialogs).
//!
//! Items may carry a `group` (a section header, also matched by the filter as `group/label`),
//! `current` (marked ✓; the list opens on it), `available: false` (dimmed) and `choices`: option
//! groups `[[name, [options]], …]` with the initially `chosen` `{name: option}`. On a row with
//! choices selecting it emits `{"value": …, "choices": {name: option}}`.
//!
//! A `detail` stands beside its label, cut where the row ends. The highlighted item shows one
//! that does not fit in full, wrapped below its row; the list keeps the room for the longest,
//! so moving through it does not change the height. What the highlighted one leaves of that room
//! goes to the first others that are cut.
//!
//! `words` of an item find it too without being shown, each of the typed words anywhere in them.
//! An item with `more` (a word for the hint) answers `{"value": …, "more": true}` to →.
//!
//! A blank `placeholder` is for a list too short to filter: the filter's row is there only once
//! something is typed.
//!
//! With `multi`, rows carry ☐/☑: space ticks the highlighted one, enter answers every ticked
//! value in item order (the highlighted one when none is ticked); an item may start `checked`.
//!
//! Keys work on one focused area at a time: **sections** (the sidebar), the **list**, and the
//! highlighted item's **options**. ←/→ (or tab / shift+tab) move the focus across them, ↑↓
//! always act on the focused one (section, item, option value), enter selects from anywhere and
//! typing filters (focus goes to the list). The focused area is highlighted and the hint names
//! only its keys.
//!
//! With `sidebar`, groups become a category column on the left (a tab row when narrow): each
//! category lists only its items (`section` opens on a named one), and while filtering the column counts matches per category
//! and the list moves to one that has any. The body keeps a
//! fixed height so switching categories does not make the dialog jump.
//!
//! With `compare` the entries are choices to weigh against each other, and as many of them are in
//! sight as can be (`compare.rs`); what is cut keeps its beginning and its end. A list with
//! groups, `choices`, `more` or `back` is drawn as without it.
//!
//! `dock: "input"` asks the
//! view to draw the dialog where the input box is instead of over the content.

use std::any::Any;

use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use super::compare::{self, Laid, Part};
use super::editor::TextEditor;
use super::props::{upd_bool, upd_opt_str, upd_str, upd_usize};
use super::text::truncate;
use super::{Component, Ctx, Emit, Input, Mouse, MouseAct, WidgetError};
use crate::proto::value::{display, get, map, str_of};
use crate::proto::Value;
use crate::text::words::{fill, word};
use crate::text::{display_width, theme, wrap_text};

#[derive(Debug, Clone)]
struct Item {
    label: String,
    value: Value,
    detail: Option<String>,
    group: Option<String>,
    current: bool,
    available: bool,
    /// Option groups in display order, each with its options.
    choices: Vec<(String, Vec<String>)>,
    /// The chosen option per group (missing: the group's first option).
    chosen: Vec<String>,
    /// Which group ←/→ change.
    active: usize,
    /// Ticked in a `multi` picker.
    checked: bool,
    /// Finds the item too, in lower case; not shown.
    words: String,
    /// What → offers for it, as the hint calls it.
    more: Option<String>,
}

impl Item {
    /// How well `query` finds it, better first; a hit in `words` comes after every other.
    fn score(&self, query: &str) -> Option<(bool, i64)> {
        if let Some(score) = fuzzy_score(query, &self.haystack()) {
            return Some((true, score));
        }
        let query = query.to_lowercase();
        let found = query.split_whitespace().all(|w| self.words.contains(w));
        (found && !self.words.is_empty()).then_some((false, 0))
    }

    fn haystack(&self) -> String {
        match &self.group {
            Some(g) => format!("{g}/{}", self.label),
            None => self.label.clone(),
        }
    }

    fn cycle(&mut self, delta: isize) {
        let Some((_, options)) = self.choices.get(self.active) else {
            return;
        };
        if options.is_empty() {
            return;
        }
        let at = options
            .iter()
            .position(|o| *o == self.chosen[self.active])
            .unwrap_or(0);
        let next = (at as isize + delta).rem_euclid(options.len() as isize) as usize;
        self.chosen[self.active] = options[next].clone();
    }

    fn select_value(&self) -> Value {
        if self.choices.is_empty() {
            return self.value.clone();
        }
        let chosen = self
            .choices
            .iter()
            .zip(&self.chosen)
            .map(|((name, _), opt)| (Value::from(name.as_str()), Value::from(opt.as_str())))
            .collect();
        Value::Map(vec![
            ("value".into(), self.value.clone()),
            ("choices".into(), Value::Map(chosen)),
        ])
    }
}

/// One visible row: a group header, an item, or a line of an item's unfolded detail.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Row {
    Header(usize),
    Item(usize),
    Detail(usize, usize),
}

#[derive(Debug)]
pub struct Picker {
    title: String,
    placeholder: Option<String>,
    items: Vec<Item>,
    filter: TextEditor,
    /// Highlighted position in `view()`.
    selected: usize,
    max_visible: usize,
    /// The entries there was room for when it was drawn last.
    fits: std::cell::Cell<usize>,
    back: bool,
    /// What the hint says esc does, instead of "cancel".
    esc: Option<String>,
    /// Report what is typed as `change` `{"filter": text}`.
    report_filter: bool,
    sidebar: bool,
    dock: bool,
    /// Current category (index into `categories()`) when the sidebar is on.
    cat: usize,
    zone: Zone,
    /// Several items can be ticked (space); enter answers all ticked values.
    multi: bool,
    /// As many entries in sight at once as can be.
    compare: bool,
    /// The rows there were when it was drawn last, and whether entries stood side by side.
    room: std::cell::Cell<usize>,
    side_by_side: std::cell::Cell<bool>,
    /// The width it was drawn at last, and what stood where: a click is for what was seen.
    seen: std::cell::RefCell<(usize, Vec<Seen>)>,
}

/// An entry on the screen: its row, its columns, its index and its value.
#[derive(Debug, Clone)]
struct Seen {
    row: usize,
    from: usize,
    to: usize,
    item: usize,
    value: Value,
}

/// The area the keys act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Zone {
    Sections,
    #[default]
    List,
    Options,
}

impl Default for Picker {
    fn default() -> Self {
        Picker {
            title: String::new(),
            placeholder: None,
            items: Vec::new(),
            filter: TextEditor::default(),
            selected: 0,
            max_visible: 10,
            fits: std::cell::Cell::new(usize::MAX),
            back: false,
            esc: None,
            report_filter: false,
            sidebar: false,
            dock: false,
            cat: 0,
            zone: Zone::List,
            multi: false,
            compare: false,
            room: std::cell::Cell::new(usize::MAX),
            side_by_side: std::cell::Cell::new(false),
            seen: Default::default(),
        }
    }
}

/// Narrower than this, the category column becomes a tab row.
const SIDEBAR_MIN_WIDTH: usize = 50;

/// Columns an unfolded detail is indented by, and the most lines it takes.
const DETAIL_INDENT: usize = 4;
const DETAIL_LINES: usize = 8;

/// Fuzzy score of `query` against `label`: None when it is not a subsequence; higher is better.
pub fn fuzzy_score(query: &str, label: &str) -> Option<i64> {
    if query.is_empty() {
        return Some(0);
    }
    let label: Vec<char> = label.to_lowercase().chars().collect();
    let mut score = 0i64;
    let mut pos = 0usize;
    let mut prev: Option<usize> = None;
    for q in query.to_lowercase().chars() {
        let found = (pos..label.len()).find(|&i| label[i] == q)?;
        score += 10;
        if prev.is_some_and(|p| p + 1 == found) {
            score += 15;
        }
        if found == 0 || !label[found - 1].is_alphanumeric() {
            score += 8;
        }
        score -= (found - pos) as i64;
        prev = Some(found);
        pos = found + 1;
    }
    Some(score)
}

fn category_of(item: &Item) -> &str {
    item.group.as_deref().unwrap_or("other")
}

impl Picker {
    /// Whether the row of the filter is drawn.
    fn filter_shown(&self) -> bool {
        let blank = self
            .placeholder
            .as_ref()
            .is_some_and(|p| p.trim().is_empty());
        !blank || !self.filter.is_empty()
    }

    /// Indices of matching items, best first.
    fn filtered(&self) -> Vec<usize> {
        let q = self.filter.text();
        let mut scored: Vec<((bool, i64), usize)> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| it.score(q).map(|s| (s, i)))
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        scored.into_iter().map(|(_, i)| i).collect()
    }

    /// Categories in the order their first item appears.
    fn categories(&self) -> Vec<String> {
        let mut cats: Vec<String> = Vec::new();
        for item in &self.items {
            let c = category_of(item);
            if !cats.iter().any(|x| x == c) {
                cats.push(c.to_owned());
            }
        }
        cats
    }

    fn sidebar_on(&self) -> bool {
        self.sidebar && self.categories().len() > 1
    }

    /// The listed items: the matches, within the current category when the sidebar is on.
    fn view(&self) -> Vec<usize> {
        let matches = self.filtered();
        if !self.sidebar_on() {
            return matches;
        }
        let cats = self.categories();
        let Some(cat) = cats.get(self.cat) else {
            return matches;
        };
        matches
            .into_iter()
            .filter(|&i| category_of(&self.items[i]) == cat)
            .collect()
    }

    /// After the filter changed: back to the top, where there are matches.
    fn refiltered(&mut self, out: &mut Vec<Emit>) {
        if self.report_filter {
            out.push(Emit::Change(map(vec![("filter", self.filter.text().into())])));
        }
        self.selected = 0;
        self.follow_matches();
    }

    /// To a category with matches if this one has none.
    fn follow_matches(&mut self) {
        if self.sidebar_on() && self.view().is_empty() {
            if let Some(&first) = self.filtered().first() {
                let cat = category_of(&self.items[first]).to_owned();
                self.cat = self
                    .categories()
                    .iter()
                    .position(|c| *c == cat)
                    .unwrap_or(0);
            }
        }
    }

    /// The category and the value of the highlighted item while something is typed.
    fn place_in_filter(&self) -> Option<(String, Option<Value>)> {
        if self.filter.is_empty() {
            return None;
        }
        let category = self.categories().get(self.cat).cloned().unwrap_or_default();
        let at = self.view().get(self.selected).copied();
        Some((category, at.map(|i| self.items[i].value.clone())))
    }

    /// Back to that place among new items, or to the first one that is found.
    fn stay_at(&mut self, category: &str, value: Option<&Value>) {
        let cats = self.categories();
        self.cat = cats.iter().position(|c| c == category).unwrap_or(0);
        self.follow_matches();
        let view = self.view();
        self.selected = view
            .iter()
            .position(|&i| Some(&self.items[i].value) == value)
            .unwrap_or(0);
    }

    fn switch_category(&mut self, delta: isize) {
        let n = self.categories().len() as isize;
        if n == 0 {
            return;
        }
        self.cat = (self.cat as isize + delta).rem_euclid(n) as usize;
        self.selected = self
            .view()
            .iter()
            .position(|&i| self.items[i].current)
            .unwrap_or(0);
    }

    fn emit_selected(&self, out: &mut Vec<Emit>) {
        let Some(&i) = self.view().get(self.selected) else {
            return;
        };
        if !self.multi {
            out.push(Emit::Select { index: i as u32, value: self.items[i].select_value() });
            return;
        }
        // every ticked value in item order; with none ticked, the highlighted one
        let mut values: Vec<Value> = self
            .items
            .iter()
            .filter(|it| it.checked)
            .map(Item::select_value)
            .collect();
        if values.is_empty() {
            values.push(self.items[i].select_value());
        }
        out.push(Emit::Select { index: i as u32, value: Value::Array(values) });
    }

    /// What → offers for the highlighted item while the list has the keys.
    fn more(&self) -> Option<&str> {
        let i = *self.view().get(self.selected)?;
        let more = self.items[i].more.as_deref();
        more.filter(|_| self.zone == Zone::List)
    }

    /// The highlighted item, if any.
    fn highlighted_mut(&mut self) -> Option<&mut Item> {
        let i = *self.view().get(self.selected)?;
        self.items.get_mut(i)
    }

    /// The items of the window whose detail is unfolded: the highlighted one, and of those that
    /// are cut the first ones with room in what it leaves of the rows kept for it.
    fn opened(&self, view: &[usize], width: usize) -> Vec<usize> {
        let (start, end) = self.window(view.len());
        let shown = &view[start..end];
        let kept = match self.sidebar_on() {
            true => self.detail_height(0..self.items.len(), width),
            false => self.detail_height(shown.iter().copied(), width),
        };
        let chosen = view.get(self.selected).copied();
        let own = chosen.map_or(0, |i| self.unfolded(i, width).len());
        let mut left = kept.saturating_sub(own);
        let mut out: Vec<usize> = chosen.into_iter().collect();
        for &i in shown.iter().filter(|i| Some(**i) != chosen) {
            let rows = self.unfolded(i, width).len();
            if rows > 0 && rows <= left {
                left -= rows;
                out.push(i);
            }
        }
        out
    }

    /// Rows of the visible window: without a sidebar a header before each run of one group,
    /// and the details that are unfolded, each under its item.
    fn rows(&self, view: &[usize], opened: &[usize], width: usize) -> Vec<Row> {
        let (start, end) = self.window(view.len());
        let headers = !self.sidebar_on();
        let mut rows = Vec::new();
        let mut prev: Option<&Option<String>> = None;
        for &i in &view[start..end] {
            let group = &self.items[i].group;
            if headers && group.is_some() && prev != Some(group) {
                rows.push(Row::Header(i));
            }
            prev = Some(group);
            rows.push(Row::Item(i));
            if opened.contains(&i) {
                let lines = self.unfolded(i, width).len();
                rows.extend((0..lines).map(|n| Row::Detail(i, n)));
            }
        }
        rows
    }

    /// Columns left for the detail in the row of item `i`, 0 when it has no place there.
    fn detail_room(&self, i: usize, width: usize) -> usize {
        let item = &self.items[i];
        let before = if self.multi { 4 } else { 2 };
        let mut used = before + display_width(&item.label);
        for ((name, _), opt) in item.choices.iter().zip(&item.chosen) {
            used += display_width(name) + display_width(opt) + 5;
        }
        let room = width.saturating_sub(used + 2);
        if room > 3 {
            room
        } else {
            0
        }
    }

    /// The detail of item `i` wrapped to go below its row; empty when it fits beside the label.
    fn unfolded(&self, i: usize, width: usize) -> Vec<String> {
        let Some(detail) = self.items[i].detail.as_deref().map(str::trim_end) else {
            return Vec::new();
        };
        let fits = !detail.contains('\n') && display_width(detail) <= self.detail_room(i, width);
        if detail.is_empty() || fits {
            return Vec::new();
        }
        let room = width.saturating_sub(DETAIL_INDENT).max(1);
        let mut lines: Vec<String> = wrap_text(detail, theme::muted(), room)
            .iter()
            .map(crate::text::plain)
            .collect();
        if lines.len() > DETAIL_LINES {
            lines.truncate(DETAIL_LINES);
            let last = format!("{} …", lines[DETAIL_LINES - 1].trim_end());
            lines[DETAIL_LINES - 1] = truncate(&last, room);
        }
        lines
    }

    /// The most lines a detail of `items` unfolds to.
    fn detail_height(&self, items: impl Iterator<Item = usize>, width: usize) -> usize {
        items
            .map(|i| self.unfolded(i, width).len())
            .max()
            .unwrap_or(0)
    }

    /// Rows of the body beside the sidebar: the same for every category.
    fn sidebar_height(&self, list_width: usize) -> usize {
        self.visible() + self.detail_height(0..self.items.len(), list_width)
    }

    /// Width of the list itself, beside the sidebar when there is one.
    fn list_width(&self, width: usize) -> usize {
        match self.sidebar_width(width) {
            0 => width,
            side => width.saturating_sub(side + 2),
        }
    }

    fn render_item(&self, i: usize, selected: bool, open: bool, width: usize) -> Line<'static> {
        let item = &self.items[i];
        // the list's highlight is strong only while the list (or its options) has the keys
        let focused = selected && self.zone != Zone::Sections;
        let marker = match (selected, focused, item.current) {
            (true, true, _) => Span::styled("› ", theme::accent()),
            (true, false, _) => Span::styled("› ", theme::faint()),
            (false, _, true) => Span::styled("✓ ", theme::ok()),
            _ => Span::raw("  "),
        };
        let style = match (selected, item.available) {
            (_, false) => theme::faint(),
            (true, true) if focused && self.zone == Zone::List => {
                theme::accent().add_modifier(Modifier::BOLD)
            }
            (true, true) => theme::bold(),
            _ => Default::default(),
        };
        let mut spans = vec![marker];
        let mut used = 2;
        if self.multi {
            let (mark, tone) = if item.checked {
                ("☑ ", theme::ok())
            } else {
                ("☐ ", theme::muted())
            };
            spans.push(Span::styled(mark, tone));
            used += 2;
        }
        let label = truncate(&item.label, width.saturating_sub(used));
        used += display_width(&label);
        spans.push(Span::styled(label, style));

        for (g, ((name, _), opt)) in item.choices.iter().zip(&item.chosen).enumerate() {
            let chip = format!("  [{name}={opt}]");
            if used + display_width(&chip) > width {
                spans.push(Span::styled(" …", theme::faint()));
                return Line::from(spans);
            }
            used += display_width(&chip);
            let chip_style = match (selected, self.zone, g == item.active) {
                (true, Zone::Options, true) => theme::selection().add_modifier(Modifier::BOLD),
                (true, _, _) => theme::muted(),
                _ => theme::faint(),
            };
            spans.push(Span::styled(chip, chip_style));
        }
        if let Some(detail) = &item.detail {
            let room = width.saturating_sub(used + 2);
            if room > 3 && !(open && !self.unfolded(i, width).is_empty()) {
                spans.push(Span::styled(format!("  {}", truncate(detail, room)), theme::muted()));
            }
        }
        if !item.available && used + 14 <= width {
            spans.push(Span::styled(format!("  {}", word("unavailable")), theme::warn()));
        }
        Line::from(spans)
    }

    /// The title, and the row of the filter.
    fn top(&self, width: usize) -> Vec<Line<'static>> {
        let mut out = Vec::new();
        if !self.title.is_empty() {
            out.push(Line::from(Span::styled(self.title.clone(), theme::bold())));
        }

        if self.filter_shown() {
            let room = width.saturating_sub(2);
            let text = if self.filter.is_empty() {
                let ph = self.placeholder.clone();
                let ph = ph.unwrap_or_else(|| word("type to filter"));
                Span::styled(truncate(&ph, room), theme::muted())
            } else {
                Span::raw(truncate(self.filter.text(), room))
            };
            out.push(Line::from(vec![Span::styled("› ", theme::accent()), text]));
        }
        out
    }

    /// Its rows, with as many entries as `visible` says.
    fn drawn(&self, width: usize) -> Vec<Line<'static>> {
        let mut out = self.top(width);
        let view = self.view();
        let (start, end) = self.window(view.len());

        // the focused area is tinted; inside it the selected row is a selection bar
        let list_focused = matches!(self.zone, Zone::List | Zone::Options);
        let list_w = self.list_width(width);
        let opened = self.opened(&view, list_w);
        let item_row = |i: usize, selected: bool, w: usize| -> Line<'static> {
            let line = self.render_item(i, selected, opened.contains(&i), w);
            match (selected, self.zone, list_focused) {
                (true, Zone::List, _) => filled(line, w, theme::selection_bg()),
                (_, _, true) => filled(line, w, theme::inked(theme::focus_area())),
                _ => line,
            }
        };
        let detail_row = |line: String, w: usize| -> Line<'static> {
            let text = format!("{}{line}", " ".repeat(DETAIL_INDENT));
            let line = Line::from(Span::styled(text, theme::muted()));
            match list_focused {
                true => filled(line, w, theme::inked(theme::focus_area())),
                false => line,
            }
        };
        let line_of = |i: usize, n: usize| self.unfolded(i, list_w).swap_remove(n);

        if self.sidebar_on() {
            let side = self.sidebar_width(width);
            if side == 0 {
                out.push(self.tab_row(width));
            }
            let right_w = list_w;
            let mut right: Vec<Line<'static>> = self
                .rows(&view, &opened, right_w)
                .into_iter()
                .map(|row| match row {
                    Row::Detail(i, n) => detail_row(line_of(i, n), right_w),
                    Row::Header(i) | Row::Item(i) => {
                        item_row(i, view.get(self.selected) == Some(&i), right_w)
                    }
                })
                .collect();
            if view.is_empty() {
                right.push(Line::from(Span::styled(
                    format!("  {}", word("no matches")),
                    theme::muted(),
                )));
            }
            let cats = self.category_cells(side);
            // the column scrolls to keep the current category in sight
            let height = self.sidebar_height(right_w);
            let cat_start = self
                .cat
                .saturating_sub(height - 1)
                .min(cats.len().saturating_sub(height));
            let side_tint = if self.zone == Zone::Sections {
                theme::focus_area()
            } else {
                Default::default()
            };
            let right_tint = if list_focused {
                theme::focus_area()
            } else {
                Default::default()
            };
            for r in 0..height {
                let mut spans = Vec::new();
                if side > 0 {
                    let cell = cats.get(cat_start + r).cloned().unwrap_or_default();
                    spans.extend(filled(cell, side, side_tint).spans);
                    spans.push(Span::styled("│ ", theme::faint()));
                }
                // rows past the list keep the area's tint so the whole column reads as one
                let line = right.get(r).cloned().unwrap_or_default();
                spans.extend(filled(line, right_w, right_tint).spans);
                out.push(Line::from(spans));
            }
            out.push(self.hint(end - start, view.len(), width));
            return out;
        }

        if view.is_empty() {
            out.push(Line::from(Span::styled(format!("  {}", word("no matches")), theme::muted())));
        }
        if start > 0 {
            out.push(Line::from(Span::styled(
                format!("  {}", fill("↑ {n} more", &[("n", &start)])),
                theme::faint(),
            )));
        }
        for row in self.rows(&view, &opened, width) {
            match row {
                Row::Header(i) => {
                    let name = self.items[i].group.clone().unwrap_or_default();
                    out.push(Line::from(Span::styled(
                        truncate(&name, width),
                        theme::tone("agent").add_modifier(Modifier::BOLD),
                    )));
                }
                Row::Item(i) => {
                    let selected = view.get(self.selected) == Some(&i);
                    out.push(item_row(i, selected, width));
                }
                Row::Detail(i, n) => out.push(detail_row(line_of(i, n), width)),
            }
        }
        let height = self.detail_height(view[start..end].iter().copied(), width);
        let used: usize = opened.iter().map(|&i| self.unfolded(i, width).len()).sum();
        let spare = height.saturating_sub(used);
        out.extend((0..spare).map(|_| detail_row(String::new(), width)));
        out.push(self.hint(end - start, view.len(), width));
        out
    }

    /// The rows above the entries.
    fn head(&self) -> usize {
        usize::from(!self.title.is_empty()) + usize::from(self.filter_shown())
    }

    /// Where the entries stand to be compared in `rows` of `width`; None: one in each row, as
    /// in every other list.
    fn compared(&self, width: usize, rows: usize) -> Option<Laid> {
        let view = self.view();
        let plain = |i: &usize| {
            let item = &self.items[*i];
            item.choices.is_empty() && item.group.is_none() && item.more.is_none()
        };
        let listed = !self.back && !self.sidebar_on() && !view.is_empty();
        if !self.compare || !listed || !view.iter().all(plain) {
            return None;
        }
        let entry = |&i: &usize| compare::Entry {
            lead: if self.multi { 4 } else { 2 },
            label: self.items[i].label.clone(),
            detail: self.items[i]
                .detail
                .as_deref()
                .unwrap_or_default()
                .trim_end()
                .to_owned(),
        };
        let entries: Vec<compare::Entry> = view.iter().map(entry).collect();
        // the hint takes the last row
        let room = rows.saturating_sub(self.head() + 1);
        if entries.len() <= self.max_visible {
            let whole = compare::stacked(&entries, width);
            if whole.rows <= room {
                return Some(whole).filter(|w| w.rows > entries.len());
            }
        }
        self.fits.set(usize::MAX);
        if entries.len() > self.max_visible && self.drawn(width).len() <= rows {
            return None;
        }
        let around = || {
            let selected = self.selected.min(entries.len() - 1);
            compare::around(&entries, selected, width, room, self.max_visible)
        };
        Some(compare::side_by_side(&entries, width, room).unwrap_or_else(around))
    }

    /// What stands where at `width`; `laid`: to be compared.
    fn places(&self, laid: Option<&Laid>, width: usize) -> Vec<Seen> {
        let view = self.view();
        let head = self.head();
        let seen = |item: usize, row: usize, from: usize, to: usize| {
            let value = self.items[item].value.clone();
            Seen { row: head + row, from, to, item, value }
        };
        if let Some(laid) = laid {
            let place = |s: &compare::Spot| {
                // of an entry of several rows, the room before its text too
                let from = if laid.side_by_side { s.from } else { 0 };
                seen(view[s.at], s.row, from, s.to)
            };
            return laid.spots.iter().map(place).collect();
        }
        let side = self.sidebar_width(width);
        if self.sidebar_on() && side == 0 {
            return Vec::new();
        }
        let above = match self.sidebar_on() {
            true => 0,
            false => usize::from(self.window(view.len()).0 > 0),
        };
        let list_w = self.list_width(width);
        let rows = self.rows(&view, &self.opened(&view, list_w), list_w);
        let place = |(n, row): (usize, Row)| match row {
            Row::Item(i) | Row::Detail(i, _) => Some(seen(i, above + n, side, width)),
            Row::Header(_) => None,
        };
        rows.into_iter().enumerate().filter_map(place).collect()
    }

    /// The rows of the entries as they were `laid`.
    fn compared_rows(&self, laid: &Laid, width: usize) -> Vec<Line<'static>> {
        let view = self.view();
        let rest = theme::inked(theme::focus_area());
        let mut out = Vec::new();
        for row in 0..laid.rows {
            let mut spans: Vec<Span> = Vec::new();
            let mut used = 0;
            for spot in laid.spots.iter().filter(|s| s.row == row) {
                let chosen = spot.at == self.selected;
                let line = match &spot.part {
                    Part::Entry { label, detail } => {
                        self.entry(view[spot.at], chosen, label, detail)
                    }
                    Part::Line(text) => Line::from(Span::styled(text.clone(), theme::muted())),
                };
                let stands_below = matches!(spot.part, Part::Line(_));
                let tint = match chosen {
                    true => theme::selection_bg(),
                    false => rest,
                };
                // a choice of several rows is one bar
                let before = if stands_below { tint } else { rest };
                spans.push(Span::styled(" ".repeat(spot.from.saturating_sub(used)), before));
                spans.extend(filled(line, spot.to - spot.from, tint).spans);
                used = spot.to;
            }
            out.push(filled(Line::from(spans), width, rest));
        }
        out
    }

    /// Item `i` with its marks, its label and its detail as they are given.
    fn entry(&self, i: usize, chosen: bool, label: &str, detail: &str) -> Line<'static> {
        let item = &self.items[i];
        let marker = match (chosen, item.current) {
            (true, _) => Span::styled("› ", theme::accent()),
            (false, true) => Span::styled("✓ ", theme::ok()),
            _ => Span::raw("  "),
        };
        let mut spans = vec![marker];
        match (self.multi, item.checked) {
            (true, true) => spans.push(Span::styled("☑ ", theme::ok())),
            (true, false) => spans.push(Span::styled("☐ ", theme::muted())),
            _ => {}
        }
        let style = match (item.available, chosen) {
            (false, _) => theme::faint(),
            (true, true) => theme::accent().add_modifier(Modifier::BOLD),
            _ => Default::default(),
        };
        spans.push(Span::styled(label.to_owned(), style));
        if !detail.is_empty() {
            spans.push(Span::styled(format!("  {detail}"), theme::muted()));
        }
        Line::from(spans)
    }

    /// Entries shown at once: `max_visible`, or as many as there is room for.
    fn visible(&self) -> usize {
        self.max_visible.min(self.fits.get()).max(1)
    }

    fn window(&self, count: usize) -> (usize, usize) {
        let vis = self.visible().min(count.max(1));
        let start = self
            .selected
            .saturating_sub(vis - 1)
            .min(count.saturating_sub(vis));
        (start, (start + vis).min(count))
    }

    /// Width of the category column, 0 when there is none.
    fn sidebar_width(&self, width: usize) -> usize {
        if !self.sidebar_on() || width < SIDEBAR_MIN_WIDTH {
            return 0;
        }
        let longest = self
            .categories()
            .iter()
            .map(|c| display_width(c))
            .max()
            .unwrap_or(0);
        (longest + 8).min(width / 3).min(28)
    }

    /// Category rows for the column: name and item (or match) count, the current one marked.
    fn category_cells(&self, width: usize) -> Vec<Line<'static>> {
        let filtering = !self.filter.is_empty();
        let matches = self.filtered();
        self.categories()
            .iter()
            .enumerate()
            .map(|(c, name)| {
                let n = matches
                    .iter()
                    .filter(|&&i| category_of(&self.items[i]) == name)
                    .count();
                let current = c == self.cat;
                let mark = if current { "› " } else { "  " };
                let count = n.to_string();
                let room = width.saturating_sub(3 + count.len() + 1);
                let label = truncate(name, room);
                let pad = width.saturating_sub(2 + display_width(&label) + count.len() + 1);
                let focused = current && self.zone == Zone::Sections;
                let style = match (current, filtering && n == 0) {
                    (true, _) if focused => theme::selection().add_modifier(Modifier::BOLD),
                    (true, _) => theme::accent().add_modifier(Modifier::BOLD),
                    (false, true) => theme::faint(),
                    _ => Default::default(),
                };
                // the focused section is one solid bar across the column
                let bar = if focused {
                    theme::selection()
                } else {
                    Default::default()
                };
                Line::from(vec![
                    Span::styled(mark, if focused { bar } else { theme::accent() }),
                    Span::styled(label, style),
                    Span::styled(" ".repeat(pad), bar),
                    Span::styled(count, if focused { bar } else { theme::muted() }),
                    Span::styled(" ", bar),
                ])
            })
            .collect()
    }

    /// The tab row that replaces the column on narrow screens.
    fn tab_row(&self, width: usize) -> Line<'static> {
        let mut spans = Vec::new();
        for (c, name) in self.categories().iter().enumerate() {
            if c > 0 {
                spans.push(Span::styled(" · ", theme::faint()));
            }
            let style = match c == self.cat {
                true => theme::accent().add_modifier(Modifier::BOLD),
                false => theme::muted(),
            };
            spans.push(Span::styled(name.clone(), style));
        }
        crate::text::clip(Line::from(spans), width)
    }

    /// The areas ←/→ move across, left to right.
    fn zones(&self) -> Vec<Zone> {
        let mut zones = Vec::new();
        if self.sidebar_on() {
            zones.push(Zone::Sections);
        }
        zones.push(Zone::List);
        let has_choices = self
            .view()
            .get(self.selected)
            .is_some_and(|&i| !self.items[i].choices.is_empty());
        if has_choices {
            zones.push(Zone::Options);
        }
        zones
    }

    /// Moves the focus one area left or right; false at the end (the key is not used).
    fn move_zone(&mut self, delta: isize, wrap: bool) -> bool {
        let zones = self.zones();
        let at = zones.iter().position(|z| *z == self.zone).unwrap_or(0) as isize;
        let next = at + delta;
        let next = match (wrap, next) {
            (true, n) => n.rem_euclid(zones.len() as isize),
            (false, n) if n < 0 || n >= zones.len() as isize => return false,
            (false, n) => n,
        };
        self.zone = zones[next as usize];
        true
    }

    /// ←/→ inside the options: the previous or next option group, else out of the area.
    fn options_step(&mut self, delta: isize) -> bool {
        let Some(item) = self.highlighted_mut() else {
            return false;
        };
        let next = item.active as isize + delta;
        if next < 0 || next >= item.choices.len() as isize {
            return false;
        }
        item.active = next as usize;
        true
    }

    fn hint(&self, shown: usize, total: usize, width: usize) -> Line<'static> {
        let of = (shown < total).then(|| shown.to_string());
        self.hint_with(of, total, width)
    }

    /// The hint, with which entries are in `sight` when that is not all of them.
    fn hint_with(&self, sight: Option<String>, total: usize, width: usize) -> Line<'static> {
        let zones = self.zones();
        let side = |z: Zone| match z {
            Zone::Sections => word("sections"),
            Zone::List => word("list"),
            Zone::Options => word("options"),
        };
        let at = zones.iter().position(|z| *z == self.zone).unwrap_or(0);
        let mut keys = match self.zone {
            Zone::Sections => word("↑↓ section"),
            Zone::List if self.multi => word("↑↓ move · space tick"),
            Zone::List => word("↑↓ move"),
            Zone::Options => {
                let name = self
                    .view()
                    .get(self.selected)
                    .and_then(|&i| {
                        let it = &self.items[i];
                        it.choices.get(it.active).map(|(n, _)| n.clone())
                    })
                    .unwrap_or_default();
                fill("↑↓ change {name}", &[("name", &name)])
            }
        };
        if let Some(z) = at.checked_sub(1).and_then(|i| zones.get(i)) {
            keys.push_str(&format!(" · ← {}", side(*z)));
        }
        if let Some(z) = zones.get(at + 1) {
            keys.push_str(&format!(" · → {}", side(*z)));
        } else if let Some(more) = self.more() {
            keys.push_str(&format!(" · → {more}"));
        }
        let close = match &self.esc {
            Some(esc) => fill("enter select · esc {esc}", &[("esc", esc)]),
            None => word("enter select · esc cancel"),
        };
        keys.push_str(&format!(" · {close}"));
        let text = if let Some(shown) = sight {
            let of = fill("{shown} of {total}", &[("shown", &shown), ("total", &total)]);
            format!("  {of} · {keys}")
        } else {
            format!("  {keys}")
        };
        Line::from(Span::styled(truncate(&text, width), theme::muted()))
    }
}

impl Component for Picker {
    fn kind(&self) -> &'static str {
        "picker"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        upd_str(p, "title", &mut self.title);
        upd_opt_str(p, "placeholder", &mut self.placeholder);
        upd_usize(p, "max_visible", &mut self.max_visible, 10);
        upd_bool(p, "back", &mut self.back, false);
        upd_opt_str(p, "esc", &mut self.esc);
        upd_bool(p, "report_filter", &mut self.report_filter, false);
        upd_bool(p, "sidebar", &mut self.sidebar, false);
        upd_bool(p, "multi", &mut self.multi, false);
        upd_bool(p, "compare", &mut self.compare, false);
        super::upd_dock(p, &mut self.dock);
        if let Some(items) = get(p, "items") {
            let here = self.place_in_filter();
            self.items = items
                .as_array()
                .map(|v| v.iter().map(item_of).collect())
                .unwrap_or_default();
            // open on the current item: its category, its row
            let current = self.items.iter().position(|it| it.current);
            self.cat = current
                .map(|i| category_of(&self.items[i]).to_owned())
                .and_then(|c| self.categories().iter().position(|x| *x == c))
                .unwrap_or(0);
            self.selected = current
                .and_then(|i| self.view().iter().position(|&x| x == i))
                .unwrap_or(0);
            if let Some((category, value)) = here {
                self.stay_at(&category, value.as_ref());
            }
        }
        // `section` opens on a named section instead of the current item's
        if let Some(name) = str_of(p, "section") {
            if let Some(c) = self.categories().iter().position(|x| x == name) {
                self.cat = c;
                self.selected = 0;
            }
        }
        Ok(())
    }

    fn append(&mut self, data: &Value) -> Result<(), WidgetError> {
        match data {
            Value::Array(items) => self.items.extend(items.iter().map(item_of)),
            item => self.items.push(item_of(item)),
        }
        self.follow_matches();
        Ok(())
    }

    fn docked(&self) -> bool {
        self.dock
    }

    fn lines(&self, width: u16, ctx: &Ctx) -> Vec<Line<'static>> {
        let width = width as usize;
        self.room.set(ctx.rows);
        let laid = self.compared(width, ctx.rows);
        self.side_by_side
            .set(laid.as_ref().is_some_and(|l| l.side_by_side));
        if let Some(laid) = laid {
            let (first, last) = laid.shown;
            let total = self.view().len();
            self.fits.set(last - first);
            let sight = (last - first < total).then(|| match last - first {
                1 => last.to_string(),
                _ => format!("{}–{last}", first + 1),
            });
            let mut out = self.top(width);
            out.extend(self.compared_rows(&laid, width));
            out.push(self.hint_with(sight, total, width));
            *self.seen.borrow_mut() = (width, self.places(Some(&laid), width));
            return out;
        }
        self.fits.set(usize::MAX);
        loop {
            let lines = self.drawn(width);
            let shown = self.visible();
            if lines.len() <= ctx.rows || shown == 1 {
                *self.seen.borrow_mut() = (width, self.places(None, width));
                return lines;
            }
            self.fits.set(shown - 1);
        }
    }

    fn written(&self) -> Option<bool> {
        Some(!self.filter.is_empty())
    }

    fn focusable(&self) -> bool {
        true
    }

    fn on_input(&mut self, input: &Input, out: &mut Vec<Emit>) -> bool {
        let count = self.view().len();
        let last = count.saturating_sub(1);
        // options only exist for an item that has some
        if self.zone == Zone::Options && !self.zones().contains(&Zone::Options) {
            self.zone = Zone::List;
        }
        if self.zone == Zone::Sections && !self.sidebar_on() {
            self.zone = Zone::List;
        }
        match input {
            Input::Paste(s) => {
                self.filter.insert_in_line(s);
                self.zone = Zone::List;
                self.refiltered(out);
            }
            Input::Key { code, mods, .. } => {
                let ctrl = mods.contains(KeyModifiers::CONTROL);
                let up = matches!(code, KeyCode::Up) || (ctrl && *code == KeyCode::Char('p'));
                let down = matches!(code, KeyCode::Down) || (ctrl && *code == KeyCode::Char('n'));
                match (self.zone, code) {
                    // ↑↓ act on the focused area
                    (Zone::Sections, _) if up || down => {
                        self.switch_category(if up { -1 } else { 1 })
                    }
                    (Zone::Options, _) if up || down => {
                        if let Some(it) = self.highlighted_mut() {
                            it.cycle(if up { -1 } else { 1 });
                        }
                    }
                    // the list goes round
                    (Zone::List, _) if up => {
                        self.selected = self.selected.checked_sub(1).unwrap_or(last)
                    }
                    (Zone::List, _) if down => {
                        self.selected = if self.selected < last {
                            self.selected + 1
                        } else {
                            0
                        }
                    }
                    (Zone::List, KeyCode::PageUp) => {
                        self.selected = self.selected.saturating_sub(self.visible())
                    }
                    (Zone::List, KeyCode::PageDown) => {
                        self.selected = (self.selected + self.visible()).min(last)
                    }

                    // side by side, the next one is to the right
                    (Zone::List, KeyCode::Left) if self.side_by_side.get() => {
                        self.selected = self.selected.checked_sub(1).unwrap_or(last)
                    }
                    (Zone::List, KeyCode::Right) if self.side_by_side.get() => {
                        self.selected = if self.selected < last {
                            self.selected + 1
                        } else {
                            0
                        }
                    }

                    // ←/→ move across the areas (inside the options: across its groups first)
                    (Zone::Options, KeyCode::Left) if self.options_step(-1) => {}
                    (Zone::Options, KeyCode::Right) => _ = self.options_step(1),
                    (_, KeyCode::Left) if self.move_zone(-1, false) => {}
                    (_, KeyCode::Left) if self.back => out.push(Emit::Close("back".into())),
                    (_, KeyCode::Left) => {}
                    (_, KeyCode::Right) if self.move_zone(1, false) => {}
                    (_, KeyCode::Right) if self.more().is_some() => {
                        let i = self.view()[self.selected];
                        let value = self.items[i].select_value();
                        let value = map(vec![("value", value), ("more", true.into())]);
                        out.push(Emit::Select { index: i as u32, value });
                    }
                    (_, KeyCode::Right) => {}
                    (_, KeyCode::Tab) => _ = self.move_zone(1, true),
                    (_, KeyCode::BackTab) => _ = self.move_zone(-1, true),

                    (_, KeyCode::Enter) => self.emit_selected(out),
                    (Zone::List, KeyCode::Char(' ')) if self.multi => {
                        if let Some(it) = self.highlighted_mut() {
                            it.checked = !it.checked;
                        }
                    }
                    _ => {
                        let before = self.filter.text().to_owned();
                        if !self.filter.edit_key(*code, *mods) {
                            return false;
                        }
                        if self.filter.text() != before {
                            self.zone = Zone::List;
                            self.refiltered(out);
                        }
                    }
                }
            }
        }
        true
    }

    fn on_mouse(&mut self, m: &Mouse, out: &mut Vec<Emit>) -> bool {
        let view = self.view();
        let count = view.len();
        match m.act {
            MouseAct::Middle => return false,
            // at its first or last row it lets the wheel go on to whatever is around it
            MouseAct::ScrollUp | MouseAct::ScrollDown => {
                let next = match m.act {
                    MouseAct::ScrollUp => self.selected.saturating_sub(1),
                    _ => (self.selected + 1).min(count.saturating_sub(1)),
                };
                return std::mem::replace(&mut self.selected, next) != next;
            }
            MouseAct::Click => {
                let (width, col, row) = (m.width as usize, m.col as usize, m.row as usize);
                let side = self.sidebar_width(width);
                if col < side {
                    let Some(row) = row.checked_sub(self.head()) else {
                        return false;
                    };
                    let height = self.sidebar_height(self.list_width(width));
                    let cats = self.categories().len();
                    let cat_start = self
                        .cat
                        .saturating_sub(height - 1)
                        .min(cats.saturating_sub(height));
                    if cat_start + row < cats {
                        self.cat = cat_start + row;
                        self.selected = 0;
                    }
                    return true;
                }
                let (drawn, seen) = self.seen.borrow().clone();
                let seen = match drawn == width {
                    true => seen,
                    false => {
                        let laid = self.compared(width, self.room.get());
                        self.places(laid.as_ref(), width)
                    }
                };
                let here = |s: &&Seen| s.row == row && (s.from..s.to).contains(&col);
                let Some(hit) = seen.iter().find(here) else {
                    return side > 0 && row >= self.head();
                };
                // the list may have changed since it was drawn
                let same = self
                    .items
                    .get(hit.item)
                    .is_some_and(|i| i.value == hit.value);
                if let Some(pos) = view.iter().position(|&i| same && i == hit.item) {
                    self.selected = pos;
                    self.emit_selected(out);
                }
            }
        }
        true
    }

    fn cursor(&self, _width: u16) -> Option<(u16, u16)> {
        if !self.filter_shown() {
            return None;
        }
        let row = u16::from(!self.title.is_empty());
        let col = display_width(&self.filter.text()[..self.filter.cursor()]) as u16;
        Some((row, 2 + col))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// `line` padded to `width` with `under` beneath every span; a span's own background wins.
/// The padding is there even without a tint: columns after it must not move.
fn filled(line: Line<'static>, width: usize, under: ratatui::style::Style) -> Line<'static> {
    let used: usize = line.spans.iter().map(|s| display_width(&s.content)).sum();
    let mut spans: Vec<Span<'static>> = line
        .spans
        .into_iter()
        .map(|s| {
            let style = under.patch(s.style);
            Span::styled(s.content, style)
        })
        .collect();
    if used < width {
        spans.push(Span::styled(" ".repeat(width - used), under));
    }
    Line::from(spans)
}

fn item_of(v: &Value) -> Item {
    let mut item = Item {
        label: String::new(),
        value: Value::Nil,
        detail: None,
        group: None,
        current: false,
        available: true,
        choices: Vec::new(),
        chosen: Vec::new(),
        active: 0,
        checked: false,
        words: String::new(),
        more: None,
    };
    let Value::Map(_) = v else {
        item.label = display(v);
        item.value = v.clone();
        return item;
    };

    item.label = get(v, "label").map(display).unwrap_or_default();
    item.value = get(v, "value")
        .cloned()
        .unwrap_or_else(|| Value::from(item.label.as_str()));
    item.detail = str_of(v, "detail").map(str::to_owned);
    item.group = str_of(v, "group").map(str::to_owned);
    item.words = str_of(v, "words").unwrap_or_default().to_lowercase();
    item.more = str_of(v, "more").map(str::to_owned);
    item.current = get(v, "current").and_then(Value::as_bool).unwrap_or(false);
    item.available = get(v, "available").and_then(Value::as_bool).unwrap_or(true);
    item.checked = get(v, "checked").and_then(Value::as_bool).unwrap_or(false);
    for group in get(v, "choices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some([name, options]) = group.as_array().map(Vec::as_slice) else {
            continue;
        };
        let options: Vec<String> = options
            .as_array()
            .into_iter()
            .flatten()
            .map(display)
            .collect();
        if !options.is_empty() {
            item.choices.push((display(name), options));
        }
    }
    item.chosen = item
        .choices
        .iter()
        .map(|(name, options)| {
            get(v, "chosen")
                .and_then(|c| str_of(c, name))
                .filter(|o| options.iter().any(|x| x == o))
                .map_or_else(|| options[0].clone(), str::to_owned)
        })
        .collect();
    item
}

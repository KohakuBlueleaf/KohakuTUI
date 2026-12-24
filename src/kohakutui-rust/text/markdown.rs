//! Markdown source to styled, wrapped lines, each tagged with the start of its source line.
//!
//! Lists render compact whatever their looseness, soft breaks become line breaks and a block
//! separator belongs to the block after it, so rendering a prefix of the source gives a prefix of
//! the lines rendering the whole source gives.

use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::wrap::{display_width, wrap_code, wrap_spans, wrap_text};
use super::MdLine;
use super::{highlight, link, source, theme};

/// Renders `src` at `width` columns.
pub fn render(src: &str, width: usize) -> Vec<MdLine> {
    let mut r = Renderer::new(src, width.max(8));
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for (event, range) in Parser::new_ext(src, opts).into_offset_iter() {
        r.event(event, range.start);
    }
    r.flush_inline();
    r.out
}

enum Container {
    Quote,
    Item { marker: String, used: bool },
}

struct Table {
    src: usize,
    /// Where the cells of each column stand.
    aligned: Vec<Alignment>,
    rows: Vec<Vec<String>>,
    row: Vec<String>,
    cell: String,
}

struct Renderer<'a> {
    src: &'a str,
    line_starts: Vec<usize>,
    width: usize,
    out: Vec<MdLine>,
    spans: Vec<Span<'static>>,
    span_src: Option<usize>,
    styles: Vec<Style>,
    containers: Vec<Container>,
    lists: Vec<Option<u64>>,
    need_blank: bool,
    code: Option<usize>,
    /// The info string of the fence being read.
    code_lang: Option<String>,
    /// Open links: the URL and whether its text carries the link mark (OSC 8), else the URL is
    /// written after the text.
    links: Vec<(String, bool)>,
    table: Option<Table>,
    heading: bool,
}

impl<'a> Renderer<'a> {
    fn new(src: &'a str, width: usize) -> Self {
        let mut line_starts = vec![0];
        line_starts.extend(src.match_indices('\n').map(|(i, _)| i + 1));
        Renderer {
            src,
            line_starts,
            width,
            out: Vec::new(),
            spans: Vec::new(),
            span_src: None,
            styles: vec![Style::default()],
            containers: Vec::new(),
            lists: Vec::new(),
            need_blank: false,
            code: None,
            code_lang: None,
            links: Vec::new(),
            table: None,
            heading: false,
        }
    }

    fn line_start(&self, offset: usize) -> usize {
        match self.line_starts.binary_search(&offset) {
            Ok(i) => self.line_starts[i],
            Err(i) => self.line_starts[i.saturating_sub(1)],
        }
    }

    fn style(&self) -> Style {
        *self.styles.last().unwrap_or(&Style::default())
    }

    fn push_style(&mut self, patch: Style) {
        let s = self.style().patch(patch);
        self.styles.push(s);
    }

    fn pop_style(&mut self) {
        if self.styles.len() > 1 {
            self.styles.pop();
        }
    }

    fn text(&mut self, text: &str, at: usize, style: Style) {
        if let Some(t) = self.table.as_mut() {
            t.cell.push_str(text);
            return;
        }
        if self.span_src.is_none() {
            self.span_src = Some(self.line_start(at));
        }
        self.spans.push(Span::styled(text.to_owned(), style));
    }

    /// Prose with its bare `http(s)://` URLs as links (a wrapped URL stays one link).
    fn linkified(&mut self, text: &str, at: usize) {
        let mut from = 0;
        for (start, end) in link::find_urls(text) {
            if start > from {
                self.text(&text[from..start], at, self.style());
            }
            let url = &text[start..end];
            self.text(url, at, self.style().patch(link::style(url)));
            from = end;
        }
        if from < text.len() {
            self.text(&text[from..], at, self.style());
        }
    }

    /// Prefix spans for the next visual line, and the width they take.
    fn prefix(&mut self, first: bool) -> (Vec<Span<'static>>, usize) {
        let mut spans = Vec::new();
        let mut w = 0;
        let last_item = self
            .containers
            .iter()
            .rposition(|c| matches!(c, Container::Item { .. }));
        for (i, c) in self.containers.iter_mut().enumerate() {
            match c {
                Container::Quote => {
                    spans.push(Span::styled("▌ ", source::decor(theme::muted())));
                    w += 2;
                }
                Container::Item { marker, used } => {
                    let mw = display_width(marker);
                    if first && !*used && Some(i) == last_item {
                        match marker.strip_prefix('•') {
                            Some(rest) => {
                                spans.push(Span::styled("•", source::stands(theme::accent())));
                                spans.push(Span::styled(rest.to_owned(), theme::accent()));
                            }
                            None => spans.push(Span::styled(marker.clone(), theme::accent())),
                        }
                        *used = true;
                    } else if first && self.code.is_none() {
                        // the indentation of a nested list
                        spans.push(Span::raw(" ".repeat(mw)));
                    } else {
                        spans.push(source::blank(mw));
                    }
                    w += mw;
                }
            }
        }
        (spans, w)
    }

    fn separate(&mut self, src: usize) {
        if self.need_blank {
            self.need_blank = false;
            let (spans, _) = self.prefix(false);
            let spans = spans
                .into_iter()
                .filter(|s| !s.content.trim().is_empty())
                .collect::<Vec<_>>();
            self.out.push(MdLine { src, line: Line::from(spans) });
        }
    }

    /// Emits one source line's spans, wrapped under the container prefixes.
    fn emit(&mut self, spans: Vec<Span<'static>>, src: usize) {
        self.separate(src);
        let wrap: fn(&[Span<'_>], usize) -> Vec<Line<'static>> = match self.code {
            Some(_) => wrap_code,
            None => wrap_spans,
        };
        let (first_prefix, pw) = self.prefix(true);
        let (rest_prefix, _) = self.prefix(false);
        let avail = self.width.saturating_sub(pw).max(4);
        for (i, line) in wrap(&spans, avail).into_iter().enumerate() {
            let mut all = if i == 0 {
                first_prefix.clone()
            } else {
                rest_prefix.clone()
            };
            all.extend(line.spans);
            self.out.push(MdLine { src, line: Line::from(all) });
        }
    }

    fn flush_inline(&mut self) {
        if let Some(src) = self.span_src.take() {
            let spans = std::mem::take(&mut self.spans);
            self.emit(spans, src);
        }
    }

    fn block_end(&mut self) {
        self.flush_inline();
        if self.lists.is_empty() {
            self.need_blank = true;
        }
    }

    fn event(&mut self, event: Event<'_>, at: usize) {
        match event {
            Event::Start(tag) => self.start(tag, at),
            Event::End(tag) => self.end(tag),
            Event::Text(t) => match self.code {
                Some(_) => self.code_text(&t, at),
                None if self.links.is_empty() => self.linkified(&t, at),
                None => self.text(&t, at, self.style()),
            },
            Event::Code(t) => self.text(&t, at, self.style().patch(theme::code())),
            Event::InlineMath(t) | Event::DisplayMath(t) => {
                self.text(&t, at, self.style().patch(theme::code()))
            }
            Event::Html(t) | Event::InlineHtml(t) => {
                for (i, part) in t.split('\n').enumerate() {
                    if i > 0 {
                        self.flush_inline();
                    }
                    if !part.is_empty() {
                        self.text(part, at, theme::muted());
                    }
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(t) = self.table.as_mut() {
                    t.cell.push(' ');
                } else {
                    self.flush_inline();
                }
            }
            Event::Rule => {
                self.flush_inline();
                let style = source::rule(theme::muted());
                let line = vec![Span::styled("─".repeat(self.width.min(40)), style)];
                let src = self.line_start(at);
                self.emit(line, src);
                self.block_end();
            }
            Event::TaskListMarker(done) => {
                let mark = if done { "[x] " } else { "[ ] " };
                self.text(mark, at, theme::accent());
            }
            Event::FootnoteReference(name) => {
                self.text(&format!("[{name}]"), at, theme::muted());
            }
        }
    }

    fn start(&mut self, tag: Tag<'_>, at: usize) {
        match tag {
            Tag::Paragraph => {}
            Tag::Heading { level, .. } => {
                self.flush_inline();
                self.heading = true;
                let style = match level {
                    HeadingLevel::H1 => {
                        theme::accent().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                    }
                    HeadingLevel::H2 => theme::accent().add_modifier(Modifier::BOLD),
                    _ => theme::bold(),
                };
                self.push_style(style);
            }
            Tag::BlockQuote(_) => {
                self.flush_inline();
                self.separate(self.line_start(at));
                self.containers.push(Container::Quote);
                self.push_style(Style::default().add_modifier(Modifier::ITALIC));
            }
            Tag::CodeBlock(kind) => {
                self.flush_inline();
                self.code = Some(self.line_start(at));
                self.code_lang = match kind {
                    CodeBlockKind::Fenced(info) => Some(info.to_string()),
                    CodeBlockKind::Indented => None,
                };
            }
            Tag::List(start) => {
                self.flush_inline();
                if self.lists.is_empty() {
                    self.separate(self.line_start(at));
                }
                self.lists.push(start);
            }
            Tag::Item => {
                self.flush_inline();
                let marker = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        let m = format!("{n}. ");
                        *n += 1;
                        m
                    }
                    _ => "• ".to_owned(),
                };
                self.containers
                    .push(Container::Item { marker, used: false });
            }
            Tag::Emphasis => self.push_style(Style::default().add_modifier(Modifier::ITALIC)),
            Tag::Strong => self.push_style(Style::default().add_modifier(Modifier::BOLD)),
            Tag::Strikethrough => {
                self.push_style(Style::default().add_modifier(Modifier::CROSSED_OUT))
            }
            Tag::Link { dest_url, .. } => {
                let url = dest_url.into_string();
                let marked = link::osc8() && link::linkable(&url);
                self.push_style(link::style(&url));
                self.links.push((url, marked));
            }
            Tag::Image { dest_url, .. } => {
                self.links.push((dest_url.into_string(), false));
                self.text("[image: ", at, theme::muted());
                self.push_style(theme::muted());
            }
            Tag::Table(aligned) => {
                self.flush_inline();
                self.table = Some(Table {
                    src: self.line_start(at),
                    aligned,
                    rows: Vec::new(),
                    row: Vec::new(),
                    cell: String::new(),
                });
            }
            Tag::TableHead | Tag::TableRow | Tag::TableCell => {}
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => self.block_end(),
            TagEnd::Heading(_) => {
                self.pop_style();
                self.heading = false;
                self.block_end();
            }
            TagEnd::BlockQuote(_) => {
                self.flush_inline();
                self.pop_style();
                self.containers.pop();
                if self.lists.is_empty() {
                    self.need_blank = true;
                }
            }
            TagEnd::CodeBlock => {
                self.code = None;
                self.block_end();
            }
            TagEnd::List(_) => {
                self.flush_inline();
                self.lists.pop();
                if self.lists.is_empty() {
                    self.need_blank = true;
                }
            }
            TagEnd::Item => {
                self.flush_inline();
                self.containers.pop();
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => self.pop_style(),
            TagEnd::Link => {
                self.pop_style();
                // a marked link is clickable as it is; otherwise the URL is written after it
                if let Some((url, false)) = self.links.pop() {
                    let shown: String = self.spans.iter().map(|s| s.content.as_ref()).collect();
                    if !url.is_empty() && !shown.ends_with(url.as_str()) {
                        let at = self.span_src.unwrap_or(0);
                        self.text(&format!(" ({url})"), at, theme::muted());
                    }
                }
            }
            TagEnd::Image => {
                self.pop_style();
                self.links.pop();
                let at = self.span_src.unwrap_or(0);
                self.text("]", at, theme::muted());
            }
            TagEnd::TableCell => {
                if let Some(t) = self.table.as_mut() {
                    let cell = std::mem::take(&mut t.cell);
                    t.row.push(cell.trim().to_owned());
                }
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                if let Some(t) = self.table.as_mut() {
                    let row = std::mem::take(&mut t.row);
                    t.rows.push(row);
                }
            }
            TagEnd::Table => {
                if let Some(t) = self.table.take() {
                    self.table_lines(t);
                    self.block_end();
                }
            }
            _ => {}
        }
    }

    fn code_text(&mut self, text: &str, at: usize) {
        let mut offset = at;
        for part in text.split_inclusive('\n') {
            let line = part.strip_suffix('\n').unwrap_or(part);
            let src = self.line_start(offset.min(self.src.len()));
            let mut spans = vec![source::blank(2)];
            spans.extend(highlight::code(line, self.code_lang.as_deref()));
            self.emit(spans, src);
            offset += part.len();
        }
    }

    fn table_lines(&mut self, t: Table) {
        let cols = t.rows.iter().map(Vec::len).max().unwrap_or(0);
        if cols == 0 {
            return;
        }
        let budget = self.width.saturating_sub(3 * (cols - 1)).max(cols);
        let widths = column_widths(&t.rows, cols, budget);
        let wrapped: Vec<Vec<Vec<Line<'static>>>> = t
            .rows
            .iter()
            .enumerate()
            .map(|(r, row)| {
                let style = if r == 0 {
                    theme::bold()
                } else {
                    Style::default()
                };
                let cell = |i: usize| row.get(i).map_or("", String::as_str);
                let sized = widths.iter().enumerate();
                sized.map(|(i, w)| wrap_text(cell(i), style, *w)).collect()
            })
            .collect();
        let height = |cells: &Vec<Vec<_>>| cells.iter().map(Vec::len).max().unwrap_or(1).max(1);
        // rows of several lines stand apart from each other
        let apart = wrapped.iter().skip(1).any(|cells| height(cells) > 1);
        for (r, cells) in wrapped.into_iter().enumerate() {
            if apart && r > 1 {
                self.table_line(&widths, &t.aligned, Vec::new(), t.src);
            }
            let rows = height(&cells);
            let mut cells: Vec<_> = cells.into_iter().map(Vec::into_iter).collect();
            for _ in 0..rows {
                let line = cells.iter_mut().map(|c| c.next().unwrap_or_default());
                self.table_line(&widths, &t.aligned, line.collect(), t.src);
            }
            if r == 0 {
                let sep = widths
                    .iter()
                    .map(|w| "─".repeat(*w))
                    .collect::<Vec<_>>()
                    .join("─┼─");
                self.emit_unwrapped(vec![Span::styled(sep, source::rule(theme::muted()))], t.src);
            }
        }
    }

    /// One line of a table: a line of each cell, empty where there is none.
    fn table_line(
        &mut self,
        widths: &[usize],
        aligned: &[Alignment],
        cells: Vec<Line<'static>>,
        src: usize,
    ) {
        let mut spans = Vec::new();
        let mut cells = cells.into_iter();
        for (i, w) in widths.iter().enumerate() {
            if i > 0 {
                spans.extend(source::column_border(theme::muted()));
            }
            let line = source::unwrapped(cells.next().unwrap_or_default());
            let used: usize = line.spans.iter().map(|s| display_width(&s.content)).sum();
            let spare = w.saturating_sub(used);
            let before = match aligned.get(i) {
                Some(Alignment::Right) => spare,
                Some(Alignment::Center) => spare / 2,
                _ => 0,
            };
            if before > 0 {
                spans.push(source::blank(before));
            }
            spans.extend(line.spans);
            spans.push(source::blank(spare - before));
        }
        self.emit_unwrapped(spans, src);
    }

    fn emit_unwrapped(&mut self, spans: Vec<Span<'static>>, src: usize) {
        self.separate(src);
        let (mut all, _) = self.prefix(false);
        all.extend(spans);
        self.out.push(MdLine { src, line: Line::from(all) });
    }
}

/// A longer word than this may be broken to give other columns room.
const WORD: usize = 30;
/// The least a column keeps.
const LEAST: usize = 3;

/// The columns' widths within `budget`: what their longest cells need, else the widest give way,
/// down to their longest word while another one still can.
fn column_widths(rows: &[Vec<String>], cols: usize, budget: usize) -> Vec<usize> {
    let mut widths = vec![1; cols];
    let mut words = vec![LEAST; cols];
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            widths[i] = widths[i].max(display_width(cell));
            let longest = cell
                .split_whitespace()
                .map(display_width)
                .max()
                .unwrap_or(0);
            words[i] = words[i].max(longest.min(WORD));
        }
    }
    let mut over = widths.iter().sum::<usize>().saturating_sub(budget);
    for least in [words, vec![LEAST; cols]] {
        while over > 0 {
            let wide = (0..cols).filter(|&i| widths[i] > least[i]);
            let Some(i) = wide.max_by_key(|&i| widths[i]) else {
                break;
            };
            widths[i] -= 1;
            over -= 1;
        }
    }
    widths
}

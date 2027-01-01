//! Stage: view. A model against the scrollback lines it flushes, the inline viewport it composes
//! and the events its keys raise.

use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::render::cell_parts;
use super::{
    fullscreen, handle_input, handle_mouse, inline, input_target, take, take_flushable, Backlog,
    Chord, Outcome, ViewState,
};
use crate::model::{FlushState, Model, BOTTOM, LIVE, OVERLAYS, TRANSCRIPT};
use crate::proto::value::map;
use crate::proto::{Event, Mode, NodeId, Op, Value};
use crate::text::plain;
use crate::widgets::{Ctx, Input};

fn ctx() -> Ctx {
    let now = Instant::now();
    Ctx::new(now, now)
}

fn create(m: &mut Model, id: NodeId, kind: &str, parent: NodeId, props: Value) {
    m.apply(Op::Create { id, kind: kind.into(), props, parent, index: None })
        .unwrap();
}

fn texts(lines: &[ratatui::text::Line<'static>]) -> Vec<String> {
    lines.iter().map(plain).collect()
}

/// A sealed user cell, then an open assistant cell (stream_flush) with a streaming body.
fn chat() -> Model {
    let mut m = Model::new();
    create(&mut m, 20, "cell", TRANSCRIPT, map(vec![("role", "user".into())]));
    create(&mut m, 21, "text", 20, map(vec![("value", "hi there".into())]));
    m.apply(Op::Seal { id: 20 }).unwrap();

    let assistant = map(vec![("role", "assistant".into()), ("stream_flush", true.into())]);
    create(&mut m, 22, "cell", TRANSCRIPT, assistant);
    create(&mut m, 23, "markdown", 22, map(vec![("streaming", true.into())]));
    m
}

/// A key as a person presses it.
fn key(code: KeyCode, mods: KeyModifiers) -> Input {
    Input::Key { code, mods, pasted: false }
}

/// A whole left click: press and release at one place.
fn click(m: &mut Model, vs: &mut ViewState, col: u16, row: u16, events: &mut Vec<Event>) -> bool {
    let pressed = handle_mouse(m, vs, MouseEventKind::Down(MouseButton::Left), col, row, events);
    handle_mouse(m, vs, MouseEventKind::Up(MouseButton::Left), col, row, events) || pressed
}

#[test]
fn a_streaming_cell_reaches_scrollback_line_by_line_and_exactly_once() {
    let mut m = chat();
    let c = ctx();
    // the user line carries its band padding; compare the text
    let trimmed = |lines: &[ratatui::text::Line<'static>]| -> Vec<String> {
        texts(lines)
            .iter()
            .map(|l| l.trim_end().to_owned())
            .collect()
    };
    let mut flushed = take_flushable(&mut m, 40, &c, None);
    assert_eq!(trimmed(&flushed), vec!["› hi there"], "the open cell has nothing stable yet");

    let reply = "First line\nsecond line\n\n- item one\n- item two\nlast par";
    for chunk in reply.as_bytes().chunks(5) {
        let data = std::str::from_utf8(chunk).unwrap().into();
        m.apply(Op::Append { id: 23, data }).unwrap();
        flushed.extend(take_flushable(&mut m, 40, &c, None));
    }
    assert!(matches!(m.flush_state(22), Some(FlushState::Partial { .. })));
    assert!(!texts(&flushed).iter().any(|l| l.contains("last par")), "the open line waits");

    m.apply(Op::Seal { id: 22 }).unwrap();
    flushed.extend(take_flushable(&mut m, 40, &c, None));
    assert_eq!(m.flush_state(22), Some(FlushState::Full));

    let mut expected = vec!["› hi there".to_owned(), String::new()];
    expected.extend(trimmed(&cell_parts(&m, 22, 40, &c).all()));
    assert_eq!(trimmed(&flushed), expected);
    assert_eq!(expected[2], "● First line");
}

#[test]
fn an_open_cell_holds_back_every_cell_after_it() {
    let mut m = Model::new();
    create(&mut m, 20, "cell", TRANSCRIPT, map(vec![("title", "tool".into())]));
    create(&mut m, 21, "cell", TRANSCRIPT, map(vec![("title", "after".into())]));
    m.apply(Op::Seal { id: 21 }).unwrap();
    assert!(take_flushable(&mut m, 40, &ctx(), None).is_empty());

    m.apply(Op::Move { id: 20, parent: LIVE, index: None })
        .unwrap();
    let flushed = texts(&take_flushable(&mut m, 40, &ctx(), None));
    assert_eq!(flushed, vec!["• after"], "moving the open cell out unblocks the flush");
}

#[test]
fn the_inline_viewport_shows_only_the_unflushed_tail_and_stays_capped() {
    let c = ctx();
    let vs = ViewState::new(Mode::Inline);
    let body = (0..30).map(|i| format!("line {i}\n")).collect::<String>() + "partial";

    let mut m = chat();
    m.apply(Op::Append { id: 23, data: body.as_str().into() })
        .unwrap();
    create(&mut m, 40, "composer", BOTTOM, Value::Map(vec![]));
    take_flushable(&mut m, 60, &c, None);
    let screen = inline(&m, &vs, 60, 12, &c);
    assert_eq!(texts(&screen.lines), vec!["  partial", "", "› "], "a gap above the input");
    assert_eq!(screen.cursor, Some((2, 2)));

    // live content keeps a blank line from whatever is above it, scrollback included
    create(&mut m, 41, "text", LIVE, map(vec![("value", "working".into())]));
    m.apply(Op::Seal { id: 22 }).unwrap();
    take_flushable(&mut m, 60, &c, None);
    let screen = inline(&m, &vs, 60, 12, &c);
    assert_eq!(texts(&screen.lines), vec!["", "working", "", "› "]);

    // without stream_flush the whole open cell stays in the viewport, tail first
    let mut m = chat();
    let no_stream = map(vec![("stream_flush", false.into())]);
    m.apply(Op::Update { id: 22, props: no_stream }).unwrap();
    m.apply(Op::Append { id: 23, data: body.as_str().into() })
        .unwrap();
    create(&mut m, 40, "composer", BOTTOM, Value::Map(vec![]));
    let screen = inline(&m, &vs, 60, 12, &c);
    assert_eq!(screen.lines.len(), 10, "rows - 2");
    assert!(plain(&screen.lines[0]).starts_with("⋯ "), "{:?}", texts(&screen.lines));
    assert_eq!(plain(&screen.lines[8]), "");
    assert_eq!(plain(&screen.lines[9]), "› ");
}

#[test]
fn a_notice_keeps_a_blank_line_from_what_is_above_it() {
    let c = ctx();
    let mut m = chat();
    m.apply(Op::Append { id: 23, data: "done".into() }).unwrap();
    create(&mut m, 40, "composer", BOTTOM, Value::Map(vec![]));
    let mut vs = ViewState::new(Mode::Inline);
    let until = Instant::now() + Duration::from_secs(5);
    vs.toasts.push(super::Toast {
        text: "saved".into(),
        level: crate::proto::Level::Info,
        until,
        copied: false,
        key: None,
    });
    take_flushable(&mut m, 60, &c, None);

    let screen = inline(&m, &vs, 60, 12, &c);
    assert_eq!(texts(&screen.lines), vec!["", "● done", "", "ℹ saved", "", "› "]);
}

#[test]
fn a_notice_takes_the_place_and_the_time_of_the_one_with_its_key() {
    let mut vs = ViewState::new(Mode::Inline);
    let now = Instant::now();
    let texts = |vs: &ViewState| vs.toasts.iter().map(|t| t.text.clone()).collect::<Vec<_>>();
    let notify = |vs: &mut ViewState, text: &str, key: Option<&str>, secs| {
        vs.notify(super::Toast {
            text: text.into(),
            level: crate::proto::Level::Info,
            until: now + Duration::from_secs(secs),
            copied: false,
            key: key.map(str::to_owned),
        })
    };
    notify(&mut vs, "lost", Some("link"), 2);
    notify(&mut vs, "saved", None, 4);
    notify(&mut vs, "saved", None, 4);
    notify(&mut vs, "mail", Some("mail"), 4);
    notify(&mut vs, "back", Some("link"), 6);
    assert_eq!(texts(&vs), ["back", "saved", "saved", "mail"]);

    assert!(
        !vs.expire_toasts(now + Duration::from_secs(3)),
        "the time of the older one is over"
    );
    assert!(vs.expire_toasts(now + Duration::from_secs(5)));
    assert_eq!(texts(&vs), ["back"]);
}

/// A sealed, folded tool cell with a code child and a summary.
fn folded_tool(m: &mut Model, id: NodeId) {
    let props = map(vec![
        ("role", "tool".into()),
        ("title", "grep".into()),
        ("collapsed", true.into()),
        ("summary", "3 matches".into()),
    ]);
    create(m, id, "cell", TRANSCRIPT, props);
    create(m, id + 1, "code", id, map(vec![("value", "rg pattern".into())]));
    m.apply(Op::Seal { id }).unwrap();
}

#[test]
fn a_folded_cell_shows_one_summary_line_until_opened() {
    let mut m = Model::new();
    folded_tool(&mut m, 20);
    let c = ctx();

    let folded = texts(&cell_parts(&m, 20, 60, &c).all());
    assert_eq!(folded, vec!["◆ grep  ▸", "  ⎿  3 matches"]);
    let hinting = texts(&cell_parts(&m, 20, 60, &c.hinting(Some(20))).all());
    assert_eq!(hinting, vec!["◆ grep  ▸", "  ⎿  3 matches  (ctrl+o to expand)"]);
    let open = texts(&cell_parts(&m, 20, 60, &c.expanded(true)).all());
    assert!(open.iter().any(|l| l.contains("rg pattern")), "{open:?}");

    let flushed = texts(&take_flushable(&mut m, 60, &c, None));
    assert_eq!(flushed, hinting, "scrollback gets the folded form");

    let bare = map(vec![
        ("title", "9 more lines".into()),
        ("collapsed", true.into()),
        ("summary", "".into()),
        ("icon", "".into()),
    ]);
    create(&mut m, 30, "cell", TRANSCRIPT, bare);
    let alone = texts(&cell_parts(&m, 30, 60, &c.hinting(Some(30))).all());
    assert_eq!(alone, vec!["9 more lines  ▸  (ctrl+o to expand)"]);
}

#[test]
fn user_messages_sit_on_a_full_width_band_and_others_do_not() {
    let mut m = Model::new();
    create(&mut m, 20, "cell", TRANSCRIPT, map(vec![("role", "user".into())]));
    create(&mut m, 21, "text", 20, map(vec![("value", "fix the flaky test".into())]));
    create(&mut m, 30, "cell", TRANSCRIPT, map(vec![("role", "assistant".into())]));
    create(&mut m, 31, "text", 30, map(vec![("value", "on it".into())]));
    let c = ctx();

    let user = cell_parts(&m, 20, 40, &c).prefix;
    assert_eq!(plain(&user[0]).trim_end(), "› fix the flaky test");
    for line in &user {
        let width: usize = line.spans.iter().map(|s| s.content.chars().count()).sum();
        assert_eq!(width, 40, "padded to the full width");
        assert!(line.spans.iter().all(|s| s.style.bg.is_some()), "every span carries the band");
    }
    let other = cell_parts(&m, 30, 40, &c).prefix;
    assert!(other
        .iter()
        .flat_map(|l| &l.spans)
        .all(|s| s.style.bg.is_none()));
}

/// Two texts around a cell of three children, all in the document.
fn page() -> Model {
    let mut m = Model::new();
    let text = |s: &str| map(vec![("value", s.into())]);
    create(&mut m, 50, "text", TRANSCRIPT, text("above"));
    create(&mut m, 51, "cell", TRANSCRIPT, map(vec![("role", "output".into())]));
    for (id, word) in [(52, "one"), (53, "two"), (54, "three")] {
        create(&mut m, id, "text", 51, text(word));
    }
    create(&mut m, 55, "text", TRANSCRIPT, text("below"));
    m
}

fn hide(m: &mut Model, id: NodeId, hidden: bool) {
    let props = map(vec![("hidden", hidden.into())]);
    m.apply(Op::Update { id, props }).unwrap();
}

#[test]
fn what_is_hidden_in_a_document_takes_no_rows_in_either_mode() {
    let mut m = page();
    let mut vs = ViewState::new(Mode::Fullscreen);
    let mut draw = |m: &Model| -> (Vec<String>, Vec<String>) {
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 12));
        fullscreen(m, &mut vs, &mut buf, &ctx());
        let row = |y| (0..20).map(|x| buf[(x, y)].symbol()).collect::<String>();
        let full = (0..12).map(|y| row(y).trim().to_owned()).collect();
        let screen = inline(m, &ViewState::new(Mode::Inline), 20, 24, &ctx());
        let line = texts(&screen.lines)
            .iter()
            .map(|l| l.trim().to_owned())
            .collect();
        (full, line)
    };
    let blank_ended = |rows: Vec<String>| -> Vec<String> {
        let end = rows
            .iter()
            .rposition(|r| !r.is_empty())
            .map_or(0, |i| i + 1);
        let start = rows.iter().position(|r| !r.is_empty()).unwrap_or(0);
        rows[start..end].to_vec()
    };
    let whole = vec!["above", "", "one", "two", "three", "", "below"];
    for (off, rows) in [
        (vec![], whole.clone()),
        (vec![53], vec!["above", "", "one", "three", "", "below"]),
        // no blank line stays behind, above or below
        (vec![51], vec!["above", "", "below"]),
        (vec![50, 51], vec!["below"]),
        (vec![50], vec!["one", "two", "three", "", "below"]),
        (vec![], whole),
    ] {
        for id in [50, 51, 53] {
            hide(&mut m, id, off.contains(&id));
        }
        let (full, line) = draw(&m);
        assert_eq!(blank_ended(full), rows, "full screen without {off:?}");
        assert_eq!(blank_ended(line), rows, "inline without {off:?}");
    }
}

#[test]
fn what_is_hidden_never_reaches_scrollback_and_is_not_counted() {
    let mut m = page();
    hide(&mut m, 51, true);
    for id in [50, 51] {
        m.apply(Op::Seal { id }).unwrap();
    }
    assert_eq!(texts(&take_flushable(&mut m, 20, &ctx(), None)), ["above"]);
    m.apply(Op::Seal { id: 55 }).unwrap();
    assert_eq!(texts(&take_flushable(&mut m, 20, &ctx(), None)), ["", "below"]);

    // an open one may be shown yet: what follows waits for it
    let mut m = page();
    hide(&mut m, 51, true);
    for id in [50, 55] {
        m.apply(Op::Seal { id }).unwrap();
    }
    assert_eq!(texts(&take_flushable(&mut m, 20, &ctx(), None)), ["above"]);
    hide(&mut m, 51, false);
    m.apply(Op::Seal { id: 51 }).unwrap();
    let rest = texts(&take_flushable(&mut m, 20, &ctx(), None));
    let rest: Vec<_> = rest.iter().map(|l| l.trim()).collect();
    assert_eq!(rest, ["", "one", "two", "three", "", "below"]);

    // left out of a backlog: named by how many were to be seen
    let mut m = page();
    hide(&mut m, 51, true);
    for id in [50, 51, 55] {
        m.apply(Op::Seal { id }).unwrap();
    }
    let backlog = Backlog { lines: 1, note: "{n} older".into() };
    let lines = texts(&take_flushable(&mut m, 20, &ctx(), Some(&backlog)));
    assert_eq!(lines, ["1 older", "", "below"]);
}

#[test]
fn a_group_counts_the_calls_it_shows() {
    let mut m = Model::new();
    let group = map(vec![("batch", 3i64.into()), ("title", "calls".into())]);
    create(&mut m, 60, "cell", TRANSCRIPT, group);
    for id in [61, 62, 63] {
        create(&mut m, id, "cell", 60, map(vec![("title", "read".into())]));
    }
    let head = |m: &Model| texts(&cell_parts(m, 60, 60, &ctx()).all()).join("\n");
    assert!(head(&m).contains("3 calls"));
    hide(&mut m, 62, true);
    assert!(!head(&m).contains("calls"), "two are below the threshold: {}", head(&m));
    assert_eq!(head(&m).matches("read").count(), 2);
}

#[test]
fn a_hidden_node_is_not_drawn_or_focused_until_shown_again() {
    let c = ctx();
    let mut m = chat();
    m.apply(Op::Seal { id: 22 }).unwrap();
    create(&mut m, 40, "composer", BOTTOM, map(vec![("placeholder", "say hi".into())]));
    create(&mut m, 41, "footer", BOTTOM, map(vec![("left", "model x".into())]));
    take_flushable(&mut m, 60, &c, None);
    let mut vs = ViewState::new(Mode::Inline);
    let shown = |m: &Model, vs: &ViewState| texts(&inline(m, vs, 60, 20, &c).lines).join("\n");
    assert!(shown(&m, &vs).contains("say hi"));

    let hide = |hidden: Value| Op::Update { id: 40, props: map(vec![("hidden", hidden)]) };
    m.apply(hide(true.into())).unwrap();
    let rows = shown(&m, &vs);
    assert!(!rows.contains("say hi") && rows.contains("model x"), "{rows}");
    // its keys go nowhere: typing does not reach it
    let mut events = Vec::new();
    handle_input(&mut m, &mut vs, key(KeyCode::Char('a'), KeyModifiers::NONE), &mut events);
    assert!(events.is_empty(), "{events:?}");

    // null is the default: shown again
    m.apply(hide(Value::Nil)).unwrap();
    assert!(shown(&m, &vs).contains("say hi"));
}

#[test]
fn a_docked_dialog_takes_the_input_box_place_and_keeps_every_key() {
    let c = ctx();
    let mut m = chat();
    m.apply(Op::Seal { id: 22 }).unwrap();
    create(&mut m, 40, "composer", BOTTOM, Value::Map(vec![]));
    create(&mut m, 41, "footer", BOTTOM, map(vec![("left", "model x".into())]));
    let items = Value::Array(vec!["alpha".into(), "beta".into()]);
    let picker = map(vec![
        ("items", items),
        ("dock", "input".into()),
        ("title", "Pick".into()),
    ]);
    create(&mut m, 50, "picker", OVERLAYS, picker);
    take_flushable(&mut m, 60, &c, None);

    // inline: the picker is drawn where the input and footer were, nothing above them
    let mut vs = ViewState::new(Mode::Inline);
    let screen = inline(&m, &vs, 60, 20, &c);
    let rows = texts(&screen.lines);
    assert!(!rows.iter().any(|r| r.contains("model x")), "the bottom region is replaced");
    let title = rows.iter().position(|r| r.contains("Pick")).unwrap();
    assert!(rows[title - 1].starts_with('╭'), "boxed like the input: {rows:#?}");
    assert!(rows[title].ends_with(" │"), "closed on the right: {rows:#?}");
    assert!(rows.last().unwrap().starts_with('╰'), "and it is the last thing on screen");

    // keys stay in the picker even the ones it ignores; the composer never sees them
    let mut events = Vec::new();
    for ch in "bet".chars() {
        handle_input(&mut m, &mut vs, key(KeyCode::Char(ch), KeyModifiers::NONE), &mut events);
    }
    handle_input(&mut m, &mut vs, key(KeyCode::Down, KeyModifiers::NONE), &mut events);
    handle_input(&mut m, &mut vs, key(KeyCode::Enter, KeyModifiers::NONE), &mut events);
    assert_eq!(
        events,
        vec![Event::Select { id: 50, index: 1, value: "beta".into() }],
        "the filter took the letters and ↓ did not leave the dialog"
    );

    // a docked dialog that ignores letters and ↓ (a card) still keeps them from the hidden input
    m.apply(Op::Remove { id: 50 }).unwrap();
    let card = map(vec![("title", "Job".into()), ("dock", "input".into())]);
    create(&mut m, 52, "card", OVERLAYS, card);
    for code in [KeyCode::Char('x'), KeyCode::Down, KeyCode::Char('y')] {
        handle_input(&mut m, &mut vs, key(code, KeyModifiers::NONE), &mut events);
    }
    assert_eq!(input_target(&m, &vs), Some(52), "still the card's keys");
    m.apply(Op::Remove { id: 52 }).unwrap();

    // closing it gives the input box back, untouched
    let rows = texts(&inline(&m, &vs, 60, 20, &c).lines);
    assert!(rows.iter().any(|r| r.contains("model x")));
    assert!(!rows.iter().any(|r| r.contains('x') && r.starts_with('›')), "{rows:#?}");
    assert!(!rows.iter().any(|r| r.contains("› xy") || r.contains("› x")), "{rows:#?}");

    // full screen: at the bottom, not a centred box
    let picker = map(vec![
        ("items", Value::Array(vec!["alpha".into()])),
        ("dock", "input".into()),
        ("title", "Pick".into()),
    ]);
    create(&mut m, 51, "picker", OVERLAYS, picker);
    let mut vs = ViewState::new(Mode::Fullscreen);
    let mut buf = Buffer::empty(Rect::new(0, 0, 60, 20));
    fullscreen(&m, &mut vs, &mut buf, &c);
    let rows: Vec<String> = (0..20)
        .map(|y| (0..60).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect();
    let at = rows.iter().position(|r| r.contains("Pick")).unwrap();
    assert!(at > 12, "drawn in the bottom area: {rows:#?}");
    assert!(!rows.iter().any(|r| r.starts_with('┌') || r.contains("┐")), "no modal box");
}

/// A list with groups, docked, on a screen too low for the entries it may show at once.
#[test]
fn a_docked_list_shows_what_fits_and_keeps_the_chosen_entry_and_its_frame() {
    for (sidebar, mode, dock) in [
        (false, Mode::Fullscreen, "input"),
        (true, Mode::Fullscreen, "input"),
        (false, Mode::Inline, "input"),
        (true, Mode::Inline, "none"),
    ] {
        let mut m = Model::new();
        create(&mut m, 30, "composer", BOTTOM, map(vec![]));
        let entry = |i: usize| {
            let group = format!("group {}", i / 3);
            map(vec![
                ("label", format!("entry {i}").into()),
                ("group", group.into()),
            ])
        };
        let picker = map(vec![
            ("items", Value::Array((0..12).map(entry).collect())),
            ("max_visible", 10.into()),
            ("sidebar", sidebar.into()),
            ("dock", dock.into()),
            ("title", "Pick".into()),
        ]);
        create(&mut m, 50, "picker", OVERLAYS, picker);
        let mut vs = ViewState::new(mode);
        let steps = if sidebar { 2 } else { 11 };
        for at in 0..=steps {
            let rows = match mode {
                Mode::Inline => texts(&inline(&m, &vs, 60, 14, &ctx()).lines),
                _ => drawn(&m, &mut vs, 60, 18),
            };
            assert!(rows.iter().any(|r| r.contains("Pick")), "{rows:#?}");
            assert!(rows.iter().any(|r| r.contains(&format!("› entry {at}"))), "{at}: {rows:#?}");
            let last = rows.iter().rfind(|r| !r.is_empty()).unwrap();
            assert!(dock == "none" || last.starts_with('╰'), "{at}: {rows:#?}");
            press(&mut m, &mut vs, KeyCode::Down);
        }
        // what is told meanwhile is in sight above it
        vs.notify(super::Toast {
            key: None,
            text: "it is open elsewhere".into(),
            level: crate::proto::Level::Info,
            copied: false,
            until: Instant::now() + Duration::from_secs(5),
        });
        let rows = match mode {
            Mode::Inline => texts(&inline(&m, &vs, 60, 14, &ctx()).lines),
            _ => drawn(&m, &mut vs, 60, 18),
        };
        assert!(rows.iter().any(|r| r.contains("open elsewhere")), "{rows:#?}");
        assert!(rows.iter().any(|r| r.contains("Pick")), "{rows:#?}");
    }
}

/// A dialog that asks to run a command which a cell in the live rows shows is never drawn without
/// it: while the cell is cut off or gone, the command stands in the upper line of the box.
#[test]
fn what_a_docked_dialog_is_about_is_in_every_frame() {
    let mut m = chat();
    let body = (0..40).map(|n| format!("line {n}\n\n")).collect::<String>();
    m.apply(Op::Append { id: 23, data: body.into() }).unwrap();
    create(&mut m, 40, "cell", LIVE, map(vec![("title", "Run it?".into())]));
    create(&mut m, 41, "text", 40, map(vec![("value", "command: make 清理 all".into())]));
    for n in 0..6 {
        create(&mut m, 42 + n, "text", 40, map(vec![("value", format!("note {n}").into())]));
    }
    let items = ["deny", "once", "always", "later"]
        .map(Value::from)
        .to_vec();
    let picker = map(vec![
        ("items", Value::Array(items)),
        ("title", "Run it?".into()),
        ("placeholder", " ".into()),
        ("dock", "input".into()),
        ("about", "command:\nmake 清理 all".into()),
        ("about_node", 41.into()),
    ]);
    create(&mut m, 50, "picker", OVERLAYS, picker);

    let edge = |row: &String| row.starts_with("╭─ ");
    let check = |m: &Model, there: bool| {
        for width in [24, 40, 90] {
            for rows in 6..40 {
                let mut vs = ViewState::new(Mode::Fullscreen);
                let both = [
                    texts(&inline(m, &vs, width, rows, &ctx()).lines),
                    drawn(m, &mut vs, width, rows),
                ];
                for (mode, seen) in both.iter().enumerate() {
                    let at = (mode, width, rows);
                    let told = seen.iter().any(|r| !edge(r) && r.contains("command: make"));
                    let line = seen.iter().find(|r| edge(r));
                    assert!(seen.iter().any(|r| r.contains("› deny")), "{at:?} {seen:#?}");
                    assert!(told != line.is_some() || width == 24, "{at:?} {seen:#?}");
                    assert!(told || line.is_some(), "{at:?} {seen:#?}");
                    assert!(there || line.is_some(), "{at:?} {seen:#?}");
                    let ends = |r: &String| crate::text::display_width(r) == usize::from(width);
                    assert!(line.is_none_or(ends), "{at:?} {seen:#?}");
                }
            }
        }
    };
    check(&m, true);
    let mut vs = ViewState::new(Mode::Fullscreen);
    assert!(!drawn(&m, &mut vs, 90, 39).iter().any(edge));
    assert!(!texts(&inline(&m, &vs, 90, 39, &ctx()).lines)
        .iter()
        .any(edge));

    m.apply(Op::Remove { id: 40 }).unwrap();
    check(&m, false);
    // in the conversation, which is at its end: seen only where that reaches up to it
    m.apply(Op::Update { id: 50, props: map(vec![("about_node", 20.into())]) })
        .unwrap();
    assert!(drawn(&m, &mut vs, 90, 39).iter().any(edge));
    assert!(!drawn(&m, &mut vs, 90, 200).iter().any(edge));
    m.apply(Op::Update { id: 50, props: map(vec![("about", Value::Nil)]) })
        .unwrap();
    assert!(!drawn(&m, &mut vs, 90, 39).iter().any(edge));
}

/// A batch cell titled "tool calls" with `n` calls (grep ×2, read, then edits), the second failed.
fn batch(m: &mut Model, id: NodeId, n: usize) {
    let props = map(vec![
        ("role", "tool".into()),
        ("batch", 3.into()),
        ("title", "tool calls".into()),
    ]);
    create(m, id, "cell", TRANSCRIPT, props);
    let names = ["grep", "read", "grep", "edit", "edit", "ls"];
    for (i, name) in names.iter().enumerate().take(n) {
        let kid = id + 1 + i as NodeId * 2;
        let status = if i == 1 { "error" } else { "ok" };
        let props = map(vec![
            ("role", "tool".into()),
            ("title", (*name).into()),
            ("status", status.into()),
            ("collapsed", true.into()),
            ("summary", format!("result {i}").as_str().into()),
        ]);
        create(m, kid, "cell", id, props);
        create(
            m,
            kid + 1,
            "text",
            kid,
            map(vec![("value", format!("output {i}").as_str().into())]),
        );
    }
}

#[test]
fn a_batch_is_invisible_under_its_threshold_and_folds_like_the_web_from_it() {
    let c = ctx().hinting(Some(21));
    let mut m = Model::new();
    batch(&mut m, 20, 2);
    let small = texts(&cell_parts(&m, 20, 60, &c).all());
    assert_eq!(
        small,
        vec![
            "✓ grep  ▸",
            "  ⎿  result 0  (ctrl+o to expand)",
            "",
            "✗ read  ▸",
            "  ⎿  result 1"
        ]
    );
    // The hint never breaks over the edge: without room for it the arrow says it alone.
    let narrow = texts(&cell_parts(&m, 20, 32, &c).all());
    assert_eq!((narrow[1].as_str(), narrow.len()), ("  ⎿  result 0", 5));

    let mut m = Model::new();
    batch(&mut m, 20, 6);
    let parts = cell_parts(&m, 20, 80, &c);
    let rows = texts(&parts.all());
    assert_eq!(rows.len(), 1, "folded to its header: {rows:?}");
    assert!(
        rows[0].starts_with("✗ 6 tool calls  grep ×2, edit ×2, read, ls  1 ✗  ▸"),
        "{rows:?}"
    );
    // the title is only the noun: an untitled group counts "items"
    let mut plain = Model::new();
    batch(&mut plain, 20, 6);
    let untitled = map(vec![("title", Value::Nil)]);
    plain.apply(Op::Update { id: 20, props: untitled }).unwrap();
    let rows = texts(&cell_parts(&plain, 20, 80, &c).all());
    assert!(rows[0].starts_with("✗ 6 items  grep ×2"), "{rows:?}");
    let about = map(vec![("summary", "app.py +12 −3".into())]);
    plain.apply(Op::Update { id: 20, props: about }).unwrap();
    let rows = texts(&cell_parts(&plain, 20, 80, &c).all());
    assert_eq!(rows, ["✗ 6 items  app.py +12 −3  1 ✗  ▸"], "a summary stands for the names");

    // opened: every call under it, each folded on its own and listed as a header
    m.toggle_open(20);
    let parts = cell_parts(&m, 20, 80, &c);
    assert_eq!(parts.heads.len(), 6, "one header per nested call");
    let rows = texts(&parts.all());
    assert!(rows[0].ends_with("▾"), "{rows:?}");
    assert_eq!(rows[1], "  ✓ grep  ▸");
    assert!(!rows.iter().any(|r| r.contains("output 0")));
    m.toggle_open(21);
    let rows = texts(&cell_parts(&m, 20, 80, &c).all());
    assert!(rows.iter().any(|r| r.contains("output 0")), "a nested call opens on its own");
}

#[test]
fn a_settling_dialog_loses_what_is_pressed_before_it_was_seen() {
    let mut m = Model::new();
    let ask = |m: &mut Model, id: NodeId| {
        let props = map(vec![("question", "Run it?".into()), ("default", true.into())]);
        create(m, id, "confirm", OVERLAYS, props);
    };
    let time = Duration::from_millis(300);
    ask(&mut m, 40);
    let mut vs = ViewState::new(Mode::Inline);
    vs.settle(40, time);
    let enter = || Input::Key { code: KeyCode::Enter, mods: KeyModifiers::NONE, pasted: false };
    let mut events = Vec::new();
    // not drawn yet, then drawn a moment ago
    handle_input(&mut m, &mut vs, enter(), &mut events);
    vs.track_settling(Instant::now());
    handle_input(&mut m, &mut vs, enter(), &mut events);
    assert!(events.is_empty(), "{events:?}");
    let ctrl_c =
        Input::Key { code: KeyCode::Char('c'), mods: KeyModifiers::CONTROL, pasted: false };
    assert_eq!(handle_input(&mut m, &mut vs, ctrl_c, &mut events), Outcome::Interrupt);

    // one opened over it is not concerned, and it takes keys once its time is over
    ask(&mut m, 50);
    handle_input(&mut m, &mut vs, enter(), &mut events);
    assert!(matches!(events.pop(), Some(Event::Submit { id: 50, .. })));
    m.apply(Op::Remove { id: 50 }).unwrap();
    vs.settling = Some((40, time, Instant::now().checked_sub(time)));
    handle_input(&mut m, &mut vs, enter(), &mut events);
    assert!(matches!(events.pop(), Some(Event::Submit { id: 40, .. })));
}

#[test]
fn one_folded_cell_says_how_to_open_it() {
    let c = ctx();
    let mut m = Model::new();
    let said = |m: &mut Model, id| {
        create(m, id, "cell", TRANSCRIPT, map(vec![("role", "user".into())]));
        m.apply(Op::Seal { id }).unwrap();
    };
    said(&mut m, 18);
    folded_tool(&mut m, 20);
    batch(&mut m, 30, 6);
    m.apply(Op::Seal { id: 30 }).unwrap();
    let mut vs = ViewState::new(Mode::Fullscreen);
    let hints = |m: &Model, vs: &mut ViewState| {
        let mut buf = Buffer::empty(Rect::new(0, 0, 90, 30));
        fullscreen(m, vs, &mut buf, &c);
        (0..30)
            .map(|y| (0..90).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .filter(|row| row.contains("ctrl+o"))
            .map(|row| row.trim().to_owned())
            .collect::<Vec<_>>()
    };

    // full screen: the newest, and the one before it no longer once another follows
    let rows = hints(&m, &mut vs);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].contains("6 tool calls"), "{rows:?}");
    said(&mut m, 50);
    folded_tool(&mut m, 60);
    assert_eq!(hints(&m, &mut vs), ["⎿  3 matches  (ctrl+o to expand)"]);
    m.toggle_open(60);
    let rows = hints(&m, &mut vs);
    assert!(
        rows.len() == 1 && rows[0].contains("6 tool calls"),
        "the newest folded: {rows:?}"
    );
    m.toggle_open(60);

    // inline a printed line stays: the first one of each turn
    let printed = texts(&take_flushable(&mut m, 90, &c, None));
    let rows: Vec<_> = printed.iter().filter(|l| l.contains("ctrl+o")).collect();
    assert_eq!(rows, ["  ⎿  3 matches  (ctrl+o to expand)"; 2], "{printed:?}");
    assert!(printed.iter().any(|l| l.contains("6 tool calls")));
}

#[test]
fn full_screen_hover_tints_navigation_opens_nested_calls_and_the_wheel_scrolls_boxes() {
    let c = ctx();
    let mut m = Model::new();
    batch(&mut m, 20, 3);
    let tool = map(vec![
        ("role", "tool".into()),
        ("title", "bash".into()),
        ("status", "ok".into()),
    ]);
    create(&mut m, 40, "cell", TRANSCRIPT, tool);
    create(&mut m, 41, "scroll", 40, map(vec![("height", 3.into())]));
    let log = (0..10)
        .map(|i| format!("log {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    create(&mut m, 42, "text", 41, map(vec![("value", log.as_str().into())]));
    for id in [20, 40] {
        m.apply(Op::Seal { id }).unwrap();
    }
    let mut vs = ViewState::new(Mode::Fullscreen);
    let draw = |m: &Model, vs: &mut ViewState| {
        let mut buf = Buffer::empty(Rect::new(0, 0, 60, 16));
        fullscreen(m, vs, &mut buf, &c);
        buf
    };
    let row_text = |buf: &Buffer, y: u16| (0..60).map(|x| buf[(x, y)].symbol()).collect::<String>();
    let mut events = Vec::new();

    // hover: the header under the pointer is tinted, and only a change redraws
    let buf = draw(&m, &mut vs);
    let (y, _, id) = vs.view(TRANSCRIPT).heads[0];
    assert_eq!(id, 20);
    assert!(handle_mouse(&mut m, &mut vs, MouseEventKind::Moved, 3, y, &mut events));
    assert!(!handle_mouse(&mut m, &mut vs, MouseEventKind::Moved, 5, y, &mut events));
    let buf2 = draw(&m, &mut vs);
    assert_ne!(buf[(2, y)].bg, buf2[(2, y)].bg, "tinted");

    // keyboard: ctrl+↑ focuses the last header (the batch), enter opens it, ↓ reaches a call
    let ctrl = KeyModifiers::CONTROL;
    let none = KeyModifiers::NONE;
    handle_input(&mut m, &mut vs, key(KeyCode::Up, ctrl), &mut events);
    assert_eq!(vs.nav, Some(20));
    handle_input(&mut m, &mut vs, key(KeyCode::Enter, none), &mut events);
    draw(&m, &mut vs);
    let mut walk = |code: KeyCode| {
        let mut events = Vec::new();
        (0..3)
            .map(|_| {
                handle_input(&mut m, &mut vs, key(code, none), &mut events);
                vs.nav.unwrap()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(walk(KeyCode::Down), [21, 23, 25], "the opened batch lists its calls");
    assert_eq!(walk(KeyCode::Up), [23, 21, 20]);
    handle_input(&mut m, &mut vs, key(KeyCode::Down, none), &mut events);
    handle_input(&mut m, &mut vs, key(KeyCode::Char(' '), none), &mut events);
    let buf = draw(&m, &mut vs);
    assert!(
        (0..16).any(|y| row_text(&buf, y).contains("output 0")),
        "the nested call opened"
    );
    assert!(events.is_empty(), "navigation keys never reached an input");
    handle_input(&mut m, &mut vs, key(KeyCode::Esc, none), &mut events);
    assert_eq!(vs.nav, None);

    // the wheel over the scroll box scrolls the box, not the transcript
    let buf = draw(&m, &mut vs);
    let (top, h, sid) = vs.view(TRANSCRIPT).boxes[0];
    assert_eq!((sid, h), (41, 4), "three rows and the hint");
    assert!((0..16).any(|y| row_text(&buf, y).contains("log 9")));
    let before = vs.view(TRANSCRIPT).scroll;
    assert!(handle_mouse(&mut m, &mut vs, MouseEventKind::ScrollUp, 4, top, &mut events));
    let buf = draw(&m, &mut vs);
    assert_eq!(vs.view(TRANSCRIPT).scroll, before);
    assert!((0..16).any(|y| row_text(&buf, y).contains("log 6")));
    assert!(!(0..16).any(|y| row_text(&buf, y).contains("log 9")), "the box moved up three");
    assert!((0..16).any(|y| row_text(&buf, y).contains("wheel scrolls in full screen")));

    // a box at its top cannot move: the wheel goes on to the transcript
    for _ in 0..3 {
        handle_mouse(&mut m, &mut vs, MouseEventKind::ScrollUp, 4, top, &mut events);
    }
    assert!(
        vs.view(TRANSCRIPT).scroll > before,
        "the transcript scrolled once the box could not"
    );

    // a navigated header that goes away ends navigation; toggling a removed id is a no-op
    vs.view(TRANSCRIPT).scroll = 0;
    handle_input(&mut m, &mut vs, key(KeyCode::Up, ctrl), &mut events);
    let nav = vs.nav.unwrap();
    m.apply(Op::Remove { id: nav }).unwrap();
    draw(&m, &mut vs);
    assert_eq!(vs.nav, None);
    m.toggle_open(nav);
    assert!(!m.is_open(nav));
}

#[test]
fn the_caret_of_an_input_in_a_scrolled_box_follows_the_window() {
    let mut m = Model::new();
    create(&mut m, 60, "scroll", OVERLAYS, map(vec![("height", 3.into())]));
    let log = (0..6)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    create(&mut m, 61, "text", 60, map(vec![("value", log.as_str().into())]));
    create(&mut m, 62, "prompt", 60, map(vec![("question", "Q".into())]));
    let mut cursor = None;
    let lines = super::render::node_lines(&m, 60, 40, &ctx(), Some(62), &mut cursor);
    let rows = texts(&lines);
    // tail-following: line 5, the question, the input row, then the hint
    let (r, _) = cursor.expect("the caret is inside the window");
    assert!(rows[r as usize].starts_with('›'), "{rows:#?} caret row {r}");
}

#[test]
fn ctrl_home_and_ctrl_end_jump_the_full_screen_transcript_past_a_focused_input() {
    let mut m = chat();
    let body = (0..40).map(|i| format!("line {i}\n")).collect::<String>();
    m.apply(Op::Append { id: 23, data: body.as_str().into() })
        .unwrap();
    create(&mut m, 40, "composer", BOTTOM, Value::Map(vec![]));
    let mut vs = ViewState::new(Mode::Fullscreen);
    vs.focus = Some(40);
    let c = ctx();
    let draw = |m: &Model, vs: &mut ViewState| {
        let mut buf = Buffer::empty(Rect::new(0, 0, 40, 10));
        fullscreen(m, vs, &mut buf, &c);
        (0..10)
            .map(|y| (0..40).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let ctrl = KeyModifiers::CONTROL;
    let mut events = Vec::new();

    handle_input(&mut m, &mut vs, key(KeyCode::Home, ctrl), &mut events);
    let top = draw(&m, &mut vs);
    assert!(top.contains("line 0") && top.contains("ctrl+end"), "{top}");
    assert!(vs.view(TRANSCRIPT).scroll > 0);
    let mut buf = Buffer::empty(Rect::new(0, 0, 40, 10));
    fullscreen(&m, &mut vs, &mut buf, &c);
    let selected = crate::text::theme::selection_bg().bg.unwrap();
    assert!(
        buf.content().iter().all(|cell| cell.bg != selected),
        "the keys are in the input"
    );

    handle_input(&mut m, &mut vs, key(KeyCode::End, ctrl), &mut events);
    let bottom = draw(&m, &mut vs);
    assert_eq!(vs.view(TRANSCRIPT).scroll, 0);
    assert!(bottom.contains("line 39") && !bottom.contains("line 0 "), "{bottom}");
    assert!(events.is_empty(), "the composer never saw the keys");
}

#[test]
fn full_screen_clicks_open_one_folded_cell_and_ctrl_o_opens_all() {
    let mut m = Model::new();
    folded_tool(&mut m, 20);
    folded_tool(&mut m, 30);
    let mut vs = ViewState::new(Mode::Fullscreen);
    let c = ctx();
    let draw = |m: &Model, vs: &mut ViewState| {
        let mut buf = Buffer::empty(Rect::new(0, 0, 50, 12));
        fullscreen(m, vs, &mut buf, &c);
        (0..12)
            .map(|y| {
                (0..50)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect::<Vec<_>>()
    };

    let rows = draw(&m, &mut vs);
    let second = rows.iter().rposition(|r| r == "◆ grep  ▸").unwrap() as u16;
    assert_eq!(rows.iter().filter(|r| r.contains("rg pattern")).count(), 0);

    let mut events = Vec::new();
    assert!(click(&mut m, &mut vs, 2, second, &mut events));
    let rows = draw(&m, &mut vs);
    assert_eq!(rows.iter().filter(|r| r.contains("rg pattern")).count(), 1, "{rows:#?}");
    click(&mut m, &mut vs, 2, 11, &mut events);
    assert_eq!(draw(&m, &mut vs), rows, "a click off any header does nothing");

    vs.expand_all = true;
    let rows = draw(&m, &mut vs);
    assert_eq!(
        rows.iter().filter(|r| r.contains("rg pattern")).count(),
        1,
        "a clicked cell stays the opposite of expand_all: {rows:#?}"
    );

    let mut inline_vs = ViewState::new(Mode::Inline);
    let inline_click = click(&mut m, &mut inline_vs, 2, second, &mut events);
    assert!(!inline_click, "inline mode has no transcript mouse");
}

#[test]
fn keys_go_to_the_composer_until_an_overlay_opens_and_esc_closes_it() {
    let mut m = Model::new();
    create(&mut m, 40, "composer", BOTTOM, Value::Map(vec![]));
    let mut vs = ViewState::new(Mode::Inline);
    let mut events = Vec::new();

    for c in "ok".chars() {
        handle_input(&mut m, &mut vs, key(KeyCode::Char(c), KeyModifiers::NONE), &mut events);
    }
    handle_input(&mut m, &mut vs, key(KeyCode::Enter, KeyModifiers::NONE), &mut events);
    assert_eq!(events, vec![Event::Submit { id: 40, value: "ok".into() }]);

    events.clear();
    let items = Value::Array(vec!["a".into(), "b".into()]);
    create(&mut m, 50, "picker", OVERLAYS, map(vec![("items", items)]));
    for k in [KeyCode::Down, KeyCode::Enter, KeyCode::Esc] {
        handle_input(&mut m, &mut vs, key(k, KeyModifiers::NONE), &mut events);
    }
    let picked = Event::Select { id: 50, index: 1, value: "b".into() };
    let closed = Event::Close { id: 50, reason: "escape".into() };
    assert_eq!(events, vec![picked, closed]);
}

#[test]
fn typing_past_an_open_dialog_reaches_the_input_and_returns_after_submit() {
    let mut m = Model::new();
    create(&mut m, 40, "composer", BOTTOM, Value::Map(vec![]));
    let actions = Value::Array(vec!["yes".into(), "no".into()]);
    create(
        &mut m,
        50,
        "card",
        OVERLAYS,
        map(vec![("title", "Run?".into()), ("actions", actions)]),
    );
    let mut vs = ViewState::new(Mode::Inline);
    let mut events = Vec::new();
    let press = |m: &mut Model, vs: &mut ViewState, ev: &mut Vec<Event>, k: KeyCode| {
        handle_input(m, vs, key(k, KeyModifiers::NONE), ev)
    };

    press(&mut m, &mut vs, &mut events, KeyCode::Right);
    assert_eq!(input_target(&m, &vs), Some(50), "the dialog has the keys");
    for c in "/tasks".chars() {
        press(&mut m, &mut vs, &mut events, KeyCode::Char(c));
    }
    assert!(events.is_empty(), "typing answers nothing: {events:?}");
    let screen = inline(&m, &vs, 40, 20, &ctx());
    let shown = texts(&screen.lines);
    assert!(shown.contains(&"› /tasks".to_owned()), "{shown:#?}");
    assert!(
        shown
            .iter()
            .any(|l| l.contains("tab returns to this dialog")),
        "{shown:#?}"
    );
    assert_eq!(screen.cursor, Some((shown.len() as u16 - 1, 8)), "the caret is in the input");

    press(&mut m, &mut vs, &mut events, KeyCode::Enter);
    assert_eq!(events, vec![Event::Submit { id: 40, value: "/tasks".into() }]);
    events.clear();
    press(&mut m, &mut vs, &mut events, KeyCode::Enter);
    let chose = Event::Select { id: 50, index: 1, value: "no".into() };
    assert_eq!(events, vec![chose], "after the submit, keys are the dialog's again");

    events.clear();
    press(&mut m, &mut vs, &mut events, KeyCode::Char('x'));
    press(&mut m, &mut vs, &mut events, KeyCode::Esc);
    assert!(events.is_empty(), "esc in the input returns to the dialog, closing nothing");
    press(&mut m, &mut vs, &mut events, KeyCode::Esc);
    assert_eq!(events, vec![Event::Close { id: 50, reason: "escape".into() }]);
}

#[test]
fn down_steps_from_the_input_to_a_button_and_typing_steps_back() {
    let mut m = Model::new();
    create(&mut m, 40, "composer", BOTTOM, Value::Map(vec![]));
    create(&mut m, 41, "button", BOTTOM, map(vec![("label", "tasks".into())]));
    let mut vs = ViewState::new(Mode::Inline);
    let mut events = Vec::new();
    let mut press = |m: &mut Model, vs: &mut ViewState, k: KeyCode| {
        handle_input(m, vs, key(k, KeyModifiers::NONE), &mut events)
    };

    press(&mut m, &mut vs, KeyCode::Down);
    assert_eq!(input_target(&m, &vs), Some(41));
    press(&mut m, &mut vs, KeyCode::Up);
    assert_eq!(input_target(&m, &vs), Some(40));
    press(&mut m, &mut vs, KeyCode::Down);
    press(&mut m, &mut vs, KeyCode::Char('h'));
    assert_eq!(input_target(&m, &vs), Some(40), "typing returns to the input");
    press(&mut m, &mut vs, KeyCode::Down);
    press(&mut m, &mut vs, KeyCode::Enter);
    assert_eq!(events, vec![Event::Select { id: 41, index: 0, value: "tasks".into() }]);
}

#[test]
fn a_click_on_an_inline_dialog_reaches_the_row_it_landed_on() {
    let mut m = Model::new();
    create(&mut m, 40, "composer", BOTTOM, Value::Map(vec![]));
    let items = Value::Array(vec!["alpha".into(), "beta".into()]);
    create(&mut m, 50, "picker", OVERLAYS, map(vec![("items", items)]));
    let mut vs = ViewState::new(Mode::Inline);
    let screen = inline(&m, &vs, 40, 20, &ctx());
    let rows = texts(&screen.lines);
    let beta = rows.iter().position(|r| r.contains("  beta ")).unwrap() as u16;

    // the viewport starts at screen row 3
    vs.overlay_hit = screen.overlay.map(|(id, r, c, w, h)| (id, 3 + r, c, w, h));
    let mut events = Vec::new();
    assert!(!click(&mut m, &mut vs, 0, 3 + beta, &mut events), "the gutter");
    assert!(click(&mut m, &mut vs, 4, 3 + beta, &mut events));
    assert_eq!(events, vec![Event::Select { id: 50, index: 1, value: "beta".into() }]);

    // typed away from the dialog: a click on the input below it leaves the keys in the input
    events.clear();
    handle_input(&mut m, &mut vs, key(KeyCode::Char('é'), KeyModifiers::NONE), &mut events);
    handle_input(&mut m, &mut vs, key(KeyCode::Esc, KeyModifiers::NONE), &mut events);
    vs.overlay_blur = Some(50);
    let input_row = 3 + rows.len() as u16 - 1;
    assert!(!click(&mut m, &mut vs, 4, input_row, &mut events));
    assert_eq!(vs.overlay_blur, Some(50));
}

#[test]
fn down_from_a_dialog_that_does_not_use_it_moves_to_the_input() {
    let mut m = Model::new();
    create(&mut m, 40, "composer", BOTTOM, Value::Map(vec![]));
    create(&mut m, 41, "button", BOTTOM, map(vec![("label", "tasks".into())]));
    let actions = Value::Array(vec!["yes".into(), "no".into()]);
    create(&mut m, 50, "card", OVERLAYS, map(vec![("actions", actions)]));
    let mut vs = ViewState::new(Mode::Inline);
    let mut events = Vec::new();

    handle_input(&mut m, &mut vs, key(KeyCode::Down, KeyModifiers::NONE), &mut events);
    assert_eq!(input_target(&m, &vs), Some(50), "↓ goes to the last button");
    handle_input(&mut m, &mut vs, key(KeyCode::Down, KeyModifiers::NONE), &mut events);
    assert_eq!(input_target(&m, &vs), Some(40), "↓ leaves the dialog");
    handle_input(&mut m, &mut vs, key(KeyCode::Down, KeyModifiers::NONE), &mut events);
    assert_eq!(input_target(&m, &vs), Some(41), "and keeps stepping down");
    handle_input(&mut m, &mut vs, key(KeyCode::Tab, KeyModifiers::NONE), &mut events);
    assert_eq!(input_target(&m, &vs), Some(50), "tab returns to the dialog");
    assert!(events.is_empty(), "{events:?}");
}

#[test]
fn a_dialog_under_a_closed_child_gets_its_keys_back() {
    let mut m = Model::new();
    create(&mut m, 40, "composer", BOTTOM, Value::Map(vec![]));
    let actions = Value::Array(vec!["ok".into()]);
    create(&mut m, 50, "card", OVERLAYS, map(vec![("actions", actions.clone())]));
    let mut vs = ViewState::new(Mode::Inline);
    let mut events = Vec::new();
    handle_input(&mut m, &mut vs, key(KeyCode::Char('x'), KeyModifiers::NONE), &mut events);
    assert_eq!(vs.overlay_blur, Some(50), "typed away from the dialog");

    create(&mut m, 60, "card", OVERLAYS, map(vec![("actions", actions)]));
    handle_input(&mut m, &mut vs, key(KeyCode::Enter, KeyModifiers::NONE), &mut events);
    m.apply(Op::Remove { id: 60 }).unwrap();
    events.clear();
    handle_input(&mut m, &mut vs, key(KeyCode::Enter, KeyModifiers::NONE), &mut events);
    let answered = Event::Select { id: 50, index: 0, value: "ok".into() };
    assert_eq!(events, vec![answered], "the first key after the child closes is the parent's");
}

#[test]
fn typing_on_a_button_prefers_the_bottom_input_over_a_live_card() {
    let mut m = Model::new();
    let actions = Value::Array(vec!["a".into(), "b".into()]);
    create(&mut m, 30, "card", LIVE, map(vec![("actions", actions)]));
    create(&mut m, 40, "composer", BOTTOM, Value::Map(vec![]));
    create(&mut m, 41, "button", BOTTOM, map(vec![("label", "tasks".into())]));
    let mut vs = ViewState::new(Mode::Inline);
    vs.focus = Some(41);
    let mut events = Vec::new();
    handle_input(&mut m, &mut vs, key(KeyCode::Char('1'), KeyModifiers::NONE), &mut events);
    assert!(events.is_empty(), "the live card's shortcut did not fire: {events:?}");
    assert_eq!(vs.focus, Some(40));
}

#[test]
fn bound_chords_become_actions_and_ctrl_keys_have_builtin_meanings() {
    let mut m = Model::new();
    let mut vs = ViewState::new(Mode::Inline);
    vs.bindings
        .push((Chord::parse("ctrl+k").unwrap(), "palette".into()));
    let mut events = Vec::new();
    let ctrl = KeyModifiers::CONTROL;

    let out = handle_input(&mut m, &mut vs, key(KeyCode::Char('K'), ctrl), &mut events);
    assert_eq!(out, Outcome::Redraw);
    assert_eq!(events, vec![Event::Action { name: "palette".into(), focus: None }]);

    let t = handle_input(&mut m, &mut vs, key(KeyCode::Char('t'), ctrl), &mut events);
    assert_eq!(t, Outcome::ToggleMode);
    events.clear();
    handle_input(&mut m, &mut vs, key(KeyCode::Esc, KeyModifiers::NONE), &mut events);
    assert_eq!(events, vec![Event::Action { name: "escape".into(), focus: None }]);
    let o = handle_input(&mut m, &mut vs, key(KeyCode::Char('o'), ctrl), &mut events);
    assert_eq!(o, Outcome::ExpandAll);
    let c = handle_input(&mut m, &mut vs, key(KeyCode::Char('c'), ctrl), &mut events);
    assert_eq!(c, Outcome::Interrupt);
    assert!(Chord::parse("hyper+x").is_none());
}

#[test]
fn tab_reaches_a_control_in_an_open_reply_and_esc_gives_the_keys_back() {
    let mut m = Model::new();
    create(&mut m, 40, "composer", BOTTOM, Value::Map(vec![]));
    create(&mut m, 50, "cell", TRANSCRIPT, map(vec![("role", "assistant".into())]));
    let slider = map(vec![
        ("control", "slider".into()),
        ("value", 1.into()),
        ("max", 9.into()),
    ]);
    create(&mut m, 51, "field", 50, slider);
    let mut vs = ViewState::new(Mode::Inline);
    let mut events = Vec::new();
    let press = |m: &mut Model, vs: &mut ViewState, k: KeyCode, events: &mut Vec<Event>| {
        handle_input(m, vs, key(k, KeyModifiers::NONE), events)
    };

    press(&mut m, &mut vs, KeyCode::Tab, &mut events);
    assert_eq!(input_target(&m, &vs), Some(51), "tab wraps to the form");
    press(&mut m, &mut vs, KeyCode::Right, &mut events);
    // the control draws as focused (its key hint) though it sits inside a cell
    let ctx = ctx().with_focus(input_target(&m, &vs));
    let rows = texts(&cell_parts(&m, 50, 60, &ctx).all());
    assert!(rows[0].starts_with("● 2  ━") && rows[0].ends_with("0–9  ←/→"), "{rows:?}");
    press(&mut m, &mut vs, KeyCode::Esc, &mut events);
    assert_eq!(input_target(&m, &vs), Some(40), "esc: back to the input");
    assert_eq!(events, vec![Event::Change { id: 51, value: 2.into() }], "no escape action");

    // once the reply is sealed its controls are static: tab no longer reaches them
    m.apply(Op::Seal { id: 50 }).unwrap();
    press(&mut m, &mut vs, KeyCode::Tab, &mut events);
    assert_eq!(input_target(&m, &vs), Some(40));
}

#[test]
fn a_click_on_a_control_in_an_open_full_screen_reply_reaches_it() {
    let mut m = Model::new();
    create(&mut m, 40, "composer", BOTTOM, Value::Map(vec![]));
    create(&mut m, 50, "cell", TRANSCRIPT, map(vec![("role", "assistant".into())]));
    create(&mut m, 51, "markdown", 50, map(vec![("source", "pick one".into())]));
    let segments = Value::Array(vec![
        map(vec![("label", "Start".into()), ("value", "start".into())]),
        map(vec![("label", "Reset".into()), ("value", "reset".into())]),
    ]);
    create(&mut m, 52, "button", 50, map(vec![("segments", segments)]));
    let mut vs = ViewState::new(Mode::Fullscreen);
    let mut buf = Buffer::empty(Rect::new(0, 0, 60, 12));
    fullscreen(&m, &mut vs, &mut buf, &ctx());
    let row = (0..12u16)
        .find(|&y| {
            (0..60u16)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
                .contains("Reset")
        })
        .expect("the button is drawn");
    let line: String = (0..60u16).map(|x| buf[(x, row)].symbol()).collect();
    let col = line.find("Reset").unwrap() as u16;

    let mut events = Vec::new();
    click(&mut m, &mut vs, col + 1, row, &mut events);
    assert!(
        events.iter().any(
            |e| matches!(e, Event::Select { id: 52, value, .. } if *value == Value::from("reset"))
        ),
        "{events:?}"
    );

    // a sealed reply's controls are static: the same click selects nothing
    m.apply(Op::Seal { id: 50 }).unwrap();
    fullscreen(&m, &mut vs, &mut buf, &ctx());
    events.clear();
    click(&mut m, &mut vs, col + 1, row, &mut events);
    assert!(!events.iter().any(|e| matches!(e, Event::Select { .. })), "{events:?}");
}

#[test]
fn a_click_reaches_a_control_in_columns_and_the_labels_of_tabs_in_a_reply() {
    let mut m = Model::new();
    create(&mut m, 40, "composer", BOTTOM, Value::Map(vec![]));
    create(&mut m, 50, "cell", TRANSCRIPT, map(vec![("role", "assistant".into())]));
    let button = |l: &str| map(vec![("label", l.into())]);
    // three to a band: the last wraps under the first
    create(&mut m, 51, "columns", 50, map(vec![("pack", true.into()), ("gap", 2.into())]));
    create(&mut m, 52, "text", 51, map(vec![("value", "aaaaaaaaaa".into())]));
    create(&mut m, 53, "button", 51, button("[ go ]"));
    create(&mut m, 54, "text", 51, map(vec![("value", "bbbbbbbbbb".into())]));
    create(&mut m, 55, "button", 51, button("[ stay ]"));
    create(
        &mut m,
        60,
        "columns",
        50,
        map(vec![
            ("count", 2.into()),
            ("rule", true.into()),
            ("min_width", 9.into()),
        ]),
    );
    create(&mut m, 61, "text", 60, map(vec![("value", "left".into())]));
    create(&mut m, 62, "button", 60, button("[ right ]"));
    let labels = Value::Array(vec!["One".into(), "Two".into()]);
    create(&mut m, 70, "tabs", 50, map(vec![("labels", labels)]));
    let mut vs = ViewState::new(Mode::Fullscreen);
    let mut buf = Buffer::empty(Rect::new(0, 0, 36, 12));
    fullscreen(&m, &mut vs, &mut buf, &ctx());
    let rows: Vec<String> = (0..12u16)
        .map(|y| (0..36u16).map(|x| buf[(x, y)].symbol()).collect())
        .collect();
    assert!(
        rows.iter()
            .any(|r| r.contains("left            │ [ right ]")),
        "{rows:#?}"
    );
    let mut hit = |word: &str| {
        let y = rows
            .iter()
            .position(|r| r.contains(word))
            .unwrap_or_else(|| panic!("{word}"));
        let x = rows[y][..rows[y].find(word).unwrap()].chars().count();
        let mut events = Vec::new();
        click(&mut m, &mut vs, x as u16 + 1, y as u16, &mut events);
        events
            .into_iter()
            .filter_map(|e| match e {
                Event::Select { id, .. } | Event::Change { id, .. } => Some(id),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    for (word, id) in [("go", 53), ("stay", 55), ("right", 62), ("Two", 70)] {
        assert_eq!(hit(word), vec![id], "{word}");
    }
    for word in ["aaaa", "bbbb", "left"] {
        assert!(hit(word).is_empty(), "{word} is no control");
    }
}

#[test]
fn columns_sit_side_by_side_pack_or_stack_and_tabs_show_one_pane() {
    let mut m = Model::new();
    let text = |v: &str| map(vec![("value", v.into())]);
    create(&mut m, 60, "columns", TRANSCRIPT, map(vec![("count", 2.into())]));
    create(&mut m, 61, "text", 60, text("left"));
    create(&mut m, 62, "text", 60, text("right"));
    let mut sink = None;
    let rows = texts(&super::render::node_lines(&m, 60, 40, &ctx(), None, &mut sink));
    // two columns of (40 - 3) / 2 = 18: "left" padded to 18, the gap of 3, then "right"
    assert_eq!(rows, vec![format!("left{}right", " ".repeat(14 + 3))]);
    // too narrow for two 16-wide columns: they stack
    let rows = texts(&super::render::node_lines(&m, 60, 30, &ctx(), None, &mut sink));
    assert_eq!(rows, vec!["left", "right"]);

    // packed: each child at its own width, wrapping when the row is full
    create(
        &mut m,
        70,
        "columns",
        TRANSCRIPT,
        map(vec![("pack", true.into()), ("gap", 2.into())]),
    );
    for (i, word) in ["[live]", "[v2]", "[beta]"].iter().enumerate() {
        create(&mut m, 71 + i as NodeId, "text", 70, text(word));
    }
    let rows = texts(&super::render::node_lines(&m, 70, 40, &ctx(), None, &mut sink));
    assert_eq!(rows, vec!["[live]  [v2]  [beta]"]);
    let rows = texts(&super::render::node_lines(&m, 70, 14, &ctx(), None, &mut sink));
    assert_eq!(rows, vec!["[live]  [v2]", "[beta]"]);

    let labels = Value::Array(vec!["One".into(), "Two".into()]);
    create(
        &mut m,
        80,
        "tabs",
        TRANSCRIPT,
        map(vec![("labels", labels), ("active", 1.into())]),
    );
    create(&mut m, 81, "text", 80, text("pane one"));
    create(&mut m, 82, "text", 80, text("pane two"));
    let rows = texts(&super::render::node_lines(&m, 80, 40, &ctx(), None, &mut sink));
    assert_eq!(rows, vec![" One │ Two ", "pane two"], "only the active pane");
    // a control in a closed tab cannot take the keys
    let labels = Value::Array(vec!["A".into(), "B".into()]);
    create(
        &mut m,
        90,
        "tabs",
        TRANSCRIPT,
        map(vec![("labels", labels), ("active", 1.into())]),
    );
    create(&mut m, 91, "stack", 90, Value::Map(vec![]));
    create(&mut m, 92, "stack", 90, Value::Map(vec![]));
    create(&mut m, 83, "field", 91, map(vec![("control", "toggle".into())]));
    create(&mut m, 84, "field", 92, map(vec![("control", "toggle".into())]));
    assert!(m.hidden(83) && !m.hidden(84));
    let mut vs = ViewState::new(Mode::Inline);
    vs.focus = Some(83);
    assert_ne!(input_target(&m, &vs), Some(83));
}

#[test]
fn a_link_in_full_screen_highlights_under_the_pointer_and_a_click_reports_its_url() {
    let mut m = Model::new();
    create(
        &mut m,
        100,
        "markdown",
        TRANSCRIPT,
        map(vec![("source", "see [docs](https://a.io/d) now".into())]),
    );
    let mut vs = ViewState::new(Mode::Fullscreen);
    let mut buf = Buffer::empty(Rect::new(0, 0, 40, 6));
    fullscreen(&m, &mut vs, &mut buf, &ctx());
    vs.link_hits = super::link_hits(&buf);
    let &(row, x0, x1, _) = vs.link_hits.first().expect("a link was drawn");
    assert_eq!(x1 - x0, 4, "the four cells of `docs`");

    // the pointer over the link highlights it; moving off clears it
    let mut none = Vec::new();
    assert!(handle_mouse(&mut m, &mut vs, MouseEventKind::Moved, x0 + 1, row, &mut none));
    let id = vs.link_hover.expect("the link under the pointer");
    super::hover_link(&mut buf, &vs.link_hits, id);
    assert!(buf[(x0, row)]
        .modifier
        .contains(ratatui::style::Modifier::BOLD));
    assert!(!buf[(x1 + 1, row)]
        .modifier
        .contains(ratatui::style::Modifier::BOLD));
    assert!(handle_mouse(&mut m, &mut vs, MouseEventKind::Moved, x1 + 2, row, &mut none));
    assert_eq!(vs.link_hover, None);

    let mut events = Vec::new();
    let press = MouseEventKind::Down(MouseButton::Left);
    let release = MouseEventKind::Up(MouseButton::Left);
    handle_mouse(&mut m, &mut vs, press, x0 + 1, row, &mut events);
    handle_mouse(&mut m, &mut vs, release, x0 + 1, row, &mut events);
    assert_eq!(events, vec![Event::Link { url: "https://a.io/d".into() }]);
    // off the link, and a drag over it, report nothing
    events.clear();
    handle_mouse(&mut m, &mut vs, press, x1 + 2, row, &mut events);
    handle_mouse(&mut m, &mut vs, release, x1 + 2, row, &mut events);
    handle_mouse(&mut m, &mut vs, press, x0, row, &mut events);
    handle_mouse(&mut m, &mut vs, MouseEventKind::Drag(MouseButton::Left), x1, row, &mut events);
    handle_mouse(&mut m, &mut vs, release, x1, row, &mut events);
    assert!(events.is_empty(), "{events:?}");
}

#[test]
fn ctrl_f_finds_in_the_full_screen_transcript_and_steps_between_matches() {
    let mut m = chat();
    let body = (0..40)
        .map(|i| {
            if i % 10 == 3 {
                format!("needle {i}\n")
            } else {
                format!("line {i}\n")
            }
        })
        .collect::<String>();
    m.apply(Op::Append { id: 23, data: body.as_str().into() })
        .unwrap();
    create(&mut m, 40, "composer", BOTTOM, Value::Map(vec![]));
    let mut vs = ViewState::new(Mode::Fullscreen);
    vs.focus = Some(40);
    let c = ctx();
    let draw = |m: &Model, vs: &mut ViewState| {
        let mut buf = Buffer::empty(Rect::new(0, 0, 50, 12));
        let caret = fullscreen(m, vs, &mut buf, &c);
        let text = (0..12)
            .map(|y| (0..50).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        (text, caret)
    };
    let mut events = Vec::new();
    let none = KeyModifiers::NONE;
    handle_input(&mut m, &mut vs, key(KeyCode::Char('f'), KeyModifiers::CONTROL), &mut events);
    for ch in "needle".chars() {
        handle_input(&mut m, &mut vs, key(KeyCode::Char(ch), none), &mut events);
    }
    let (screen, caret) = draw(&m, &mut vs);
    assert!(screen.contains("find: needle  4/4"), "{screen}");
    assert!(screen.contains("needle 33"), "the newest match is in view: {screen}");
    let caret_row = caret.map(|(_, y)| y as usize);
    assert!(caret_row.is_some_and(|y| screen.lines().nth(y).unwrap().contains("find:")));
    // older matches
    for _ in 0..3 {
        handle_input(&mut m, &mut vs, key(KeyCode::Enter, none), &mut events);
    }
    let (screen, _) = draw(&m, &mut vs);
    assert!(screen.contains("1/4") && screen.contains("needle 3 "), "{screen}");
    handle_input(&mut m, &mut vs, key(KeyCode::Down, none), &mut events);
    let (screen, _) = draw(&m, &mut vs);
    assert!(screen.contains("2/4") && screen.contains("needle 13"), "{screen}");
    assert!(events.is_empty(), "the composer never saw the keys: {events:?}");
    handle_input(&mut m, &mut vs, key(KeyCode::Esc, none), &mut events);
    let (screen, _) = draw(&m, &mut vs);
    assert!(!screen.contains("find:"));
}

#[test]
fn a_cell_with_actions_is_navigable_and_its_keys_become_actions() {
    let mut m = Model::new();
    let actions = Value::Array(vec![map(vec![
        ("key", "c".into()),
        ("label", "copy".into()),
        ("value", "copy".into()),
    ])]);
    create(
        &mut m,
        20,
        "cell",
        TRANSCRIPT,
        map(vec![("role", "user".into()), ("actions", actions)]),
    );
    create(&mut m, 21, "text", 20, map(vec![("value", "hello".into())]));
    m.apply(Op::Seal { id: 20 }).unwrap();
    create(&mut m, 40, "composer", BOTTOM, Value::Map(vec![]));
    let mut vs = ViewState::new(Mode::Fullscreen);
    vs.focus = Some(40);
    let c = ctx();
    let mut buf = Buffer::empty(Rect::new(0, 0, 40, 8));
    fullscreen(&m, &mut vs, &mut buf, &c);
    let mut events = Vec::new();
    handle_input(&mut m, &mut vs, key(KeyCode::Up, KeyModifiers::CONTROL), &mut events);
    assert_eq!(vs.nav, Some(20));
    let mut buf = Buffer::empty(Rect::new(0, 0, 40, 8));
    fullscreen(&m, &mut vs, &mut buf, &c);
    let screen: String = (0..8)
        .map(|y| (0..40).map(|x| buf[(x, y)].symbol()).collect::<String>() + "\n")
        .collect();
    assert!(screen.contains("c copy"), "{screen}");
    handle_input(&mut m, &mut vs, key(KeyCode::Char('c'), KeyModifiers::NONE), &mut events);
    assert_eq!(events, vec![Event::Action { name: "copy".into(), focus: Some(20) }]);
}

#[test]
fn the_keys_of_a_picked_message_do_not_cover_it() {
    let mut m = Model::new();
    let copy = map(vec![("key", "c".into()), ("label", "copy".into())]);
    let last = 20 + 2 * 11;
    for id in (20..=last).step_by(2) {
        let actions = Value::Array(vec![copy.clone()]);
        let props = map(vec![("role", "user".into()), ("actions", actions)]);
        create(&mut m, id, "cell", TRANSCRIPT, props);
        create(&mut m, id + 1, "text", id, map(vec![("value", format!("said {id}").into())]));
        m.apply(Op::Seal { id }).unwrap();
    }
    create(&mut m, 90, "composer", BOTTOM, Value::Map(vec![]));
    let mut vs = ViewState::new(Mode::Fullscreen);
    vs.focus = Some(90);
    drawn(&m, &mut vs, 40, 8);
    let mut events = Vec::new();
    handle_input(&mut m, &mut vs, key(KeyCode::Up, KeyModifiers::CONTROL), &mut events);
    for _ in 0..12 {
        let id = vs.nav.expect("a message is picked");
        let screen = drawn(&m, &mut vs, 40, 8).join("\n");
        assert!(screen.contains("c copy"), "{screen}");
        assert!(screen.contains(&format!("said {id}")), "{id} is covered:\n{screen}");
        handle_input(&mut m, &mut vs, key(KeyCode::Up, KeyModifiers::NONE), &mut events);
    }
}

/// A composer, and a card held over it that offers `deny` first.
fn held() -> (Model, ViewState) {
    let mut m = Model::new();
    create(&mut m, 30, "composer", BOTTOM, map(vec![]));
    let mut vs = ViewState::new(Mode::Inline);
    hold_card(&mut m, 40, "Run it?");
    vs.track_held(&m, Instant::now() - Duration::from_secs(1));
    (m, vs)
}

fn hold_card(m: &mut Model, id: NodeId, title: &str) {
    let actions = Value::Array(vec!["allow".into(), "deny".into()]);
    let props = map(vec![
        ("title", title.into()),
        ("actions", actions),
        ("default", "deny".into()),
        ("dock", "input".into()),
    ]);
    create(m, id, "card", OVERLAYS, props);
    m.apply(Op::Hold { id }).unwrap();
}

fn press(m: &mut Model, vs: &mut ViewState, code: KeyCode) -> Vec<Event> {
    let mut events = Vec::new();
    handle_input(m, vs, key(code, KeyModifiers::NONE), &mut events);
    events
}

#[test]
fn a_held_dialog_takes_no_key_and_the_input_keeps_its_place() {
    let (mut m, mut vs) = held();
    let screen = texts(&inline(&m, &vs, 40, 30, &ctx()).lines).join("\n");
    assert!(screen.contains("! 1 waiting · f2 to answer"), "{screen}");
    assert!(screen.contains("Run it?"), "{screen}");

    let mut events = Vec::new();
    for c in "1y2".chars() {
        events.extend(press(&mut m, &mut vs, KeyCode::Char(c)));
    }
    handle_input(&mut m, &mut vs, Input::Paste("2".into()), &mut events);
    events.extend(press(&mut m, &mut vs, KeyCode::Tab));
    events.extend(press(&mut m, &mut vs, KeyCode::Enter));
    assert!(events.iter().all(|e| !matches!(e, Event::Select { .. })), "{events:?}");
    let sent =
        |e: &Event| matches!(e, Event::Submit { id: 30, value } if value.as_str() == Some("1y22"));
    assert!(events.iter().any(sent), "{events:?}");
    assert_eq!(m.held().collect::<Vec<_>>(), [40]);
}

#[test]
fn the_answer_key_opens_it_on_its_default_and_esc_holds_it_again() {
    let (mut m, mut vs) = held();
    press(&mut m, &mut vs, KeyCode::Char('d'));
    assert!(press(&mut m, &mut vs, KeyCode::F(2)).is_empty());
    assert_eq!(m.top_overlay(), Some(40));

    assert!(press(&mut m, &mut vs, KeyCode::Esc).is_empty(), "held again, not closed");
    assert_eq!((m.top_overlay(), m.held().next()), (None, Some(40)));
    press(&mut m, &mut vs, KeyCode::Char('e'));

    press(&mut m, &mut vs, KeyCode::F(2));
    let answer = press(&mut m, &mut vs, KeyCode::Enter);
    assert!(
        matches!(&answer[..], [Event::Select { id: 40, value, .. }] if value.as_str() == Some("deny"))
    );
    m.apply(Op::Remove { id: 40 }).unwrap();
    let submitted = press(&mut m, &mut vs, KeyCode::Enter);
    assert!(
        submitted.contains(&Event::Submit { id: 30, value: "de".into() }),
        "the draft stayed: {submitted:?}"
    );
}

#[test]
fn a_key_meant_for_the_dialog_before_does_not_open_the_next_one() {
    let (mut m, mut vs) = held();
    hold_card(&mut m, 41, "And this?");
    press(&mut m, &mut vs, KeyCode::F(2));
    press(&mut m, &mut vs, KeyCode::Enter);
    m.apply(Op::Remove { id: 40 }).unwrap();
    assert_eq!(m.top_overlay(), None, "the next one is announced, not opened");

    // not drawn yet, then only just drawn
    press(&mut m, &mut vs, KeyCode::F(2));
    vs.track_held(&m, Instant::now());
    press(&mut m, &mut vs, KeyCode::F(2));
    assert_eq!(m.top_overlay(), None);

    vs.offered = Some((41, Instant::now() - Duration::from_secs(1)));
    press(&mut m, &mut vs, KeyCode::F(2));
    assert_eq!(m.top_overlay(), Some(41));
}

/// A composer with a picker of one entry over it, which the user has seen.
fn picker_over_a_composer(mode: Mode, docked: bool, on: &[&str]) -> (Model, ViewState, Instant) {
    let mut m = Model::new();
    create(&mut m, 30, "composer", BOTTOM, map(vec![]));
    let mut vs = ViewState::new(mode);
    open_picker(&mut m, 40, docked, on);
    let shown = Instant::now();
    vs.seen.drawn(&m, shown);
    (m, vs, shown + Duration::from_millis(100))
}

fn open_picker(m: &mut Model, id: NodeId, docked: bool, on: &[&str]) {
    let mut props = vec![
        ("back", true.into()),
        ("items", Value::Array(vec!["who".into()])),
    ];
    props.extend(docked.then(|| ("dock", "input".into())));
    create(m, id, "picker", OVERLAYS, map(props));
    once(m, id, on);
}

fn once(m: &mut Model, id: NodeId, on: &[&str]) {
    let on = on.iter().map(|kind| kind.to_string()).collect();
    m.apply(Op::Once { id, on }).unwrap();
}

fn take_at(m: &mut Model, vs: &mut ViewState, at: Instant, input: Input) -> Vec<Event> {
    let mut events = Vec::new();
    take(m, vs, at, &mut events, |m, vs, events| handle_input(m, vs, input, events));
    events
}

/// Who gets a text and enter: the node that sends it or has it chosen.
fn goes_to(m: &mut Model, vs: &mut ViewState, at: Instant, pasted: bool) -> Option<NodeId> {
    let mut inputs: Vec<Input> = match pasted {
        true => vec![Input::Paste("who".into())],
        false => "who"
            .chars()
            .map(|c| key(KeyCode::Char(c), KeyModifiers::NONE))
            .collect(),
    };
    inputs.push(key(KeyCode::Enter, KeyModifiers::NONE));
    let events = inputs
        .into_iter()
        .flat_map(|input| take_at(m, vs, at, input));
    let all: Vec<Event> = events.collect();
    all.iter().find_map(|ev| match ev {
        Event::Submit { id, value } if value.as_str() == Some("who") => Some(*id),
        Event::Select { id, .. } => Some(*id),
        _ => None,
    })
}

/// The application has heard of nothing yet: every node is still there.
#[test]
fn what_comes_after_the_answer_of_a_dialog_goes_to_what_is_under_it() {
    let all = &["select", "close"][..];
    let cases = [
        (KeyCode::Esc, all, false, 30),
        (KeyCode::Left, all, false, 30),
        (KeyCode::Enter, all, false, 30),
        // another dialog may follow its answer
        (KeyCode::Enter, &["close"], false, 40),
        // it was not content with the answer and goes on
        (KeyCode::Enter, all, true, 40),
        (KeyCode::Esc, all, true, 40),
        // it is the application's alone
        (KeyCode::Esc, &[], false, 40),
    ];
    for (answer, on, again, expected) in cases {
        for (docked, pasted) in [(true, false), (false, false), (true, true), (false, true)] {
            let (mut m, mut vs, at) = picker_over_a_composer(Mode::Inline, docked, on);
            let answered = take_at(&mut m, &mut vs, at, key(answer, KeyModifiers::NONE));
            assert_eq!(answered.len(), 1, "{answer:?}");
            if again {
                once(&mut m, 40, on);
                vs.seen.drawn(&m, at);
            }
            let to = goes_to(&mut m, &mut vs, at, pasted);
            let what = format!("{answer:?} {on:?}, again {again}, docked {docked}, {pasted}");
            assert_eq!(to, Some(expected), "{what}");
            m.apply(Op::Remove { id: 40 }).unwrap();
        }
    }
}

#[test]
fn what_was_typed_before_a_dialog_was_on_the_screen_is_not_for_it() {
    let moment = Duration::from_millis(10);
    for pasted in [false, true] {
        let mut m = Model::new();
        let mut vs = ViewState::new(Mode::Inline);
        let opened = Instant::now() + moment;
        open_picker(&mut m, 40, true, &["select", "close"]);
        assert_eq!(goes_to(&mut m, &mut vs, opened, pasted), Some(40), "nothing else is there");
        m.apply(Op::Remove { id: 40 }).unwrap();

        create(&mut m, 30, "composer", BOTTOM, map(vec![]));
        open_picker(&mut m, 41, true, &["select", "close"]);
        assert_eq!(goes_to(&mut m, &mut vs, opened, pasted), Some(30), "not drawn yet");
        vs.seen.drawn(&m, opened + moment);
        assert_eq!(goes_to(&mut m, &mut vs, opened, pasted), Some(30), "drawn after it came");

        // one over it that nobody saw yet, and one in its place
        open_picker(&mut m, 42, true, &["select", "close"]);
        m.apply(Op::Remove { id: 41 }).unwrap();
        let later = opened + 2 * moment;
        assert_eq!(goes_to(&mut m, &mut vs, later, pasted), Some(42), "it took the place");
        m.apply(Op::Remove { id: 42 }).unwrap();
        open_picker(&mut m, 43, true, &["select", "close"]);
        vs.seen.drawn(&m, later);
        open_picker(&mut m, 44, true, &["select", "close"]);
        assert_eq!(goes_to(&mut m, &mut vs, later, pasted), Some(43), "the one on the screen");
    }
}

#[test]
fn a_dialog_soon_after_another_one_went_takes_its_place() {
    let cases = [(0, 41), (100, 41), (200, 30)];
    // drawn before the key is handled, but after it came, or not yet
    for ((after, expected), drawn) in cases.into_iter().flat_map(|c| [(c, false), (c, true)]) {
        let (mut m, mut vs, at) = picker_over_a_composer(Mode::Inline, true, &[]);
        m.apply(Op::Remove { id: 40 }).unwrap();
        vs.seen.drawn(&m, at);
        open_picker(&mut m, 41, true, &[]);
        let typed = at + Duration::from_millis(after);
        if drawn {
            vs.seen.drawn(&m, typed + Duration::from_millis(1));
        }
        let to = goes_to(&mut m, &mut vs, typed, false);
        assert_eq!(to, Some(expected), "after {after} ms, drawn {drawn}");
    }
}

#[test]
fn a_click_made_before_a_dialog_was_on_the_screen_is_not_for_it() {
    let mut m = Model::new();
    create(&mut m, 30, "composer", BOTTOM, map(vec![]));
    create(&mut m, 31, "button", BOTTOM, map(vec![("label", "tasks".into())]));
    let mut vs = ViewState::new(Mode::Fullscreen);
    let area = Rect::new(0, 0, 40, 12);
    let draw = |m: &Model, vs: &mut ViewState| {
        let mut buf = Buffer::empty(area);
        fullscreen(m, vs, &mut buf, &ctx());
        vs.seen.drawn(m, Instant::now());
        (0..12).find(|y| {
            (0..40)
                .map(|x| buf[(x, *y)].symbol())
                .collect::<String>()
                .contains("tasks")
        })
    };
    let row = draw(&m, &mut vs).unwrap();
    let clicked = Instant::now();
    open_picker(&mut m, 40, false, &["select", "close"]);
    for drawn in [false, true] {
        let mut events = Vec::new();
        if drawn {
            std::thread::sleep(Duration::from_millis(2));
            draw(&m, &mut vs);
        }
        take(&mut m, &mut vs, clicked, &mut events, |m, vs, events| {
            click(m, vs, 2, row, events)
        });
        assert!(
            matches!(&events[..], [Event::Select { id: 31, .. }]),
            "drawn {drawn}: {events:?}"
        );
        assert_eq!(m.top_overlay(), Some(40), "it stays open");
    }
}

#[test]
fn a_dialog_the_user_opened_keeps_the_keys_when_one_is_held() {
    let mut m = Model::new();
    create(&mut m, 50, "prompt", OVERLAYS, map(vec![("question", "Name?".into())]));
    let mut vs = ViewState::new(Mode::Inline);
    hold_card(&mut m, 40, "Run it?");
    vs.track_held(&m, Instant::now() - Duration::from_secs(1));
    press(&mut m, &mut vs, KeyCode::Char('x'));
    press(&mut m, &mut vs, KeyCode::F(2));
    assert_eq!(m.top_overlay(), Some(50));
    let screen = texts(&inline(&m, &vs, 60, 30, &ctx()).lines).join("\n");
    assert!(screen.contains("after this dialog"), "{screen}");
    let events = press(&mut m, &mut vs, KeyCode::Enter);
    assert_eq!(events, [Event::Submit { id: 50, value: "x".into() }]);
}

#[test]
fn only_an_overlay_can_be_held() {
    let mut m = chat();
    assert!(m.apply(Op::Hold { id: 22 }).is_err());
    assert!(m.apply(Op::Hold { id: 999 }).is_err());
}

/// `n` sealed one-line cells, then an open one.
fn long_chat(n: u64) -> Model {
    let mut m = Model::new();
    for i in 0..n {
        let id = 100 + 2 * i;
        create(&mut m, id, "cell", TRANSCRIPT, map(vec![("role", "assistant".into())]));
        create(&mut m, id + 1, "text", id, map(vec![("value", format!("line {i}.").into())]));
        m.apply(Op::Seal { id }).unwrap();
    }
    create(&mut m, 90, "cell", TRANSCRIPT, map(vec![("role", "assistant".into())]));
    m
}

#[test]
fn a_backlog_writes_the_newest_cells_under_a_note() {
    let mut m = long_chat(100);
    let backlog = Backlog { lines: 10, note: "{n} left out".into() };
    let out = texts(&take_flushable(&mut m, 40, &ctx(), Some(&backlog)));
    assert_eq!(out[0], "95 left out", "{out:?}");
    assert!(out.len() <= 11, "{out:?}");
    assert!(
        out.iter().any(|l| l.contains("line 95.")) && out.iter().any(|l| l.contains("line 99."))
    );
    assert!(!out.iter().any(|l| l.contains("line 94.")));

    assert_eq!(m.flush_state(100), Some(FlushState::Full));
    assert_eq!(m.flush_state(90), None, "the open cell still flushes when it seals");
    assert!(take_flushable(&mut m, 40, &ctx(), Some(&backlog)).is_empty());
}

#[test]
fn a_backlog_leaves_a_short_transcript_alone_and_keeps_one_long_cell() {
    let mut m = long_chat(3);
    let backlog = Backlog { lines: 10, note: "{n} left out".into() };
    let out = texts(&take_flushable(&mut m, 40, &ctx(), Some(&backlog))).join("\n");
    assert!(out.contains("line 0.") && !out.contains("left out"), "{out}");

    let mut m = long_chat(3);
    let tight = Backlog { lines: 1, note: "{n} left out".into() };
    let out = texts(&take_flushable(&mut m, 40, &ctx(), Some(&tight))).join("\n");
    assert!(out.starts_with("2 left out") && out.contains("line 2."), "{out}");
}

/// The background of every column of screen row `y`.
fn row_bg(buf: &Buffer, y: u16) -> Vec<ratatui::style::Color> {
    (0..buf.area.width).map(|x| buf[(x, y)].bg).collect()
}

#[test]
fn a_background_fills_the_width_under_text_that_has_none_and_goes_with_nil() {
    use ratatui::style::Color;
    let (layer, own) = (Color::Rgb(0x10, 0x20, 0x30), Color::Rgb(0x40, 0x50, 0x60));
    let mut m = Model::new();
    let props = map(vec![("background", "#102030".into())]);
    create(&mut m, 40, "stack", BOTTOM, props);
    create(&mut m, 41, "text", 40, map(vec![("value", "ab".into())]));
    let props = map(vec![("value", "cd".into()), ("background", "#405060".into())]);
    create(&mut m, 42, "text", 40, props);

    let mut vs = ViewState::new(Mode::Fullscreen);
    let draw = |m: &Model, vs: &mut ViewState| {
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 6));
        fullscreen(m, vs, &mut buf, &ctx());
        buf
    };
    // truecolor or not, a literal goes through the theme's reduction
    let seen = |c: Color| match c {
        Color::Rgb(r, g, b) => crate::text::theme::layer(&format!("#{r:02x}{g:02x}{b:02x}"))
            .bg
            .unwrap(),
        other => other,
    };
    let buf = draw(&m, &mut vs);
    assert_eq!(row_bg(&buf, 4), vec![seen(layer); 20]);
    assert_eq!(row_bg(&buf, 5), vec![seen(own); 20], "a child's own layer wins");
    assert_eq!(row_bg(&buf, 3), vec![Color::Reset; 20], "the gap above is not the node's");

    let clear = map(vec![("background", Value::Nil)]);
    m.apply(Op::Update { id: 40, props: clear }).unwrap();
    assert_eq!(row_bg(&draw(&m, &mut vs), 4), vec![Color::Reset; 20]);
}

#[test]
fn a_cell_with_a_background_keeps_it_while_streaming_into_scrollback() {
    let mut m = Model::new();
    let props = map(vec![
        ("role", "assistant".into()),
        ("stream_flush", true.into()),
        ("background", "raised".into()),
    ]);
    create(&mut m, 22, "cell", TRANSCRIPT, props);
    create(&mut m, 23, "markdown", 22, map(vec![("streaming", true.into())]));
    let c = ctx();
    m.apply(Op::Append { id: 23, data: "one\n\ntwo\n\nthr".into() })
        .unwrap();
    let mut lines = take_flushable(&mut m, 30, &c, None);
    assert!(!lines.is_empty(), "finished blocks flush before the seal");
    m.apply(Op::Seal { id: 22 }).unwrap();
    lines.extend(take_flushable(&mut m, 30, &c, None));

    let raised = crate::text::theme::layer("raised").bg;
    assert!(raised.is_some());
    for line in &lines {
        assert_eq!(line.width(), 30, "{:?}", plain(line));
        assert!(line.spans.iter().all(|s| s.style.bg == raised), "{:?}", plain(line));
    }
}

#[test]
fn plain_text_on_a_colour_of_the_theme_takes_the_themes_ink() {
    let mut m = Model::new();
    create(
        &mut m,
        40,
        "pane",
        crate::model::PANELS,
        map(vec![("background", "surface".into())]),
    );
    create(&mut m, 41, "text", 40, map(vec![("value", "side".into())]));
    create(&mut m, 42, "tree", 40, map(vec![("items", Value::Array(vec!["row".into()]))]));
    create(&mut m, 20, "cell", TRANSCRIPT, map(vec![("role", "user".into())]));
    create(&mut m, 21, "text", 20, map(vec![("value", "mine".into())]));
    create(&mut m, 22, "text", TRANSCRIPT, map(vec![("value", "page".into())]));
    create(&mut m, 30, "composer", BOTTOM, map(vec![]));
    let tabs = Value::Array(vec!["here".into(), "there".into()]);
    let look = vec![
        ("tabs", tabs),
        ("look", "page".into()),
        ("background", "surface".into()),
    ];
    create(&mut m, 31, "tabstrip", BOTTOM, map(look));
    let columns = Value::Array(vec!["cell".into()]);
    create(&mut m, 44, "matrix", TRANSCRIPT, map(vec![("columns", columns)]));
    let red = map(vec![("value", "loud".into()), ("tone", "danger".into())]);
    create(&mut m, 43, "text", 40, red);
    let mut vs = ViewState::new(Mode::Fullscreen);
    let mut buf = Buffer::empty(Rect::new(0, 0, 80, 12));
    fullscreen(&m, &mut vs, &mut buf, &ctx());
    let ink = |word: &str| {
        for y in 0..12 {
            let row: String = (0..80).map(|x| buf[(x, y)].symbol()).collect();
            if let Some(x) = row.find(word) {
                let cell = &buf[(row[..x].chars().count() as u16, y)];
                return (cell.fg, cell.bg != ratatui::style::Color::Reset);
            }
        }
        panic!("{word} is not drawn");
    };
    let text = crate::text::theme::inked(crate::text::theme::user_band())
        .fg
        .unwrap();
    for word in ["side", "row", "mine", "cell"] {
        assert_eq!(ink(word), (text, true), "{word}");
    }
    let danger = crate::text::theme::danger().fg.unwrap();
    assert_eq!(ink("loud"), (danger, true), "its own colour stays");
    for word in ["page", "here"] {
        assert_eq!(ink(word), (ratatui::style::Color::Reset, false), "{word}");
    }
}

#[test]
fn esc_is_the_apps_when_no_input_is_on_screen_to_take_the_keys() {
    let mut m = Model::new();
    create(&mut m, 40, "pane", crate::model::PANELS, map(vec![("side", "left".into())]));
    create(&mut m, 41, "tree", 40, map(vec![("items", Value::Array(vec!["a".into()]))]));
    create(&mut m, 42, "composer", BOTTOM, map(vec![("hidden", true.into())]));
    let mut vs = ViewState::new(Mode::Fullscreen);
    vs.focus = Some(41);
    let escape = Event::Action { name: "escape".into(), focus: Some(41) };
    assert_eq!(press(&mut m, &mut vs, KeyCode::Esc), [escape]);
    assert_eq!(vs.focus, Some(41));

    // a letter the tree has no use for does not go to an input nobody sees
    press(&mut m, &mut vs, KeyCode::Char('x'));
    let shown = map(vec![("hidden", Value::Nil)]);
    m.apply(Op::Update { id: 42, props: shown }).unwrap();
    assert!(press(&mut m, &mut vs, KeyCode::Esc).is_empty(), "back to the input");
    assert_eq!(vs.focus, Some(42));
    assert!(press(&mut m, &mut vs, KeyCode::Enter).is_empty(), "and it is empty");
}

#[test]
fn tab_reaches_the_newest_form_first_where_the_transcript_says_so() {
    let mut m = Model::new();
    for form in [50, 60, 70] {
        create(&mut m, form, "cell", TRANSCRIPT, map(vec![("role", "assistant".into())]));
        for field in [form + 1, form + 2] {
            create(&mut m, field, "field", form, map(vec![("control", "toggle".into())]));
        }
    }
    create(&mut m, 30, "composer", BOTTOM, map(vec![]));
    let walk = |m: &mut Model, code: KeyCode| {
        let mut vs = ViewState::new(Mode::Fullscreen);
        vs.focus = Some(30);
        (0..7)
            .map(|_| {
                press(m, &mut vs, code);
                vs.focus.unwrap()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(walk(&mut m, KeyCode::Tab), [51, 52, 61, 62, 71, 72, 30]);
    let newest = map(vec![("tab_order", "newest".into())]);
    m.apply(Op::Update { id: TRANSCRIPT, props: newest })
        .unwrap();
    assert_eq!(walk(&mut m, KeyCode::Tab), [71, 72, 61, 62, 51, 52, 30]);
    assert_eq!(walk(&mut m, KeyCode::BackTab), [52, 51, 62, 61, 72, 71, 30]);
    // ↑ keeps to what is on screen above the input
    let mut vs = ViewState::new(Mode::Fullscreen);
    vs.focus = Some(61);
    press(&mut m, &mut vs, KeyCode::Up);
    assert_eq!(vs.focus, Some(52));
}

#[test]
fn a_form_in_the_live_region_is_newer_than_the_transcript() {
    let mut m = Model::new();
    let newest = map(vec![("tab_order", "newest".into())]);
    m.apply(Op::Update { id: TRANSCRIPT, props: newest })
        .unwrap();
    let toggle = || map(vec![("control", "toggle".into())]);
    create(&mut m, 50, "cell", TRANSCRIPT, map(vec![("role", "assistant".into())]));
    create(&mut m, 51, "field", 50, toggle());
    create(&mut m, 60, "field", LIVE, toggle());
    create(&mut m, 30, "composer", BOTTOM, map(vec![]));
    let mut vs = ViewState::new(Mode::Fullscreen);
    vs.focus = Some(30);
    for next in [60, 51, 30] {
        press(&mut m, &mut vs, KeyCode::Tab);
        assert_eq!(vs.focus, Some(next));
    }
}

#[test]
fn enter_on_a_navigated_message_gives_its_first_control_the_keys() {
    let mut m = Model::new();
    let screen = |m: &Model, vs: &mut ViewState| {
        let mut buf = Buffer::empty(Rect::new(0, 0, 40, 12));
        fullscreen(m, vs, &mut buf, &ctx());
        let row = |y| (0..40).map(|x| buf[(x, y)].symbol()).collect::<String>() + "\n";
        (0..12).map(row).collect::<String>()
    };
    for form in [50, 60] {
        create(&mut m, form, "cell", TRANSCRIPT, map(vec![("role", "assistant".into())]));
        create(&mut m, form + 1, "text", form, map(vec![("value", "words".into())]));
        for field in [form + 2, form + 3] {
            create(&mut m, field, "field", form, map(vec![("control", "toggle".into())]));
        }
    }
    create(&mut m, 30, "composer", BOTTOM, map(vec![]));
    let mut vs = ViewState::new(Mode::Fullscreen);
    vs.focus = Some(30);
    screen(&m, &mut vs);
    let up = |m: &mut Model, vs: &mut ViewState| {
        handle_input(m, vs, key(KeyCode::Up, KeyModifiers::CONTROL), &mut Vec::new());
    };
    up(&mut m, &mut vs);
    assert_eq!(vs.nav, Some(60), "without actions or a fold it is reached for its controls");
    up(&mut m, &mut vs);
    assert!(screen(&m, &mut vs).contains("enter use"));
    press(&mut m, &mut vs, KeyCode::Enter);
    assert_eq!((vs.nav, vs.focus), (None, Some(52)));
    // a sealed one has nothing to use
    m.apply(Op::Seal { id: 60 }).unwrap();
    let shown = screen(&m, &mut vs);
    up(&mut m, &mut vs);
    assert_eq!(vs.nav, Some(50), "{shown}");
}

#[test]
fn a_form_that_gets_the_keys_is_not_under_the_sticky_prompt() {
    let mut m = Model::new();
    create(&mut m, 20, "cell", TRANSCRIPT, map(vec![("role", "user".into())]));
    create(&mut m, 21, "text", 20, map(vec![("value", "the question".into())]));
    create(&mut m, 22, "cell", TRANSCRIPT, map(vec![("role", "assistant".into())]));
    for id in 30..60 {
        let label = map(vec![
            ("control", "toggle".into()),
            ("label", format!("f{id}").into()),
        ]);
        create(&mut m, id, "field", 22, label);
    }
    let mut vs = ViewState::new(Mode::Fullscreen);
    for id in [59, 40, 31] {
        vs.focus = Some(id);
        let mut buf = Buffer::empty(Rect::new(0, 0, 40, 10));
        fullscreen(&m, &mut vs, &mut buf, &ctx());
        let rows: Vec<String> = (0..10)
            .map(|y| (0..40).map(|x| buf[(x, y)].symbol()).collect())
            .collect();
        assert!(rows.iter().any(|r| r.contains(&format!("f{id}"))), "{id}: {rows:#?}");
    }
}

#[test]
fn the_row_a_key_moves_to_stays_in_view_in_a_page_and_in_a_pane() {
    let items = || {
        let labels = (0..30).map(|i| Value::from(format!("row {i:02}")));
        map(vec![("items", Value::Array(labels.collect()))])
    };
    for pane in [false, true] {
        let mut m = Model::new();
        let parent = if pane {
            create(&mut m, 40, "pane", crate::model::PANELS, map(vec![("side", "left".into())]));
            create(&mut m, 45, "stack", 40, map(vec![("title", "Work".into())]));
            45
        } else {
            TRANSCRIPT
        };
        create(&mut m, 41, "tree", parent, items());
        let mut vs = ViewState::new(Mode::Fullscreen);
        vs.focus = Some(41);
        let screen = |m: &Model, vs: &mut ViewState| {
            let mut buf = Buffer::empty(Rect::new(0, 0, 80, 10));
            fullscreen(m, vs, &mut buf, &ctx());
            (0..10)
                .map(|y| (0..80).map(|x| buf[(x, y)].symbol()).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert!(screen(&m, &mut vs).contains("row 00"), "pane {pane}: opens at the cursor");
        for i in 1..30 {
            press(&mut m, &mut vs, KeyCode::Down);
            let seen = screen(&m, &mut vs);
            assert!(seen.contains(&format!("row {i:02}")), "pane {pane}, row {i}:\n{seen}");
        }
        press(&mut m, &mut vs, KeyCode::Home);
        assert!(screen(&m, &mut vs).contains("row 00"), "pane {pane}");

        // the wheel may leave the cursor behind; a redraw by itself does not fetch it back
        let at = if pane { (5, 5) } else { (40, 5) };
        press(&mut m, &mut vs, KeyCode::End);
        screen(&m, &mut vs);
        for _ in 0..9 {
            let up = MouseEventKind::ScrollUp;
            handle_mouse(&mut m, &mut vs, up, at.0, at.1, &mut Vec::new());
        }
        m.apply(Op::Update { id: 41, props: items() }).unwrap();
        assert!(!screen(&m, &mut vs).contains("row 29"), "pane {pane}");
        vs.focus_on(41);
        assert!(screen(&m, &mut vs).contains("row 29"), "pane {pane}: focus() shows it");
    }
}

/// A frame with a form of `labels` (toggles, then a rating) as a page of its own.
fn framed_form(props: Vec<(&str, Value)>) -> Model {
    let mut m = Model::new();
    create(&mut m, 40, "frame", TRANSCRIPT, map(props));
    for (id, control, label) in [
        (41, "toggle", "Web search"),
        (42, "checkbox", "I agree"),
        (43, "select", "Model"),
        (44, "rating", "分數"),
    ] {
        create(
            &mut m,
            id,
            "field",
            40,
            map(vec![("control", control.into()), ("label", label.into())]),
        );
    }
    let options = map(vec![
        ("options", Value::Array(vec!["gpt".into()])),
        ("value", "gpt".into()),
    ]);
    m.apply(Op::Update { id: 43, props: options }).unwrap();
    m
}

fn drawn(m: &Model, vs: &mut ViewState, width: u16, rows: u16) -> Vec<String> {
    let mut buf = Buffer::empty(Rect::new(0, 0, width, rows));
    fullscreen(m, vs, &mut buf, &ctx());
    (0..rows)
        .map(|y| {
            let mut row = String::new();
            let mut x = 0;
            while x < width {
                let s = buf[(x, y)].symbol();
                row.push_str(s);
                x += crate::text::display_width(s).max(1) as u16;
            }
            row.trim_end().to_owned()
        })
        .collect()
}

#[test]
fn a_frame_holds_a_form_behind_its_edge() {
    let props = || vec![("title", "Settings".into()), ("note", "tab to use".into())];
    let mut m = framed_form(props());
    let mut vs = ViewState::new(Mode::Fullscreen);
    let rows = drawn(&m, &mut vs, 40, 8);
    assert_eq!(
        rows[..6],
        [
            "╭─ Settings ───────────────── tab to use",
            "│  Web search  [ ] off",
            "│  I agree  [ ] off",
            "│  Model  ‹ gpt ›",
            "│  分數  ☆☆☆☆☆",
            "╰─",
        ]
    );

    let align = map(vec![("align_labels", true.into())]);
    m.apply(Op::Update { id: 40, props: align }).unwrap();
    let rows = drawn(&m, &mut vs, 40, 8);
    assert_eq!(rows[1], "│  Web search  [ ] off");
    assert_eq!(rows[2], "│  I agree     [ ] off");
    assert_eq!(rows[3], "│  Model       ‹ gpt ›");
    assert_eq!(rows[4], "│  分數        ☆☆☆☆☆");

    // a click lands on the control where it is drawn: the third star, the toggle
    let mut events = Vec::new();
    click(&mut m, &mut vs, 3 + 12 + 2, 4, &mut events);
    click(&mut m, &mut vs, 5, 1, &mut events);
    let expected = [
        Event::Change { id: 44, value: 3.into() },
        Event::Change { id: 41, value: true.into() },
    ];
    assert_eq!(events, expected);

    // the note goes before the title does; a long label leaves the control half of the row
    let rows = drawn(&m, &mut vs, 20, 8);
    assert_eq!(rows[0], "╭─ Settings ────────");
    let long = map(vec![("label", "A label longer than half of it".into())]);
    m.apply(Op::Update { id: 41, props: long }).unwrap();
    assert_eq!(drawn(&m, &mut vs, 33, 8)[1], "│  A label long…  [✓] on");
    for width in 4..60 {
        for row in drawn(&m, &mut vs, width, 8) {
            assert!(crate::text::display_width(&row) <= width as usize, "{width}: {row}");
        }
    }
}

#[test]
fn an_input_in_a_frame_keeps_its_caret_inside() {
    let mut m = Model::new();
    create(&mut m, 40, "frame", BOTTOM, map(vec![("title", "Name".into())]));
    create(&mut m, 41, "composer", 40, map(vec![("value", "abc".into())]));
    let mut vs = ViewState::new(Mode::Fullscreen);
    vs.focus = Some(41);
    let mut buf = Buffer::empty(Rect::new(0, 0, 40, 12));
    let caret = fullscreen(&m, &mut vs, &mut buf, &ctx());
    assert_eq!(caret, Some((3 + 2 + 3, 10)));
    assert_eq!(buf[(5, 10)].symbol(), "a");
}

#[test]
fn a_list_inside_a_container_takes_clicks_in_a_page_and_in_a_pane_scrolled_or_not() {
    let items = Value::Array(
        (0..30)
            .map(|i| Value::from(format!("row {i:02}")))
            .collect(),
    );
    for pane in [false, true] {
        let mut m = Model::new();
        let parent = if pane {
            create(&mut m, 40, "pane", crate::model::PANELS, map(vec![("side", "left".into())]));
            40
        } else {
            TRANSCRIPT
        };
        create(&mut m, 45, "frame", parent, map(vec![("title", "Jobs".into())]));
        create(&mut m, 41, "tree", 45, map(vec![("items", items.clone())]));
        let mut vs = ViewState::new(Mode::Fullscreen);
        vs.focus = Some(41);
        for code in [KeyCode::Home, KeyCode::End] {
            press(&mut m, &mut vs, code);
            let rows = drawn(&m, &mut vs, 80, 12);
            for (y, row) in rows.iter().enumerate() {
                let Some(at) = row.find("row ") else { continue };
                let col = crate::text::display_width(&row[..at]) as u16;
                let mut events = Vec::new();
                click(&mut m, &mut vs, col + 1, y as u16, &mut events);
                let label = &row[at..at + 6];
                let chosen = events.iter().any(|e| match e {
                    Event::Select { id: 41, value, .. } => value.as_str() == Some(label),
                    _ => false,
                });
                assert!(chosen, "pane {pane}, {label} at {y}: {events:?}");
            }
        }
    }
}

#[test]
fn a_label_column_stays_with_the_fields_directly_in_it() {
    let mut m = framed_form(vec![("align_labels", true.into())]);
    let inner = |label: &str| map(vec![("control", "toggle".into()), ("label", label.into())]);
    create(&mut m, 50, "stack", 40, map(vec![]));
    create(&mut m, 51, "field", 50, inner("In"));
    create(&mut m, 60, "columns", 40, map(vec![("min_width", 4.into())]));
    create(&mut m, 61, "field", 60, inner("Co"));
    create(&mut m, 70, "cell", 40, map(vec![("role", "assistant".into())]));
    create(&mut m, 71, "field", 70, inner("Ce"));
    let rows = drawn(&m, &mut ViewState::new(Mode::Fullscreen), 40, 14).join("\n");
    for label in ["In", "Co", "Ce"] {
        assert!(rows.contains(&format!("{label}  [ ] off")), "{label}:\n{rows}");
    }
}

#[test]
fn pane_wheel_scrolls_tree_without_moving_worker_status() {
    let mut m = Model::new();
    create(
        &mut m,
        100,
        "pane",
        crate::model::PANELS,
        map(vec![("side", "right".into()), ("width", 24.into())]),
    );
    let items = (0..20)
        .map(|i| map(vec![("label", format!("run-{i:02}").into())]))
        .collect();
    create(
        &mut m,
        101,
        "tree",
        100,
        map(vec![("items", Value::Array(items)), ("height", 7.into())]),
    );
    create(&mut m, 102, "text", 100, map(vec![("value", "worker ready".into())]));
    let mut vs = ViewState::new(Mode::Fullscreen);
    let mut buf = Buffer::empty(Rect::new(0, 0, 60, 8));
    fullscreen(&m, &mut vs, &mut buf, &ctx());
    let mut events = Vec::new();
    for _ in 0..20 {
        handle_mouse(&mut m, &mut vs, MouseEventKind::ScrollDown, 45, 2, &mut events);
        fullscreen(&m, &mut vs, &mut buf, &ctx());
    }
    let rows: Vec<String> = (0..8)
        .map(|y| (0..60).map(|x| buf[(x, y)].symbol()).collect())
        .collect();
    assert!(rows[6].contains("run-19"), "{rows:?}");
    assert!(rows[7].contains("worker ready"), "{rows:?}");
    assert_eq!(vs.view(100).top, 0);
}

/// A tree of `rows` items that shows five of them over twenty lines of text, in `parent`.
fn tree_over_text(m: &mut Model, parent: NodeId, rows: usize) {
    let label = |i| map(vec![("label", format!("run-{i:02}").into())]);
    let items = Value::Array((0..rows).map(label).collect());
    create(m, 101, "tree", parent, map(vec![("items", items), ("height", 5.into())]));
    let lines: Vec<String> = (0..20).map(|i| format!("line {i:02}")).collect();
    create(m, 102, "text", parent, map(vec![("value", lines.join("\n").into())]));
}

#[test]
fn the_wheel_turns_the_tree_under_it_then_what_is_around_it_and_takes_no_keys() {
    let side = || map(vec![("side", "right".into()), ("width", 24.into())]);
    for in_pane in [true, false] {
        for (rows, steps) in [(4, 0), (5, 0), (11, 2)] {
            let mut m = Model::new();
            let (parent, at) = match in_pane {
                true => {
                    create(&mut m, 100, "pane", crate::model::PANELS, side());
                    (100, (45, 1))
                }
                false => (TRANSCRIPT, (4, 1)),
            };
            tree_over_text(&mut m, parent, rows);
            create(&mut m, 90, "composer", BOTTOM, map(vec![]));
            let mut vs = ViewState::new(Mode::Fullscreen);
            vs.focus = Some(90);
            drawn(&m, &mut vs, 60, 16);
            vs.view(parent).to(true);
            let first = drawn(&m, &mut vs, 60, 16);
            assert!(first[1].contains("run-01"), "{first:#?}");

            let mut events = Vec::new();
            let mut wheel = |m: &mut Model, vs: &mut ViewState| {
                handle_mouse(m, vs, MouseEventKind::ScrollDown, at.0, at.1, &mut events);
                drawn(m, vs, 60, 16)
            };
            let place = |screen: &[String]| screen.iter().position(|r| r.contains("line 00"));
            for _ in 0..steps {
                let screen = wheel(&mut m, &mut vs);
                assert_eq!(place(&screen), place(&first), "only the tree moves: {screen:#?}");
            }
            let screen = wheel(&mut m, &mut vs);
            let around = place(&first).unwrap() - 3;
            assert_eq!(place(&screen), Some(around), "pane {in_pane}, {rows} rows: {screen:#?}");
            assert_eq!(vs.focus, Some(90), "the input keeps the keys");
            assert!(events.is_empty(), "{events:?}");
        }
    }
}

#[test]
fn revealing_a_tree_brings_its_row_back_after_the_wheel() {
    let mut m = Model::new();
    create(&mut m, 100, "pane", crate::model::PANELS, map(vec![("width", 24.into())]));
    tree_over_text(&mut m, 100, 11);
    let mut vs = ViewState::new(Mode::Fullscreen);
    let first = drawn(&m, &mut vs, 60, 16);
    let x = first[1].find("run-01").unwrap() as u16;
    for _ in 0..4 {
        handle_mouse(&mut m, &mut vs, MouseEventKind::ScrollDown, x, 0, &mut Vec::new());
        drawn(&m, &mut vs, 60, 16);
    }
    vs.bring(&mut m, 101);
    assert_eq!(drawn(&m, &mut vs, 60, 16), first);
}

//! A long document in full screen: what is not on screen is known without its lines, and a
//! frame shows the same as one that lays the whole document out.

use std::time::Instant;

use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use proptest::prelude::*;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::model::{Model, DOCS, TRANSCRIPT};
use crate::proto::value::map;
use crate::proto::{Mode, NodeId, Op, Value};
use crate::view::{fullscreen, handle_input, handle_mouse, ViewState};
use crate::widgets::{Ctx, Input};

const TALL: u16 = 16;

fn create(m: &mut Model, id: NodeId, kind: &str, parent: NodeId, props: Vec<(&str, Value)>) {
    let (kind, props) = (kind.into(), map(props));
    m.apply(Op::Create { id, kind, props, parent, index: None })
        .unwrap();
}

/// Message `n`: a cell with a text whose length goes with its number.
fn message(m: &mut Model, n: u64) {
    let role = ["user", "assistant", "assistant"][n as usize % 3];
    create(m, 100 + 2 * n, "cell", TRANSCRIPT, vec![("role", role.into())]);
    let words = " some more words".repeat(n as usize % 7);
    let value = format!("message {n:04}{words}");
    create(m, 101 + 2 * n, "text", 100 + 2 * n, vec![("value", value.as_str().into())]);
    m.apply(Op::Seal { id: 100 + 2 * n }).unwrap();
}

fn messages(count: u64) -> Model {
    let mut m = Model::new();
    (0..count).for_each(|n| message(&mut m, n));
    m
}

fn drawn(m: &Model, vs: &mut ViewState, width: u16) -> Buffer {
    let mut buf = Buffer::empty(Rect::new(0, 0, width, TALL));
    let now = Instant::now();
    fullscreen(m, vs, &mut buf, &Ctx::new(now, now));
    buf
}

fn rows(buf: &Buffer) -> Vec<String> {
    let row = |y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
    (0..TALL).map(row).collect()
}

fn text(buf: &Buffer) -> String {
    rows(buf).join("\n")
}

/// The document as someone sees it who opens it now, scrolled as far as `vs` is.
fn fresh(m: &Model, vs: &ViewState, width: u16) -> Buffer {
    let mut other = ViewState::new(Mode::Fullscreen);
    (other.whole, other.expand_all) = (true, vs.expand_all);
    let seen = vs.views.get(&TRANSCRIPT).map(|v| (v.scroll, v.unseen));
    let view = other.view(TRANSCRIPT);
    (view.scroll, view.unseen) = seen.unwrap_or_default();
    (other.nav, other.find) = (vs.nav, vs.find.clone());
    drawn(m, &mut other, width)
}

fn press(m: &mut Model, vs: &mut ViewState, code: KeyCode, mods: KeyModifiers) {
    let key = Input::Key { code, mods, pasted: false };
    handle_input(m, vs, key, &mut Vec::new());
}

fn with_lines(vs: &ViewState) -> usize {
    let entries = vs.views.values().flat_map(|v| &v.laid.entries);
    entries.filter(|e| e.lines.is_some()).count()
}

#[test]
fn another_width_is_measured_over_several_frames_and_the_view_stays_meanwhile() {
    let m = messages(4000);
    let mut vs = ViewState::new(Mode::Fullscreen);
    vs.whole = true;
    drawn(&m, &mut vs, 60);
    vs.view(TRANSCRIPT).scroll = 5000;
    drawn(&m, &mut vs, 60);

    vs.whole = false;
    let first = rows(&drawn(&m, &mut vs, 44));
    assert!(vs.unfinished, "one frame does not lay 4,000 messages out");
    let mut frames = 1;
    while vs.unfinished {
        // the last row says how much is below, which gets exact meanwhile
        let now = rows(&drawn(&m, &mut vs, 44));
        assert_eq!(now[..TALL as usize - 1], first[..TALL as usize - 1], "frame {frames}");
        frames += 1;
    }
    assert_eq!(drawn(&m, &mut vs, 44), fresh(&m, &vs, 44));
}

#[test]
fn a_long_document_that_was_never_laid_out_shows_its_end_and_its_beginning_at_once() {
    let m = messages(4000);
    let mut vs = ViewState::new(Mode::Fullscreen);
    let end = drawn(&m, &mut vs, 50);
    assert!(vs.unfinished);
    assert_eq!(end, fresh(&m, &vs, 50));

    vs.view(TRANSCRIPT).scroll = usize::MAX / 2;
    let rows = text(&drawn(&m, &mut vs, 50));
    assert!(vs.unfinished);
    for n in 0..3 {
        assert!(rows.contains(&format!("message {n:04}")), "{rows}");
    }
}

#[test]
fn only_what_is_near_the_view_keeps_its_lines() {
    let mut m = messages(1500);
    let mut vs = ViewState::new(Mode::Fullscreen);
    vs.whole = true;
    let few = TALL as usize * 6;
    drawn(&m, &mut vs, 50);
    assert!((1..few).contains(&with_lines(&vs)));
    for scroll in [900, 2000, usize::MAX / 2, 0] {
        vs.view(TRANSCRIPT).scroll = scroll;
        let buf = drawn(&m, &mut vs, 50);
        assert!((1..few).contains(&with_lines(&vs)));
        assert_eq!(buf, fresh(&m, &vs, 50));
    }

    // find looks through all of it and lets go of it again
    press(&mut m, &mut vs, KeyCode::Char('f'), KeyModifiers::CONTROL);
    for c in "0007".chars() {
        press(&mut m, &mut vs, KeyCode::Char(c), KeyModifiers::NONE);
    }
    let rows = text(&drawn(&m, &mut vs, 50));
    assert!(rows.contains("message 0007") && rows.contains("1/1"), "{rows}");
    assert!((1..few).contains(&with_lines(&vs)));
    press(&mut m, &mut vs, KeyCode::Esc, KeyModifiers::NONE);
    drawn(&m, &mut vs, 50);
    let texts = vs.views.values().flat_map(|v| &v.laid.entries);
    assert_eq!(texts.filter(|e| e.text.is_some()).count(), 0);
}

#[test]
fn find_goes_on_over_frames_from_the_newest_match_up() {
    let mut m = messages(4000);
    let mut vs = ViewState::new(Mode::Fullscreen);
    press(&mut m, &mut vs, KeyCode::Char('f'), KeyModifiers::CONTROL);
    for c in "0005".chars() {
        press(&mut m, &mut vs, KeyCode::Char(c), KeyModifiers::NONE);
    }
    let rows = text(&drawn(&m, &mut vs, 50));
    assert!(vs.unfinished && !rows.contains("message 0005"), "{rows}");
    while vs.unfinished {
        drawn(&m, &mut vs, 50);
    }
    let rows = text(&drawn(&m, &mut vs, 50));
    assert!(rows.contains("message 0005"), "{rows}");
}

#[test]
fn a_selection_copies_what_is_far_from_the_view_too() {
    let mut m = Model::new();
    for n in 0..600 {
        let value = format!("row {n:03}");
        create(&mut m, 100 + n, "text", TRANSCRIPT, vec![("value", value.as_str().into())]);
        m.apply(Op::Seal { id: 100 + n }).unwrap();
    }
    let mut vs = ViewState::new(Mode::Fullscreen);
    let mut events = Vec::new();
    let left = MouseButton::Left;
    drawn(&m, &mut vs, 30);
    // the last row is 599 at y 15, with a blank one between two
    handle_mouse(&mut m, &mut vs, MouseEventKind::Down(left), 6, 15, &mut events);
    drawn(&m, &mut vs, 30);
    handle_mouse(&mut m, &mut vs, MouseEventKind::Drag(left), 0, 5, &mut events);
    for _ in 0..500 {
        handle_mouse(&mut m, &mut vs, MouseEventKind::ScrollUp, 0, 5, &mut events);
    }
    drawn(&m, &mut vs, 30);
    handle_mouse(&mut m, &mut vs, MouseEventKind::Up(left), 0, 5, &mut events);
    drawn(&m, &mut vs, 30);

    let copied = vs.copied.take().expect("something was copied");
    let rows: Vec<&str> = copied.lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(rows.last(), Some(&"row 599"));
    assert!(rows.len() > 500, "{} rows", rows.len());
    let first: usize = rows[0][4..].parse().unwrap();
    let expected: Vec<String> = (first..600).map(|n| format!("row {n:03}")).collect();
    assert_eq!(rows, expected);
}

#[test]
fn a_view_that_missed_very_many_changes_catches_up() {
    let mut m = messages(60);
    create(&mut m, 9000, "log", TRANSCRIPT, vec![]);
    let mut vs = ViewState::new(Mode::Fullscreen);
    drawn(&m, &mut vs, 50);
    for n in 0..6000 {
        let line = format!("line {n}\n");
        m.apply(Op::Append { id: 9000, data: line.as_str().into() })
            .unwrap();
    }
    m.apply(Op::Remove { id: 100 }).unwrap();
    assert!(text(&drawn(&m, &mut vs, 50)).contains("line 5999"));
    vs.view(TRANSCRIPT).scroll = usize::MAX / 2;
    drawn(&m, &mut vs, 50);
    assert_eq!(drawn(&m, &mut vs, 50), fresh(&m, &vs, 50));
}

#[test]
fn a_running_cell_moves_with_time_only_while_it_is_open_and_shown() {
    let mut m = Model::new();
    let running = || vec![("status", "running".into())];
    assert!(!m.animating());
    create(&mut m, 20, "cell", TRANSCRIPT, running());
    assert!(m.animating());
    m.apply(Op::Seal { id: 20 }).unwrap();
    assert!(!m.animating(), "sealed");

    create(&mut m, 30, "document", DOCS, vec![]);
    create(&mut m, 31, "cell", 30, vec![]);
    create(&mut m, 32, "cell", 31, running());
    assert!(!m.animating(), "in a document that is not shown");
    m.show_doc(TRANSCRIPT, 30).unwrap();
    assert!(m.animating());
    let done = map(vec![("status", "ok".into())]);
    m.apply(Op::Update { id: 32, props: done }).unwrap();
    assert!(!m.animating(), "done");
    let again = map(running());
    m.apply(Op::Update { id: 32, props: again }).unwrap();
    m.apply(Op::Remove { id: 31 }).unwrap();
    assert!(!m.animating(), "removed");
}

/// One thing that happens to a document of some twenty messages, or to its view.
fn step(m: &mut Model, vs: &mut ViewState, next: &mut u64, (what, a, b): (u8, u16, u16)) {
    let kids = m.children(TRANSCRIPT).to_vec();
    let some = kids.get(a as usize % kids.len().max(1)).copied();
    let id = *next;
    match (what, some) {
        (0, _) => {
            message(m, id);
            *next += 1;
        }
        (1, _) => {
            // a call that folds, open or done
            let cell = vec![
                ("role", "tool".into()),
                ("title", format!("call {id}").as_str().into()),
                ("collapsed", true.into()),
                ("status", ["running", "ok"][a as usize % 2].into()),
            ];
            create(m, 100 + 2 * id, "cell", TRANSCRIPT, cell);
            let out = "output\n".repeat(b as usize % 9 + 1);
            create(m, 101 + 2 * id, "text", 100 + 2 * id, vec![("value", out.as_str().into())]);
            *next += 1;
        }
        (2, Some(id)) => m.apply(Op::Remove { id }).map(|_| ()).unwrap(),
        (3, Some(id)) => {
            let index = Some(b as usize % kids.len());
            m.apply(Op::Move { id, parent: TRANSCRIPT, index }).unwrap();
        }
        (4, Some(id)) => {
            let hidden = map(vec![("hidden", (b % 2 == 0).into())]);
            // a sealed one refuses
            let _ = m.apply(Op::Update { id, props: hidden });
        }
        (5, Some(id)) => {
            let value = "changed text ".repeat(b as usize % 20);
            let props = map(vec![("value", value.as_str().into())]);
            let _ = m.apply(Op::Update { id: id + 1, props });
        }
        (6, Some(id)) => m.apply(Op::Seal { id }).map(|_| ()).unwrap(),
        (7, Some(id)) => m.toggle_open(id),
        (8, _) => vs.expand_all = !vs.expand_all,
        (9, _) => vs.view(TRANSCRIPT).by(true, a as usize % 9),
        (10, _) => vs.view(TRANSCRIPT).by(false, a as usize % 9),
        (11, _) => press(m, vs, KeyCode::Up, KeyModifiers::CONTROL),
        (12, _) => press(m, vs, KeyCode::Down, KeyModifiers::NONE),
        _ => press(m, vs, KeyCode::Esc, KeyModifiers::NONE),
    }
}

proptest! {
    /// Whatever happens to a document, its next frame is the one of someone who opens it then.
    #[test]
    fn a_layout_that_follows_changes_is_the_one_made_at_once(
        steps in proptest::collection::vec((0u8..14, any::<u16>(), any::<u16>()), 1..60),
        widths in proptest::collection::vec(prop::sample::select(vec![24u16, 40, 41]), 60),
    ) {
        let mut m = messages(12);
        let mut vs = ViewState::new(Mode::Fullscreen);
        let mut next = 12;
        for (n, s) in steps.iter().enumerate() {
            step(&mut m, &mut vs, &mut next, *s);
            // several changes may come between two frames
            if s.1 % 3 > 0 {
                let width = widths[n / 8];
                let buf = drawn(&m, &mut vs, width);
                prop_assert!(buf == fresh(&m, &vs, width), "after {:?}:\n{}", &steps[..=n], text(&buf));
            }
        }
    }
}

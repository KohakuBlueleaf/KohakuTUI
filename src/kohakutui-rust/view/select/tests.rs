//! Stage: selection. Mouse gestures on drawn full-screen frames against the text they copy, the
//! cells they mark and what a plain click still presses.

use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;

use super::{at_edge, autoscroll, settle};
use crate::model::{Model, BOTTOM, OVERLAYS, PANELS, TRANSCRIPT};
use crate::proto::value::map;
use crate::proto::{Event, Mode, NodeId, Op, Value};
use crate::view::{fullscreen, handle_input, handle_mouse, Outcome, ViewState};
use crate::widgets::{Ctx, Input};

const LEFT: MouseButton = MouseButton::Left;

/// A drawn full-screen app: every gesture is followed by a frame, as in the engine.
struct Ui {
    m: Model,
    vs: ViewState,
    buf: Buffer,
    events: Vec<Event>,
}

impl Ui {
    fn new(width: u16, height: u16) -> Ui {
        Ui {
            m: Model::new(),
            vs: ViewState::new(Mode::Fullscreen),
            buf: Buffer::empty(Rect::new(0, 0, width, height)),
            events: Vec::new(),
        }
    }

    fn create(&mut self, id: NodeId, kind: &str, parent: NodeId, props: Vec<(&str, Value)>) {
        let (kind, props) = (kind.into(), map(props));
        self.m
            .apply(Op::Create { id, kind, props, parent, index: None })
            .unwrap();
    }

    fn markdown(source: &str, width: u16, height: u16) -> Ui {
        let mut ui = Ui::new(width, height);
        ui.create(20, "cell", TRANSCRIPT, vec![("role", "assistant".into())]);
        ui.create(21, "markdown", 20, vec![("source", source.into())]);
        ui.draw();
        ui
    }

    /// `n` one-line texts, "row 00" on.
    fn rows(n: u64, width: u16, height: u16) -> Ui {
        let mut ui = Ui::new(width, height);
        for i in 0..n {
            ui.create(100 + i, "text", TRANSCRIPT, vec![("value", format!("row {i:02}").into())]);
        }
        ui.draw();
        ui
    }

    fn draw(&mut self) {
        self.buf.reset();
        let now = Instant::now();
        fullscreen(&self.m, &mut self.vs, &mut self.buf, &Ctx::new(now, now));
    }

    fn line(&self, y: u16) -> String {
        let cells = (0..self.buf.area.width).map(|x| self.buf[(x, y)].symbol());
        cells.collect::<String>().trim_end().to_owned()
    }

    /// Where `text` is drawn (its last place on the screen).
    fn find(&self, text: &str) -> (u16, u16) {
        let Rect { width, height, .. } = self.buf.area;
        for y in (0..height).rev() {
            for x in 0..width {
                // a wide character leaves its second cell blank
                let mut rest = text;
                let mut at = x;
                while at < width && !rest.is_empty() {
                    let symbol = self.buf[(at, y)].symbol();
                    let Some(r) = rest.strip_prefix(symbol) else {
                        break;
                    };
                    rest = r;
                    at += crate::text::display_width(symbol) as u16;
                }
                if rest.is_empty() {
                    return (x, y);
                }
            }
        }
        let screen: Vec<String> = (0..height).map(|y| self.line(y)).collect();
        panic!("{text:?} is not on the screen: {screen:#?}");
    }

    fn mouse(&mut self, kind: MouseEventKind, (x, y): (u16, u16)) {
        handle_mouse(&mut self.m, &mut self.vs, kind, x, y, &mut self.events);
        self.draw();
    }

    fn click(&mut self, at: (u16, u16)) {
        self.mouse(MouseEventKind::Down(LEFT), at);
        self.mouse(MouseEventKind::Up(LEFT), at);
    }

    /// Drags from the first character of `from` to the last of `to`; what was copied.
    fn drag(&mut self, from: &str, to: &str) -> String {
        let (start, end) = (self.find(from), self.find(to));
        let end = (end.0 + crate::text::display_width(to) as u16 - 1, end.1);
        self.mouse(MouseEventKind::Down(LEFT), start);
        self.mouse(MouseEventKind::Drag(LEFT), end);
        self.mouse(MouseEventKind::Up(LEFT), end);
        self.copied()
    }

    fn copied(&mut self) -> String {
        self.vs.copied.take().expect("something was copied")
    }

    fn key(&mut self, code: KeyCode, mods: KeyModifiers) -> Outcome {
        let input = Input::Key { code, mods, pasted: false };
        let outcome = handle_input(&mut self.m, &mut self.vs, input, &mut self.events);
        self.draw();
        outcome
    }

    /// The marked cells, row by row.
    fn marked(&self) -> Vec<String> {
        let Rect { width, height, .. } = self.buf.area;
        let row = |y| -> String {
            let mut out = String::new();
            let mut x = 0;
            while x < width {
                let cell = &self.buf[(x, y)];
                if cell.modifier.contains(Modifier::REVERSED) {
                    out.push_str(cell.symbol());
                }
                x += crate::text::display_width(cell.symbol()).max(1) as u16;
            }
            out
        };
        (0..height).map(row).filter(|r| !r.is_empty()).collect()
    }

    /// Makes the last click too old for the next one to be its second.
    fn rest(&mut self) {
        if let Some(c) = self.vs.last_click.as_mut() {
            c.since -= Duration::from_secs(1);
        }
    }
}

const SOURCE: &str = "A paragraph long enough to wrap, with 中文字符混在一起的句子 in it.\n\n\
    ```python\ndef f(x):\n\tif x:\n\t\treturn 'a long line of code that has to wrap too'\n    \
    return None\n```\n\n- one\n- two goes on until it wraps around\n  - nested\n\n> quoted\n\n\
    | name | n |\n|---|---|\n| alpha | 1 |\n| 中文 | 22 |\n";

#[test]
fn a_drag_copies_the_source_without_wraps_gutters_borders_or_padding() {
    for width in [24, 31, 40, 90] {
        let mut ui = Ui::markdown(SOURCE, width, 60);
        assert_eq!(
            ui.drag("A par", "in it."),
            "A paragraph long enough to wrap, with 中文字符混在一起的句子 in it.",
            "at width {width}"
        );
        assert_eq!(
            ui.drag("def f", "return None"),
            "def f(x):\n\tif x:\n\t\treturn 'a long line of code that has to wrap too'\n    \
             return None",
            "at width {width}"
        );
        assert_eq!(
            ui.drag("• one", "nested"),
            "- one\n- two goes on until it wraps around\n  - nested"
        );
        assert_eq!(ui.drag("▌ quoted", "quoted"), "quoted");
        assert_eq!(ui.drag("name", "22"), "name\tn\nalpha\t1\n中文\t22");
        // what is marked is what is copied: a column border as its tab, no padding, no rule
        assert_eq!(ui.marked(), ["name│n", "alpha│1", "中文│22"]);
    }
}

#[test]
fn wide_characters_are_taken_whole_from_either_half() {
    let mut ui = Ui::markdown("選取中文字符", 40, 8);
    let (x, y) = ui.find("取");
    for (from, to) in [((x + 1, y), (x + 4, y)), ((x + 5, y), (x, y))] {
        ui.mouse(MouseEventKind::Down(LEFT), from);
        ui.mouse(MouseEventKind::Drag(LEFT), to);
        ui.mouse(MouseEventKind::Up(LEFT), to);
        assert_eq!(ui.copied(), "取中文");
        assert_eq!(ui.marked(), ["取中文"]);
        ui.rest();
    }
}

#[test]
fn a_double_click_takes_a_word_over_its_wrap_and_a_triple_click_the_line() {
    let path = "src/kohakutui-rust/view/select.rs";
    let mut ui = Ui::markdown(&format!("open {path}. Then 測試選取 it"), 24, 12);
    let at = ui.find("kohaku");
    ui.click(at);
    assert_eq!(ui.vs.copied, None, "one click selects nothing");
    ui.click(at);
    assert_eq!(ui.copied(), path, "the whole path, not the full stop after it");
    ui.click(at);
    assert_eq!(ui.copied(), format!("open {path}. Then 測試選取 it"));

    ui.rest();
    let at = ui.find("選");
    ui.click(at);
    ui.click(at);
    assert_eq!(ui.copied(), "測試選取");

    // held after the second press, the selection grows by words
    ui.rest();
    let (start, end) = (ui.find("Then"), ui.find("it"));
    ui.click(start);
    ui.mouse(MouseEventKind::Down(LEFT), start);
    ui.mouse(MouseEventKind::Drag(LEFT), end);
    ui.mouse(MouseEventKind::Up(LEFT), end);
    assert_eq!(ui.copied(), "Then 測試選取 it");
}

#[test]
fn a_selection_takes_one_ctrl_c_or_esc_and_ends() {
    let mut ui = Ui::rows(3, 30, 10);
    let ctrl_c = (KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert!(matches!(ui.key(ctrl_c.0, ctrl_c.1), Outcome::Interrupt));

    ui.drag("row 01", "row 01");
    assert!(matches!(ui.key(ctrl_c.0, ctrl_c.1), Outcome::Redraw), "copies, not stops");
    assert_eq!(ui.copied(), "row 01");
    assert!(ui.marked().is_empty(), "and ends it");
    assert!(matches!(ui.key(ctrl_c.0, ctrl_c.1), Outcome::Interrupt), "the next one stops");
    assert!(ui.vs.copied.is_none());

    // two presses before a frame: the first copies, the second is not lost
    ui.drag("row 02", "row 02");
    let press = Input::Key { code: ctrl_c.0, mods: ctrl_c.1, pasted: false };
    let mut send = || handle_input(&mut ui.m, &mut ui.vs, press.clone(), &mut ui.events);
    assert!(matches!((send(), send()), (Outcome::Redraw, Outcome::Interrupt)));
    ui.draw();
    assert_eq!(ui.copied(), "row 02");

    // with the button still down: letting go copies nothing more
    let (from, to) = (ui.find("row 00"), ui.find("row 01"));
    ui.mouse(MouseEventKind::Down(LEFT), from);
    ui.mouse(MouseEventKind::Drag(LEFT), to);
    assert!(matches!(ui.key(ctrl_c.0, ctrl_c.1), Outcome::Redraw));
    ui.copied();
    ui.mouse(MouseEventKind::Up(LEFT), to);
    assert!(ui.vs.copied.is_none() && ui.marked().is_empty());

    ui.drag("row 01", "row 01");
    ui.key(KeyCode::Esc, KeyModifiers::NONE);
    assert!(ui.marked().is_empty() && ui.events.is_empty(), "esc only ends it");
    assert!(ui.vs.copied.is_none());

    ui.drag("row 01", "row 02");
    let at = ui.find("row 00");
    ui.rest();
    ui.click(at);
    assert!(ui.marked().is_empty(), "a click ends it too");
}

#[test]
fn a_drag_held_at_the_edge_scrolls_and_takes_what_the_screen_does_not_show() {
    let mut ui = Ui::rows(60, 30, 12);
    let from = ui.find("row 58");
    ui.mouse(MouseEventKind::Down(LEFT), from);
    assert!(!at_edge(&ui.vs), "a press alone scrolls nothing");
    ui.mouse(MouseEventKind::Drag(LEFT), (0, 0));
    let mut steps = 0;
    while at_edge(&ui.vs) {
        assert!(autoscroll(&mut ui.vs));
        ui.draw();
        steps += 1;
        assert!(steps < 200, "it ends at the first line");
    }
    ui.mouse(MouseEventKind::Up(LEFT), (0, 0));
    let expected: Vec<String> = (0..=58).map(|i| format!("row {i:02}")).collect();
    let copied = ui.copied();
    let lines: Vec<&str> = copied.lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(lines[..58], expected[..58]);
    assert_eq!(lines[58], "r", "up to the column pressed");

    // the wheel does the same while the button is down
    ui.rest();
    let from = ui.find("row 02");
    ui.mouse(MouseEventKind::Down(LEFT), from);
    for _ in 0..4 {
        ui.mouse(MouseEventKind::ScrollDown, (3, 5));
    }
    ui.mouse(MouseEventKind::Up(LEFT), (3, 5));
    assert!(ui.copied().lines().count() > 12, "more than the screen holds");
}

#[test]
fn streaming_neither_moves_nor_ends_a_selection() {
    let mut ui = Ui::rows(30, 30, 12);
    let from = ui.find("row 25");
    ui.mouse(MouseEventKind::Down(LEFT), from);
    let mut id = 500;
    let mut stream = |ui: &mut Ui| {
        for _ in 0..5 {
            ui.create(id, "text", TRANSCRIPT, vec![("value", "new".into())]);
            id += 1;
        }
        ui.draw();
    };
    stream(&mut ui);
    assert_eq!(ui.find("row 25"), from, "the text stays under the pointer");
    let to = (from.0 + 5, from.1);
    ui.mouse(MouseEventKind::Drag(LEFT), to);
    ui.mouse(MouseEventKind::Up(LEFT), to);
    assert_eq!(ui.copied(), "row 25");
    stream(&mut ui);
    assert_eq!((ui.find("row 25"), ui.marked()), (from, vec!["row 25".to_owned()]));

    ui.key(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(ui.vs.view(TRANSCRIPT).scroll, 0, "then the view follows again");

    // a click holds it only as long as a second one may come
    let at = ui.find("new");
    ui.click(at);
    stream(&mut ui);
    assert!(!settle(&mut ui.vs) && ui.vs.view(TRANSCRIPT).scroll > 0);
    ui.rest();
    assert!(settle(&mut ui.vs));
    ui.draw();
    assert_eq!(ui.vs.view(TRANSCRIPT).scroll, 0);
}

#[test]
fn a_press_acts_on_release_and_not_when_it_became_a_selection() {
    let mut ui = Ui::rows(2, 40, 14);
    ui.create(50, "confirm", OVERLAYS, vec![("question", "Delete the folder?".into())]);
    ui.draw();
    let yes = ui.find("Yes");
    ui.mouse(MouseEventKind::Down(LEFT), yes);
    assert!(ui.events.is_empty(), "nothing on the press");
    let off = ui.find("folder");
    ui.mouse(MouseEventKind::Drag(LEFT), off);
    ui.mouse(MouseEventKind::Up(LEFT), off);
    assert!(ui.events.is_empty(), "dragged away: nothing pressed");
    ui.vs.copied = None;

    assert_eq!(ui.drag("Delete", "folder?"), "Delete the folder?", "no frame, no padding");
    assert!(ui.events.is_empty() && ui.m.top_overlay() == Some(50));
    ui.rest();

    // a dialog that took this one's place under the pointer is not pressed
    ui.mouse(MouseEventKind::Down(LEFT), yes);
    ui.m.apply(Op::Remove { id: 50 }).unwrap();
    ui.create(51, "confirm", OVERLAYS, vec![("question", "Delete all the rest?".into())]);
    ui.draw();
    ui.mouse(MouseEventKind::Up(LEFT), yes);
    assert!(ui.events.is_empty(), "{:?}", ui.events);

    ui.rest();
    let yes = ui.find("Yes");
    ui.click(yes);
    assert_eq!(ui.events, [Event::Submit { id: 51, value: true.into() }]);
}

#[test]
fn two_quick_clicks_on_something_that_acts_are_two_clicks() {
    let mut ui = Ui::rows(1, 40, 14);
    let head = vec![
        ("role", "tool".into()),
        ("title", "grep".into()),
        ("collapsed", true.into()),
    ];
    ui.create(60, "cell", TRANSCRIPT, head);
    ui.create(61, "text", 60, vec![("value", "the output".into())]);
    ui.m.apply(Op::Seal { id: 60 }).unwrap();
    ui.draw();
    let open = |ui: &Ui| (0..14).any(|y| ui.line(y).contains("the output"));
    let first = open(&ui);
    let head = ui.find("grep");
    ui.click(head);
    assert_ne!(open(&ui), first);
    ui.click(head);
    assert_eq!((open(&ui), ui.vs.copied.take()), (first, None), "folded back, no word taken");
}

#[test]
fn each_surface_keeps_its_selection_to_itself() {
    let mut ui = Ui::rows(3, 60, 12);
    let pane = vec![
        ("side", "right".into()),
        ("width", 20.into()),
        ("title", "Aux".into()),
    ];
    ui.create(40, "pane", PANELS, pane);
    ui.create(41, "text", 40, vec![("value", "aux one\naux two".into())]);
    ui.create(
        42,
        "composer",
        BOTTOM,
        vec![("boxed", true.into()), ("value", "my draft".into())],
    );
    ui.draw();
    let (x, y) = ui.find("row 01");
    ui.mouse(MouseEventKind::Down(LEFT), (x, y));
    ui.mouse(MouseEventKind::Drag(LEFT), (59, y));
    ui.mouse(MouseEventKind::Up(LEFT), (59, y));
    assert_eq!(ui.copied(), "row 01");
    assert_eq!(ui.drag("aux one", "aux two"), "aux one\naux two");
    assert_eq!(ui.drag("my draft", "my draft"), "my draft");

    // typing changes the text that was selected
    ui.key(KeyCode::Char('x'), KeyModifiers::NONE);
    assert!(ui.marked().is_empty());
}

#[test]
fn a_new_width_or_a_removed_node_ends_the_selection() {
    let mut ui = Ui::rows(3, 40, 10);
    ui.drag("row 01", "row 01");
    ui.buf = Buffer::empty(Rect::new(0, 0, 30, 10));
    ui.draw();
    assert!(ui.marked().is_empty() && ui.vs.selection.is_none());

    ui.rest();
    ui.drag("row 01", "row 01");
    ui.m.apply(Op::Remove { id: 101 }).unwrap();
    ui.draw();
    assert!(ui.marked().is_empty() && ui.vs.selection.is_none());
}

#[test]
fn a_release_lost_outside_the_window_still_ends_the_drag() {
    let mut ui = Ui::rows(3, 40, 10);
    let (x, y) = ui.find("row 01");
    ui.mouse(MouseEventKind::Down(LEFT), (x, y));
    ui.mouse(MouseEventKind::Drag(LEFT), (x + 5, y));
    ui.mouse(MouseEventKind::Moved, (x + 20, y));
    assert_eq!(ui.copied(), "row 01");
    ui.mouse(MouseEventKind::Drag(LEFT), (x + 2, y));
    assert_eq!(ui.marked(), ["row 01"]);
}

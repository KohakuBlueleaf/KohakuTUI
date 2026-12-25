//! Stage: runtime. A session driven by op values and injected keys, read on the emulated
//! terminal it draws to and the events it sends back.

use std::time::Duration;

use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEventKind};

use super::bytes::Bytes;
use super::late::Late;
use super::meta::Meta;
use super::pasting::{Injected, Reader, Source};
use super::{Config, InputEv, Session};
use crate::proto::value::{get, map};
use crate::proto::{CopyTo, Event, Mode, Op, Value};
use crate::term::{Backend, TestScreen};
use crate::widgets::Input;

const WAIT: Duration = Duration::from_secs(2);

fn session(cols: u16, rows: u16) -> Session {
    let screen = TestScreen::new(cols, rows);
    let cfg = Config { backend: Backend::Test(screen), ..Config::default() };
    Session::start(cfg).unwrap()
}

fn create(id: u64, kind: &str, parent: u64, props: Value) -> Value {
    let op = Op::Create { id, kind: kind.into(), props, parent, index: None };
    op.to_value()
}

/// Every event queued within a short wait.
fn events(s: &Session) -> Vec<Event> {
    s.poll(Some(Duration::from_millis(200)), 1000)
}

fn key(code: KeyCode, mods: KeyModifiers, gap_ms: u64) -> InputEv {
    InputEv::Typed { code, mods, gap: Duration::from_millis(gap_ms) }
}

/// Keys for `text` (`\n` is Enter), `gap_ms` apart.
fn typed(text: &str, gap_ms: u64) -> Vec<InputEv> {
    text.chars()
        .map(|c| {
            let code = if c == '\n' {
                KeyCode::Enter
            } else {
                KeyCode::Char(c)
            };
            key(code, KeyModifiers::NONE, gap_ms)
        })
        .collect()
}

#[test]
fn a_chat_turn_streams_into_scrollback_and_the_composer_stays_at_the_bottom() {
    let s = session(40, 10);
    let ready = events(&s);
    assert!(matches!(ready[..], [Event::Ready { cols: 40, rows: 10, tty: true }]));

    let composer = create(40, "composer", 3, map(vec![("placeholder", "say".into())]));
    s.apply(vec![composer]).unwrap();
    s.inject(typed("hello\n", 60)).unwrap();
    assert!(s.sync(WAIT));
    assert_eq!(events(&s), vec![Event::Submit { id: 40, value: "hello".into() }]);

    let cell = map(vec![("role", "assistant".into()), ("stream_flush", true.into())]);
    let body = map(vec![("streaming", true.into())]);
    s.apply(vec![
        create(20, "cell", 1, cell),
        create(21, "markdown", 20, body),
    ])
    .unwrap();
    for i in 0..12 {
        let chunk = Op::Append { id: 21, data: format!("line {i}\n").into() };
        s.apply(vec![chunk.to_value()]).unwrap();
        assert!(s.sync(WAIT));
    }
    s.apply(vec![Op::Seal { id: 20 }.to_value()]).unwrap();
    assert!(s.sync(WAIT));

    let history = s.screen().unwrap().history();
    let body: Vec<&String> = history.iter().filter(|l| l.contains("line ")).collect();
    assert_eq!(body.len(), 12, "each line once: {history:#?}");
    assert_eq!(body[0], "● line 0");
    assert_eq!(history.last().unwrap(), "› say", "{history:#?}");
}

#[test]
fn bad_ops_report_errors_and_the_rest_of_the_batch_still_applies() {
    let s = session(30, 8);
    events(&s);

    s.apply(vec![
        map(vec![("op", "explode".into())]),
        create(40, "text", 2, map(vec![("value", "still here".into())])),
        create(41, "text", 999, Value::Map(vec![])),
    ])
    .unwrap();
    assert!(s.sync(WAIT));

    let evs = events(&s);
    assert_eq!(evs.len(), 2, "{evs:?}");
    assert!(evs.iter().all(|e| matches!(e, Event::Error { .. })));
    assert!(s
        .screen()
        .unwrap()
        .screen()
        .iter()
        .any(|l| l == "still here"));
}

#[test]
fn a_dialog_answers_by_select_and_ctrl_t_toggles_full_screen() {
    let s = session(40, 12);
    events(&s);

    let items = Value::Array(vec!["alpha".into(), "beta".into()]);
    let picker = map(vec![("items", items), ("title", "Pick".into())]);
    s.apply(vec![create(50, "picker", 5, picker)]).unwrap();
    s.inject(typed("bet\n", 60)).unwrap();
    assert!(s.sync(WAIT));
    assert_eq!(events(&s), vec![Event::Select { id: 50, index: 1, value: "beta".into() }]);

    s.inject(vec![key(KeyCode::Char('t'), KeyModifiers::CONTROL, 60)])
        .unwrap();
    assert!(s.sync(WAIT));
    assert_eq!(events(&s), vec![Event::ModeChanged { mode: Mode::Fullscreen }]);
    let screen = s.screen().unwrap().screen();
    assert!(screen.iter().any(|l| l.contains("Pick")), "modal over full screen: {screen:#?}");
}

#[test]
fn ctrl_o_is_a_round_trip_and_a_drag_in_full_screen_copies_what_it_covers() {
    let s = session(40, 12);
    events(&s);
    let cell = map(vec![("role", "assistant".into())]);
    let text = map(vec![("value", "copy me please".into())]);
    s.apply(vec![
        create(20, "cell", 1, cell),
        create(21, "text", 20, text),
        Op::Seal { id: 20 }.to_value(),
    ])
    .unwrap();
    assert!(s.sync(WAIT));

    // ctrl+o from inline: an expanded full-screen view; ctrl+o again: back to inline
    let ctrl_o = || vec![key(KeyCode::Char('o'), KeyModifiers::CONTROL, 60)];
    s.inject(ctrl_o()).unwrap();
    assert!(s.sync(WAIT));
    assert_eq!(events(&s), vec![Event::ModeChanged { mode: Mode::Fullscreen }]);
    s.inject(ctrl_o()).unwrap();
    assert!(s.sync(WAIT));
    assert_eq!(events(&s), vec![Event::ModeChanged { mode: Mode::Inline }]);

    // in full screen (ctrl+t), press, drag and release over "copy me": it is copied
    s.inject(vec![key(KeyCode::Char('t'), KeyModifiers::CONTROL, 60)])
        .unwrap();
    assert!(s.sync(WAIT));
    events(&s);
    let screen = s.screen().unwrap().screen();
    let row = screen.iter().position(|l| l.contains("copy me")).unwrap() as u16;
    // a column, not a byte offset: the line starts with a multi-byte icon
    let line = &screen[row as usize];
    let col = line[..line.find("copy").unwrap()].chars().count() as u16;
    let mouse = |kind, col| InputEv::Mouse { kind, col, row };
    s.inject(vec![
        mouse(MouseEventKind::Down(MouseButton::Left), col),
        mouse(MouseEventKind::Drag(MouseButton::Left), col + 4),
        mouse(MouseEventKind::Up(MouseButton::Left), col + 6),
    ])
    .unwrap();
    assert!(s.sync(WAIT));
    assert_eq!(events(&s), vec![Event::Copy { text: "copy me".into(), to: CopyTo::Clipboard }]);
    assert!(s.sync(WAIT), "the toast's frame");
    let screen = s.screen().unwrap().screen();
    assert!(screen.iter().any(|l| l.contains("copied 7 characters")), "{screen:#?}");

    // with a pane beside the transcript, a drag from the text off to the right and down stays
    // in the transcript: no divider, no pane text
    let pane = map(vec![
        ("side", "right".into()),
        ("width", 7.into()),
        ("min", 6.into()),
    ]);
    s.apply(vec![
        create(60, "pane", 4, pane),
        create(61, "text", 60, map(vec![("value", "notes".into())])),
    ])
    .unwrap();
    assert!(s.sync(WAIT));
    events(&s);
    let screen = s.screen().unwrap().screen();
    let row = screen.iter().position(|l| l.contains("copy me")).unwrap() as u16;
    assert!(screen.iter().any(|l| l.contains("notes")), "{screen:#?}");
    let line = &screen[row as usize];
    let col = line[..line.find("copy").unwrap()].chars().count() as u16;
    let at = |kind, col, row| InputEv::Mouse { kind, col, row };
    s.inject(vec![
        at(MouseEventKind::Down(MouseButton::Left), col, row),
        at(MouseEventKind::Drag(MouseButton::Left), 39, row + 1),
        at(MouseEventKind::Up(MouseButton::Left), 39, row + 1),
    ])
    .unwrap();
    assert!(s.sync(WAIT));
    let copied = events(&s);
    let Some(Event::Copy { text, .. }) = copied.first() else {
        panic!("a copy: {copied:?}");
    };
    assert!(text.starts_with("copy me please"), "{text:?}");
    assert!(!text.contains('│') && !text.contains("notes"), "only the transcript: {text:?}");

    // and the pane's own text is selected the same way, without the transcript beside it
    let screen = s.screen().unwrap().screen();
    let (row, line) = screen
        .iter()
        .enumerate()
        .find(|(_, l)| l.contains("notes"))
        .unwrap();
    let col = line[..line.find("notes").unwrap()].chars().count() as u16;
    let row = row as u16;
    s.inject(vec![
        at(MouseEventKind::Down(MouseButton::Left), col, row),
        at(MouseEventKind::Drag(MouseButton::Left), 39, row),
        at(MouseEventKind::Up(MouseButton::Left), 39, row),
    ])
    .unwrap();
    assert!(s.sync(WAIT));
    let copied = events(&s);
    assert!(
        copied
            .iter()
            .any(|e| matches!(e, Event::Copy { text, .. } if text == "notes")),
        "the pane's word, its edge not included: {copied:?}"
    );

    // and a boxed input's text without its border
    let composer = map(vec![("boxed", true.into()), ("value", "draft".into())]);
    s.apply(vec![create(70, "composer", 3, composer)]).unwrap();
    assert!(s.sync(WAIT));
    events(&s);
    let screen = s.screen().unwrap().screen();
    let (row, line) = screen
        .iter()
        .enumerate()
        .find(|(_, l)| l.contains("draft"))
        .unwrap();
    let row = row as u16;
    let col = line[..line.find("draft").unwrap()].chars().count() as u16;
    s.inject(vec![
        at(MouseEventKind::Down(MouseButton::Left), col, row),
        at(MouseEventKind::Drag(MouseButton::Left), 39, row),
        at(MouseEventKind::Up(MouseButton::Left), 39, row),
    ])
    .unwrap();
    assert!(s.sync(WAIT));
    let copied = events(&s);
    assert!(
        copied
            .iter()
            .any(|e| matches!(e, Event::Copy { text, .. } if text == "draft")),
        "inside the box only: {copied:?} {screen:#?}"
    );
}

#[test]
fn stop_flushes_open_cells_and_clears_the_viewport() {
    let s = session(30, 8);
    events(&s);
    s.apply(vec![
        create(20, "cell", 1, map(vec![("title", "unfinished".into())])),
        create(40, "composer", 3, Value::Map(vec![])),
    ])
    .unwrap();
    assert!(s.sync(WAIT));
    let screen = s.screen().unwrap().clone();

    s.stop();
    assert_eq!(screen.history(), vec!["• unfinished"]);
    assert!(events(&s).contains(&Event::Stopped));
    assert!(s.apply(vec![]).is_err(), "a stopped session takes no ops");
}

#[test]
fn ctrl_c_counts_presses_and_bound_chords_send_actions() {
    let s = session(30, 8);
    events(&s);
    let bind = map(vec![
        ("op", "bind".into()),
        ("chord", "f2".into()),
        ("action", "help".into()),
    ]);
    s.apply(vec![bind]).unwrap();

    let ctrl_c = key(KeyCode::Char('c'), KeyModifiers::CONTROL, 0);
    let f2 = key(KeyCode::F(2), KeyModifiers::NONE, 0);
    s.inject(vec![ctrl_c.clone(), ctrl_c, f2]).unwrap();
    assert!(s.sync(WAIT));

    let evs = events(&s);
    let help = Event::Action { name: "help".into(), focus: None };
    assert_eq!(
        evs,
        vec![
            Event::Interrupt { count: 1 },
            Event::Interrupt { count: 2 },
            help
        ]
    );
}

#[test]
fn poll_after_stop_returns_at_once_with_stopped() {
    let s = session(30, 8);
    events(&s);
    s.stop();
    assert_eq!(s.poll(None, 10), vec![Event::Stopped]);

    let started = std::time::Instant::now();
    assert!(s.poll(None, 10).is_empty());
    assert!(started.elapsed() < Duration::from_secs(1), "a dead engine never blocks poll");
}

#[test]
fn wake_unblocks_a_waiting_poll() {
    let s = std::sync::Arc::new(session(30, 8));
    events(&s);
    let waiter = {
        let s = s.clone();
        std::thread::spawn(move || s.poll(None, 10))
    };
    std::thread::sleep(Duration::from_millis(50));
    s.wake();
    assert_eq!(waiter.join().unwrap(), vec![]);
}

#[test]
fn where_keys_go_is_reported_once_per_move_and_only_when_asked_for() {
    for asked in [true, false] {
        let cfg = Config {
            backend: Backend::Test(TestScreen::new(40, 10)),
            report_keys: asked,
            ..Config::default()
        };
        let s = Session::start(cfg).unwrap();
        let toggle = || map(vec![("control", "toggle".into())]);
        s.apply(vec![
            create(20, "cell", 1, map(vec![("role", "assistant".into())])),
            create(21, "field", 20, toggle()),
            create(40, "composer", 3, map(vec![])),
        ])
        .unwrap();
        assert!(s.sync(WAIT));
        let press = |code| s.inject(vec![key(code, KeyModifiers::NONE, 60)]).unwrap();
        press(KeyCode::Tab);
        press(KeyCode::Char(' '));
        press(KeyCode::Esc);
        press(KeyCode::Esc);
        assert!(s.sync(WAIT));
        // a removed node gives them up without a key
        s.apply(vec![Op::Focus { id: 21 }.to_value()]).unwrap();
        assert!(s.sync(WAIT));
        s.apply(vec![Op::Remove { id: 20 }.to_value()]).unwrap();
        assert!(s.sync(WAIT));
        let seen: Vec<Event> = events(&s).into_iter().skip(1).collect();
        let keys = |id| Event::Keys { id: Some(id) };
        let used = Event::Change { id: 21, value: true.into() };
        let escape = Event::Action { name: "escape".into(), focus: Some(40) };
        let all = [
            keys(40),
            keys(21),
            used,
            keys(40),
            escape,
            keys(21),
            keys(40),
        ];
        let told = |ev: &Event| asked || !matches!(ev, Event::Keys { .. });
        assert_eq!(seen, all.into_iter().filter(told).collect::<Vec<_>>());
    }
}

#[test]
fn an_input_the_app_gives_the_keys_ends_transcript_navigation() {
    let cfg = Config {
        backend: Backend::Test(TestScreen::new(40, 12)),
        mode: Mode::Fullscreen,
        ..Config::default()
    };
    let s = Session::start(cfg).unwrap();
    let edit = map(vec![
        ("key", "e".into()),
        ("label", "edit".into()),
        ("value", "edit".into()),
    ]);
    let props = vec![
        ("role", "user".into()),
        ("actions", Value::Array(vec![edit])),
    ];
    s.apply(vec![
        create(20, "cell", 1, map(props)),
        create(21, "text", 20, map(vec![("value", "words".into())])),
        create(40, "composer", 3, map(vec![])),
    ])
    .unwrap();
    assert!(s.sync(WAIT));
    events(&s);
    s.inject(vec![key(KeyCode::Up, KeyModifiers::CONTROL, 60)])
        .unwrap();
    s.inject(typed("e", 60)).unwrap();
    assert!(s.sync(WAIT));
    s.apply(vec![Op::Focus { id: 40 }.to_value()]).unwrap();
    s.inject(typed("eel\n", 60)).unwrap();
    assert!(s.sync(WAIT));
    assert_eq!(
        events(&s),
        vec![
            Event::Action { name: "edit".into(), focus: Some(20) },
            Event::Submit { id: 40, value: "eel".into() },
        ]
    );
}

/// What arrives: keys `gap_ms` apart, or a paste (unset).
type Piece = (&'static str, Option<u64>);

/// What a composer sends and keeps of `pieces`.
fn sent(pieces: &[Piece]) -> (Vec<String>, String) {
    let s = session(40, 12);
    s.apply(vec![create(
        40,
        "composer",
        3,
        map(vec![("report_draft", true.into())]),
    )])
    .unwrap();
    let evs = pieces.iter().flat_map(|(text, gap_ms)| match gap_ms {
        Some(gap_ms) => typed(text, *gap_ms),
        None => vec![InputEv::Input(Input::Paste((*text).into()))],
    });
    s.inject(evs.collect()).unwrap();
    assert!(s.sync(WAIT));
    let (mut told, mut draft) = (Vec::new(), String::new());
    for ev in events(&s) {
        match ev {
            Event::Submit { value, .. } => {
                told.push(value.as_str().unwrap().to_owned());
                draft.clear();
            }
            Event::Change { value, .. } => {
                draft = get(&value, "draft")
                    .and_then(Value::as_str)
                    .unwrap()
                    .to_owned()
            }
            _ => {}
        }
    }
    (told, draft)
}

/// A paste that a console without marks sends as keys folds like any other.
#[test]
fn many_keys_at_once_are_one_paste() {
    let s = session(60, 12);
    let props = map(vec![("fold_paste", 5.0.into())]);
    s.apply(vec![create(40, "composer", 3, props)]).unwrap();
    let trace = (1..=300)
        .map(|n| format!("\tat line {n}\n"))
        .collect::<String>();
    s.inject(typed(&format!("Traceback\n{trace}"), 0)).unwrap();
    assert!(s.sync(WAIT));
    let screen = s.screen().unwrap().screen().join("\n");
    assert!(screen.contains("[Pasted text #1 +301 lines]"), "{screen}");
    s.inject(typed("\n", 60)).unwrap();
    assert!(s.sync(WAIT));
    let whole = format!("Traceback\n{trace}");
    let sent = Event::Submit { id: 40, value: whole.into() };
    let told = events(&s);
    assert!(told.contains(&sent), "{told:?}");
}

/// Waiting keys are read at once (0 ms); a held key repeats every 33 ms, a hand is slower.
#[test]
fn enter_sends_unless_more_of_a_paste_comes_behind_it() {
    const WAITING: Option<u64> = Some(0);
    const HELD: Option<u64> = Some(33);
    const BY_HAND: Option<u64> = Some(60);
    let cases: &[(&str, &[Piece], &[&str], &str)] = &[
        ("typed ahead", &[("hello\n", WAITING)], &["hello"], ""),
        ("a paste as keys", &[("a\nb", WAITING)], &[], "a\nb"),
        ("its last line ends too", &[("a\nb\n", WAITING)], &[], "a\nb\n"),
        ("an empty line in it", &[("a\n\nb", WAITING)], &[], "a\n\nb"),
        ("it breaks after a line", &[("a\n", WAITING), ("b\nc", Some(9))], &[], "a\nb\nc"),
        ("enter after a paste", &[("a\nb", WAITING), ("\n", BY_HAND)], &["a\nb"], ""),
        ("typing on after it", &[("a\nb", WAITING), ("cd\n", BY_HAND)], &["a\nbcd"], ""),
        ("a held key, then enter", &[("aaaa\n", HELD), ("b", BY_HAND)], &["aaaa"], "b"),
        ("a held key waiting", &[("aaaa\n", WAITING), ("b", BY_HAND)], &["aaaa"], "b"),
        ("enter held", &[("a", BY_HAND), ("\n\n\n", HELD), ("b", BY_HAND)], &["a"], "b"),
        ("enter held, waiting", &[("a\n\n\n", WAITING), ("b", BY_HAND)], &["a"], "b"),
        (
            "late, then all at once",
            &[("hel", BY_HAND), ("lo\n", Some(400))],
            &["hello"],
            "",
        ),
        (
            "enter came late with more",
            &[("a", BY_HAND), ("\n", Some(400)), ("b", WAITING)],
            &["a"],
            "b",
        ),
        ("a marked paste", &[("a\nb", None)], &[], "a\nb"),
        (
            "typed after one",
            &[("a\nb", None), ("\nc\nd\n", WAITING)],
            &["a\nb", "c", "d"],
            "",
        ),
    ];
    for (name, pieces, told, draft) in cases {
        let told = told.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
        assert_eq!(sent(pieces), (told, (*draft).to_owned()), "{name}");
    }
}

/// Terminal of macOS, with Option as the Meta key, puts an Esc before the sequence of an arrow;
/// crossterm reads Esc and then text, which would stop a turn and write "[A".
#[test]
fn an_arrow_with_an_esc_in_front_is_one_with_alt() {
    let key = |code, mods| InputEv::Typed { code, mods, gap: Duration::ZERO };
    let typed = |text: &str| -> Vec<InputEv> {
        text.chars()
            .map(|c| match c {
                '\x1b' => key(KeyCode::Esc, KeyModifiers::NONE),
                c if c.is_ascii_uppercase() => key(KeyCode::Char(c), KeyModifiers::SHIFT),
                c => key(KeyCode::Char(c), KeyModifiers::NONE),
            })
            .collect()
    };
    let read = |evs: Vec<InputEv>| -> Vec<(KeyCode, KeyModifiers)> {
        let mut source = Injected::new();
        source.push(evs);
        let mut reader = Reader::new(Meta::new(source));
        std::iter::from_fn(|| reader.read(Duration::from_secs(9)).unwrap())
            .map(|ev| match ev {
                InputEv::Input(Input::Key { code, mods, .. }) => (code, mods),
                other => panic!("{other:?}"),
            })
            .collect()
    };
    let (none, alt) = (KeyModifiers::NONE, KeyModifiers::ALT);

    for (sent, came) in [
        ("\x1b[A", vec![(KeyCode::Up, alt)]),
        ("\x1bOB", vec![(KeyCode::Down, alt)]),
        ("\x1b[3~", vec![(KeyCode::Delete, alt)]),
        ("\x1b[1;2D", vec![(KeyCode::Left, alt | KeyModifiers::SHIFT)]),
        (
            "\x1b[A\x1b[Bx",
            vec![
                (KeyCode::Up, alt),
                (KeyCode::Down, alt),
                (KeyCode::Char('x'), none),
            ],
        ),
        // nothing is lost of what is no key
        (
            "\x1b[z",
            vec![
                (KeyCode::Esc, none),
                (KeyCode::Char('['), none),
                (KeyCode::Char('z'), none),
            ],
        ),
        (
            "\x1bhi",
            vec![
                (KeyCode::Esc, none),
                (KeyCode::Char('h'), none),
                (KeyCode::Char('i'), none),
            ],
        ),
    ] {
        assert_eq!(read(typed(sent)), came, "{sent:?}");
    }

    // a person who types a bracket after Esc is slower
    let mut slow = typed("\x1b[A");
    slow[1] =
        InputEv::Typed { code: KeyCode::Char('['), mods: none, gap: Duration::from_millis(80) };
    assert_eq!(read(slow)[0], (KeyCode::Esc, none));
}

/// While a slow terminal answers, the engine reads the keys itself: they are what crossterm makes
/// of them.
#[test]
fn keys_that_come_among_the_answers_are_the_keys_that_were_pressed() {
    let (none, shift, alt, ctrl) = (
        KeyModifiers::NONE,
        KeyModifiers::SHIFT,
        KeyModifiers::ALT,
        KeyModifiers::CONTROL,
    );
    let cases = [
        (
            "aB珠é",
            vec![
                (KeyCode::Char('a'), none),
                (KeyCode::Char('B'), shift),
                (KeyCode::Char('珠'), none),
                (KeyCode::Char('é'), none),
            ],
        ),
        (
            "\r\t\x7f\x03\x00\x1b",
            vec![
                (KeyCode::Enter, none),
                (KeyCode::Tab, none),
                (KeyCode::Backspace, none),
                (KeyCode::Char('c'), ctrl),
                (KeyCode::Char(' '), ctrl),
                (KeyCode::Esc, none),
            ],
        ),
        (
            "\x1b\r\x1b珠\x1b[A\x1bOB\x1b[1;5C\x1b[Z",
            vec![
                (KeyCode::Enter, alt),
                (KeyCode::Char('珠'), alt),
                (KeyCode::Up, none),
                (KeyCode::Down, none),
                (KeyCode::Right, ctrl),
                (KeyCode::BackTab, shift),
            ],
        ),
        (
            "\x1b[3~\x1b[5;3~\x1bOP\x1b[15~\x1b[24~\x1b[<0;3;4M\x1b[?6q",
            vec![
                (KeyCode::Delete, none),
                (KeyCode::PageUp, alt),
                (KeyCode::F(1), none),
                (KeyCode::F(5), none),
                (KeyCode::F(12), none),
            ],
        ),
    ];
    for (sent, expected) in cases {
        let mut keys = Default::default();
        Bytes::default().read(sent.as_bytes(), &mut keys);
        let came: Vec<_> = keys
            .into_iter()
            .map(|ev| match ev {
                InputEv::Input(Input::Key { code, mods, .. }) => (code, mods),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(came, expected, "{sent:?}");
    }

    // a paste and a character that come in two pieces
    let (mut bytes, mut keys) = (Bytes::default(), Default::default());
    let sent = "\x1b[I\x1b[200~one\ntwo\x1b[201~珠".as_bytes();
    for piece in [
        &sent[..9],
        &sent[9..14],
        &sent[14..sent.len() - 1],
        &sent[sent.len() - 1..],
    ] {
        bytes.read(piece, &mut keys);
    }
    let came: Vec<_> = keys.into_iter().collect();
    assert!(
        matches!(&came[..], [
            InputEv::Focus(true),
            InputEv::Input(Input::Paste(text)),
            InputEv::Input(Input::Key { code: KeyCode::Char('珠'), .. }),
        ] if text == "one\ntwo"),
        "{came:?}"
    );
}

/// Answers that come after the start would stand in the input box as text.
#[test]
fn an_answer_that_comes_late_is_no_key_and_everything_else_is_one() {
    let read = |text: &str, late: bool| -> String {
        let key = |code, mods| InputEv::Typed { code, mods, gap: Duration::from_millis(1) };
        let mut chars = text.chars();
        let mut evs = Vec::new();
        while let Some(c) = chars.next() {
            evs.push(match c {
                // crossterm: Esc and a character are that one with Alt, BEL is ctrl+g
                '\x1b' => key(KeyCode::Char(chars.next().unwrap()), KeyModifiers::ALT),
                '\x07' => key(KeyCode::Char('g'), KeyModifiers::CONTROL),
                c => key(KeyCode::Char(c), KeyModifiers::NONE),
            });
        }
        let mut source = Injected::new();
        source.push(evs);
        let mut late = Late::new(source, late);
        std::iter::from_fn(|| late.next(Duration::from_secs(9)).unwrap())
            .map(|ev| match ev {
                InputEv::Input(Input::Key { code: KeyCode::Char(c), .. }) => c,
                other => panic!("{other:?}"),
            })
            .collect()
    };
    let answers = "a\x1b]11;rgb:ffff/ffff/ffff\x1b\\b\x1bP>|foot(1.2)\x1b\\c\x1b]11;rgb:0/0/0\x07d";
    assert_eq!(read(answers, true), "abcd");
    assert_eq!(read("x\x1b]y\x1bPz", true), "x]yPz", "alt+] and alt+P are keys");
    assert_eq!(read("\x1b]11\x1b\\", true), "]11\\", "no answer that is known");
    assert!(read(answers, false).len() > 40, "all were in time: these are keys");
}

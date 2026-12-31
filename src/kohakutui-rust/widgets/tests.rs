//! Stage: widgets. Components against their rendered lines and the events their keys raise.

use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::style::Modifier;
use ratatui::text::Span;

use super::{build, Component, Ctx, Emit, Input, Mouse, MouseAct, TextEditor, KINDS};
use crate::proto::value::map;
use crate::proto::Value;
use crate::text::{display_width, plain};

fn ctx() -> Ctx {
    let now = Instant::now();
    Ctx::new(now, now)
}

fn texts(c: &dyn Component, width: u16) -> Vec<String> {
    c.lines(width, &ctx()).iter().map(plain).collect()
}

/// Feeds keys, like a person typing; returns every emit.
fn keys(c: &mut dyn Component, keys: &[(KeyCode, KeyModifiers)]) -> Vec<Emit> {
    let mut out = Vec::new();
    for (code, mods) in keys {
        c.on_input(&Input::Key { code: *code, mods: *mods, pasted: false }, &mut out);
    }
    out
}

fn chars(s: &str) -> Vec<(KeyCode, KeyModifiers)> {
    s.chars()
        .map(|c| (KeyCode::Char(c), KeyModifiers::NONE))
        .collect()
}

#[test]
fn every_registered_kind_builds_and_renders_in_a_narrow_width() {
    for kind in KINDS {
        let c = build(kind, &Value::Map(vec![])).unwrap();
        for line in c.lines(12, &ctx()) {
            assert!(display_width(&plain(&line)) <= 12, "{kind}: {:?}", plain(&line));
        }
    }
    assert!(build("nope", &Value::Map(vec![])).is_err());
}

#[test]
fn editor_moves_by_grapheme_and_keeps_columns_across_lines() {
    let mut ed = TextEditor::default();
    ed.insert("中文ab\nxyz");
    ed.home();
    ed.right();
    assert!(ed.up());
    assert_eq!(&ed.text()[ed.cursor()..], "文ab\nxyz");
    ed.backspace();
    assert_eq!(ed.text(), "文ab\nxyz");
    assert!(!ed.up());
}

#[test]
fn editor_render_places_the_caret_on_wide_characters() {
    let mut ed = TextEditor::default();
    ed.insert("你好世界");
    let (lines, caret) = ed.render(5, Default::default());
    assert_eq!(lines.iter().map(plain).collect::<Vec<_>>(), vec!["你好", "世界"]);
    assert_eq!(caret, (1, 4));
    ed.home();
    ed.right();
    assert_eq!(ed.render(5, Default::default()).1, (0, 2));
}

#[test]
fn composer_submits_typed_text_and_clears() {
    let mut c = build("composer", &Value::Map(vec![])).unwrap();
    let mut seq = chars("hello");
    seq.push((KeyCode::Enter, KeyModifiers::NONE));
    let out = keys(c.as_mut(), &seq);
    assert_eq!(out, vec![Emit::Submit("hello".into())]);
    assert_eq!(texts(c.as_ref(), 40), vec!["› "]);
}

#[test]
fn composer_shift_enter_inserts_a_newline_and_history_walks_back() {
    let mut c = build("composer", &Value::Map(vec![])).unwrap();
    let mut seq = chars("a");
    seq.push((KeyCode::Enter, KeyModifiers::SHIFT));
    seq.extend(chars("b"));
    seq.push((KeyCode::Enter, KeyModifiers::NONE));
    let out = keys(c.as_mut(), &seq);
    assert_eq!(out, vec![Emit::Submit("a\nb".into())]);
    keys(c.as_mut(), &[(KeyCode::Up, KeyModifiers::NONE)]);
    assert_eq!(texts(c.as_ref(), 40), vec!["› a", "  b"]);
}

#[test]
fn a_dialog_says_what_esc_does_there() {
    let items = Value::Array(vec!["alpha".into()]);
    let picker = map(vec![("items", items), ("esc", "later".into())]);
    let prompt = map(vec![("question", "Name?".into()), ("esc", "later".into())]);
    for (kind, props) in [("picker", picker), ("prompt", prompt)] {
        let mut c = build(kind, &props).unwrap();
        let hint = texts(c.as_ref(), 80).pop().unwrap();
        assert!(hint.contains("· esc later"), "{hint}");
        c.update(&map(vec![("esc", Value::Nil)])).unwrap();
        let hint = texts(c.as_ref(), 80).pop().unwrap();
        assert!(hint.contains("· esc cancel"), "{hint}");
    }
}

fn click(row: u16, col: u16, width: u16) -> Mouse {
    Mouse { act: MouseAct::Click, row, col, width }
}

#[test]
fn a_picker_selects_the_clicked_row_and_scrolls_with_the_wheel() {
    let items = Value::Array(vec!["alpha".into(), "beta".into(), "gamma".into()]);
    let props = map(vec![("title", "Pick".into()), ("items", items)]);
    let mut p = build("picker", &props).unwrap();
    let mut out = Vec::new();

    // rows: title, filter, alpha, beta, gamma, hint
    assert!(!p.on_mouse(&click(1, 3, 30), &mut out), "the filter row selects nothing");
    assert!(!p.on_mouse(&click(5, 3, 30), &mut out), "neither does the hint");
    assert!(p.on_mouse(&click(3, 3, 30), &mut out));
    assert_eq!(out, vec![Emit::Select { index: 1, value: "beta".into() }]);

    let wheel = Mouse { act: MouseAct::ScrollDown, row: 0, col: 0, width: 30 };
    p.on_mouse(&wheel, &mut out);
    // the selected row is a full-width bar: compare its text
    let rows = texts(p.as_ref(), 30);
    assert!(rows.iter().any(|r| r.trim_end() == "› gamma"), "{rows:?}");
    assert!(!p.on_mouse(&wheel, &mut out), "on its last row it lets the wheel go on");
}

#[test]
fn a_picker_with_a_blank_placeholder_draws_its_filter_once_something_is_typed() {
    let items = Value::Array(vec!["allow".into(), "deny".into()]);
    let props = map(vec![
        ("title", "Run?".into()),
        ("items", items),
        ("placeholder", " ".into()),
    ]);
    let mut p = build("picker", &props).unwrap();
    let rows = |p: &dyn Component| -> Vec<String> {
        let rows = texts(p, 30);
        rows.iter().map(|r| r.trim_end().to_owned()).collect()
    };
    assert_eq!(rows(p.as_ref())[..3], ["Run?", "› allow", "  deny"]);
    assert_eq!(p.cursor(30), None);
    let mut out = Vec::new();
    assert!(p.on_mouse(&click(2, 3, 30), &mut out));
    assert_eq!(out, vec![Emit::Select { index: 1, value: "deny".into() }]);

    keys(p.as_mut(), &chars("d"));
    assert_eq!(rows(p.as_ref())[..3], ["Run?", "› d", "› deny"]);
    assert_eq!(p.cursor(30), Some((1, 3)));
}

#[test]
fn a_picker_unfolds_the_whole_detail_of_the_highlighted_row() {
    let row = |label: &str, detail: &str, group: &str| {
        let mut item = vec![("label", label.into()), ("detail", detail.into())];
        if !group.is_empty() {
            item.push(("group", group.into()));
        }
        map(item)
    };
    let long = "signs in with the browser and uses the plan you pay for";
    let items = Value::Array(vec![
        row("alpha", "short", ""),
        row("beta", long, ""),
        row("gamma", "", ""),
    ]);
    let mut p = build("picker", &map(vec![("items", items)])).unwrap();
    let down = [(KeyCode::Down, KeyModifiers::NONE)];
    let trimmed = |p: &dyn Component, w: u16| -> Vec<String> {
        texts(p, w)
            .iter()
            .map(|l| l.trim_end().to_owned())
            .collect()
    };

    // rows: filter, items, hint; the room for the longest detail is used while alpha needs none
    let first = trimmed(p.as_ref(), 40);
    let expected = [
        "› alpha  short",
        "  beta",
        "    signs in with the browser and uses",
        "    the plan you pay for",
        "  gamma",
    ];
    assert_eq!(first[1..6], expected);

    keys(p.as_mut(), &down);
    let second = trimmed(p.as_ref(), 40);
    assert_eq!(second.len(), first.len(), "moving does not change the height");
    let expected = [
        "  alpha  short",
        "› beta",
        "    signs in with the browser and uses",
        "    the plan you pay for",
        "  gamma",
    ];
    assert_eq!(second[1..6], expected);
    // where it fits beside the label nothing unfolds
    assert_eq!(trimmed(p.as_ref(), 80)[2], format!("› beta  {long}"));
    assert_eq!(trimmed(p.as_ref(), 80).len(), 5);

    // room for one of two: the first that is cut has it, and the chosen one before it
    let two = Value::Array(vec![
        row("alpha", "short", ""),
        row("beta", long, ""),
        row("delta", long, ""),
    ]);
    let mut q = build("picker", &map(vec![("items", two)])).unwrap();
    let cut = |rows: &[String]| -> Vec<bool> {
        ["beta  signs", "delta  signs"]
            .iter()
            .map(|t| rows.iter().any(|r| r.contains(t)))
            .collect()
    };
    let before = trimmed(q.as_ref(), 40);
    assert_eq!(cut(&before), [false, true], "{before:#?}");
    keys(q.as_mut(), &[(KeyCode::Up, KeyModifiers::NONE)]);
    let after = trimmed(q.as_ref(), 40);
    assert_eq!(cut(&after), [true, false], "{after:#?}");
    assert_eq!(before.len(), after.len());

    // a click below the detail finds the row that is drawn there, one on it its own
    let mut out = Vec::new();
    assert!(p.on_mouse(&click(4, 6, 40), &mut out));
    assert_eq!(out, vec![Emit::Select { index: 1, value: "beta".into() }]);
    out.clear();
    assert!(p.on_mouse(&click(5, 3, 40), &mut out));
    assert_eq!(out, vec![Emit::Select { index: 2, value: "gamma".into() }]);

    // beside a sidebar the body keeps one height over the categories
    let items = Value::Array(vec![row("alpha", "short", "one"), row("beta", long, "two")]);
    let props = vec![
        ("items", items),
        ("sidebar", true.into()),
        ("max_visible", 3.into()),
    ];
    let mut p = build("picker", &map(props)).unwrap();
    let one = trimmed(p.as_ref(), 60);
    keys(p.as_mut(), &[(KeyCode::Left, KeyModifiers::NONE), down[0]]);
    let two = trimmed(p.as_ref(), 60);
    assert_eq!(one.len(), two.len());
    let shown = two.join(" ");
    assert!(shown.contains("pay for") && !shown.contains('…'), "{two:#?}");
    out.clear();
    assert!(p.on_mouse(&click(2, 30, 60), &mut out), "a line of the detail");
    assert_eq!(out, vec![Emit::Select { index: 1, value: "beta".into() }]);

    // a text without end does not push the dialog off the screen
    let endless = Value::Array(vec![row("alpha", &"word ".repeat(400), "")]);
    let p = build("picker", &map(vec![("items", endless)])).unwrap();
    let rows = trimmed(p.as_ref(), 40);
    assert_eq!(rows.len(), 11);
    assert!(rows[9].ends_with('…'), "{rows:#?}");
}

/// The rows of `p` when it has `rows` of `width`, without the blanks at their ends.
fn in_room(p: &dyn Component, width: u16, rows: usize) -> Vec<String> {
    p.lines(width, &ctx().within(rows))
        .iter()
        .map(|l| plain(l).trim_end().to_owned())
        .collect()
}

#[test]
fn choices_to_compare_are_in_sight_together() {
    let row = |label: &str, detail: &str, value: &str| {
        map(vec![
            ("label", label.into()),
            ("detail", detail.into()),
            ("value", value.into()),
        ])
    };
    let answers = || {
        Value::Array(vec![
            row("✗", "Deny", "deny"),
            row("•", "Allow once", "once"),
            row("•", "Always allow changing files in this session", "session"),
            row("•", "Allow everything, never ask again", "all"),
        ])
    };
    let list = |items: Value, compare: bool| {
        let props = vec![
            ("items", items),
            ("placeholder", " ".into()),
            ("compare", compare.into()),
        ];
        build("picker", &map(props)).unwrap()
    };
    let down = [(KeyCode::Down, KeyModifiers::NONE)];
    let right = [(KeyCode::Right, KeyModifiers::NONE)];
    let hint = "  ↑↓ move · enter select · esc cancel";

    // room for each in a row: like every other list
    let mut p = list(answers(), true);
    assert_eq!(in_room(p.as_ref(), 60, 9), in_room(list(answers(), false).as_ref(), 60, 9));

    // too narrow: each one goes on under its beginning, and moving changes no row
    let narrow = [
        "› ✗  Deny",
        "  •  Allow once",
        "  •  Always allow changing files in",
        "     this session",
        "  •  Allow everything, never ask again",
        hint,
    ];
    assert_eq!(in_room(p.as_ref(), 39, 20), narrow);
    let mut out = Vec::new();
    assert!(p.on_mouse(&click(3, 6, 39), &mut out), "the second row of one");
    assert_eq!(out, vec![Emit::Select { index: 2, value: "session".into() }]);
    assert_eq!(in_room(p.as_ref(), 39, 20)[2], "› •  Always allow changing files in");

    // too few rows for that: the chosen one is whole, the others keep their ends
    keys(p.as_mut(), &[(KeyCode::Up, KeyModifiers::NONE)]);
    let few = in_room(p.as_ref(), 39, 4);
    let expected = [
        "  ✗  Deny",
        "› •  Allow once",
        "  •  Always allow chan…in this session",
    ];
    assert_eq!(few[..3], expected);
    assert!(few[3].starts_with("  1–3 of 4 · "), "{few:#?}");
    keys(p.as_mut(), &down);
    let whole = ["› •  Always allow changing files in", "     this session"];
    let few = in_room(p.as_ref(), 39, 4);
    assert_eq!(
        (few[0].as_str(), &few[1..3]),
        ("  •  Allow once", &whole.map(str::to_owned)[..])
    );
    assert!(few[3].starts_with("  2–3 of 4 · "), "{few:#?}");

    // too low: side by side, → and ↓ go on to the next, and the chosen one stays
    let mut p = list(answers(), true);
    let low = in_room(p.as_ref(), 90, 3);
    assert_eq!(
        low,
        [
            "› ✗  Deny     •  Allow once     •  Always allow changing files in this session",
            "  •  Allow everything, never ask again",
            hint,
        ]
    );
    keys(p.as_mut(), &[right[0], down[0]]);
    assert!(in_room(p.as_ref(), 90, 3)[0].contains("› •  Always"));
    let enter = [(KeyCode::Enter, KeyModifiers::NONE)];
    for (width, rows, chosen) in [(90, 20, "session"), (39, 4, "session"), (90, 3, "session")] {
        let seen = in_room(p.as_ref(), width, rows);
        assert!(seen.iter().any(|r| r.contains("› •  Always")), "{seen:#?}");
        let sent = keys(p.as_mut(), &enter);
        assert_eq!(sent, vec![Emit::Select { index: 2, value: chosen.into() }]);
    }

    // a click is for what was on the screen: a title that went since moves no answer under it
    p.update(&map(vec![("title", "Allow it?".into())])).unwrap();
    in_room(p.as_ref(), 90, 4);
    p.update(&map(vec![("title", Value::Nil)])).unwrap();
    out.clear();
    assert!(p.on_mouse(&click(1, 20, 90), &mut out));
    assert_eq!(out, vec![Emit::Select { index: 1, value: "once".into() }]);
    // nor does one that is another by now
    in_room(p.as_ref(), 90, 3);
    let other = Value::Array(vec![row("✗", "Deny", "deny"), row("•", "Delete it", "delete")]);
    p.update(&map(vec![("items", other)])).unwrap();
    out.clear();
    p.on_mouse(&click(0, 20, 90), &mut out);
    assert_eq!(out, vec![]);

    // details that are not whole side by side: rows around the chosen one
    let stores = Value::Array(vec![
        row("SQLite file", "one file, no server, good for one computer", "a"),
        row("PostgreSQL", "a server, many writers at once, needs an account", "b"),
        row("Plain files", "readable everywhere, no search index", "c"),
    ]);
    let mut p = list(stores, true);
    keys(p.as_mut(), &down);
    let two = in_room(p.as_ref(), 70, 3);
    assert_eq!(
        two[..2],
        [
            "  SQLite file  one file, no server, good for one computer",
            "› PostgreSQL  a server, many writers at once, needs an account",
        ]
    );
    assert!(two[2].starts_with("  1–2 of 3 · "), "{two:#?}");
    let whole = in_room(p.as_ref(), 39, 20).join(" ");
    let whole = whole.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(whole.contains("needs an account") && whole.contains("search index"), "{whole}");
    assert!(whole.contains("good for one") && !whole.contains('…'), "{whole}");

    // what is typed narrows them as in every list
    keys(p.as_mut(), &chars("post"));
    let found = in_room(p.as_ref(), 70, 3);
    assert_eq!(found[0], "› post");
    assert!(found[1].starts_with("› PostgreSQL  a server, "), "{found:#?}");
}

/// Signs count as many columns as the terminal draws, and are never cut in two.
#[test]
fn a_text_cut_in_the_middle_fits_its_columns() {
    use super::compare::cut_middle;
    for (text, width, shown) in [
        ("Always allow bash", 17, "Always allow bash"),
        ("Always allow bash", 9, "Alwa…bash"),
        ("這段對話裡都允許改檔案", 11, "這段…改檔案"),
        ("この会話では常に許可", 10, "この…許可"),
        ("👩‍💻👩‍💻 runs 👨‍👩‍👧👨‍👩‍👧", 7, "👩‍💻…👨‍👩‍👧👨‍👩‍👧"),
        ("e\u{301}e\u{301}e\u{301}e\u{301}", 3, "e\u{301}…e\u{301}"),
        ("這段對話", 1, "…"),
        ("這段對話", 0, ""),
    ] {
        let got = cut_middle(text, width);
        assert_eq!(got, shown, "{text} in {width}");
        assert!(crate::text::display_width(&got) <= width);
    }
}

#[test]
fn up_and_down_move_between_the_buttons_of_a_card() {
    let actions = Value::Array(vec!["a".into(), "b".into(), "c".into()]);
    let props = map(vec![("actions", actions), ("back", true.into())]);
    let mut card = build("card", &props).unwrap();
    let mut out = Vec::new();
    let press = |code| Input::Key { code, mods: KeyModifiers::NONE, pasted: false };
    assert!(!card.on_input(&press(KeyCode::Up), &mut out), "nothing above the first");
    assert!(card.on_input(&press(KeyCode::Down), &mut out));
    assert!(card.on_input(&press(KeyCode::Down), &mut out));
    assert!(!card.on_input(&press(KeyCode::Down), &mut out), "nothing below the last");
    assert!(card.on_input(&press(KeyCode::Up), &mut out));
    card.on_input(&press(KeyCode::Enter), &mut out);
    assert_eq!(out, vec![Emit::Select { index: 1, value: "b".into() }]);
}

#[test]
fn a_card_says_which_keys_choose() {
    let card = |labels: &[&str], width| {
        let actions = Value::Array(labels.iter().map(|&l| l.into()).collect());
        let card = build("card", &map(vec![("body", "Sure?".into()), ("actions", actions)]));
        texts(card.unwrap().as_ref(), width)
    };
    assert_eq!(card(&["Yes", "No"], 40), ["Sure?", " Yes    No    ←→ · enter"]);
    assert_eq!(card(&["Yes", "No"], 16), ["Sure?", " Yes    No   ", " ←→ · enter"]);
    assert_eq!(card(&["Close"], 40), ["Sure?", " Close    enter"]);
    assert_eq!(card(&[], 40), ["Sure?"]);
}

#[test]
fn card_and_confirm_buttons_answer_a_click() {
    let actions = Value::Array(vec!["Back".into(), "Kill".into()]);
    let props = map(vec![("title", "Task".into()), ("actions", actions)]);
    let mut card = build("card", &props).unwrap();
    let mut out = Vec::new();
    let shown = texts(card.as_ref(), 30);
    let kill_col = shown[1].find("Kill").unwrap() as u16;
    assert!(!card.on_mouse(&click(0, kill_col, 30), &mut out), "the title is not a button");
    assert!(card.on_mouse(&click(1, kill_col, 30), &mut out));
    assert_eq!(out, vec![Emit::Select { index: 1, value: "Kill".into() }]);

    let mut confirm = build("confirm", &map(vec![("question", "Sure?".into())])).unwrap();
    out.clear();
    assert!(confirm.on_mouse(&click(1, 1, 30), &mut out));
    assert_eq!(out, vec![Emit::Submit(Value::Boolean(true))]);
}

#[test]
fn back_makes_left_close_a_picker_or_card_with_reason_back() {
    let left = [(KeyCode::Left, KeyModifiers::NONE)];
    let back = vec![Emit::Close("back".into())];
    let items = Value::Array(vec!["a".into()]);
    let mut p = build("picker", &map(vec![("items", items), ("back", true.into())])).unwrap();
    assert_eq!(keys(p.as_mut(), &left), back);
    keys(p.as_mut(), &chars("ab"));
    // ← is never a caret key in a picker: with nothing to its left it goes back
    assert_eq!(keys(p.as_mut(), &left), back);

    let actions = Value::Array(vec!["x".into(), "y".into()]);
    let card_props = map(vec![("actions", actions), ("back", true.into())]);
    let mut card = build("card", &card_props).unwrap();
    assert_eq!(keys(card.as_mut(), &left), back);
}

#[test]
fn a_segmented_button_chooses_a_segment_with_left_and_right() {
    let none = KeyModifiers::NONE;
    let seg = |l: &str, v: &str| map(vec![("label", l.into()), ("value", v.into())]);
    let segments = Value::Array(vec![
        seg("● 2 creatures", "creatures"),
        seg("! 1 waiting", "approvals"),
    ]);
    let mut b = build("button", &map(vec![("segments", segments.clone())])).unwrap();
    assert_eq!(texts(b.as_ref(), 60), vec!["● 2 creatures  ·  ! 1 waiting"]);

    // focused: the chosen segment is the highlighted one; → moves it, ← at the start stays
    let focused = |b: &dyn Component| plain(&b.lines(60, &ctx().focused(true))[0]);
    assert!(focused(b.as_ref()).starts_with(" ● 2 creatures "));
    assert!(keys(b.as_mut(), &[(KeyCode::Right, none)]).is_empty());
    assert!(focused(b.as_ref()).ends_with(" ! 1 waiting "), "{}", focused(b.as_ref()));
    let out = keys(b.as_mut(), &[(KeyCode::Enter, none)]);
    assert_eq!(out, vec![Emit::Select { index: 1, value: "approvals".into() }]);

    // an update keeps the choice; a click picks the segment under it
    b.update(&map(vec![("segments", segments)])).unwrap();
    let mut out = Vec::new();
    b.on_mouse(&Mouse { act: MouseAct::Click, row: 0, col: 3, width: 60 }, &mut out);
    assert_eq!(out, vec![Emit::Select { index: 0, value: "creatures".into() }]);
}

#[test]
fn a_button_highlights_when_focused_and_selects_on_enter() {
    let props = map(vec![
        ("label", "2 tasks".into()),
        ("hint", "↓ to view".into()),
        ("focused_hint", "enter to view".into()),
        ("value", "tasks".into()),
    ]);
    let mut b = build("button", &props).unwrap();
    assert_eq!(texts(b.as_ref(), 40), vec!["2 tasks · ↓ to view"]);
    let lines = b.lines(40, &ctx().focused(true));
    assert_eq!(plain(&lines[0]), " 2 tasks  · enter to view");

    let enter = [(KeyCode::Enter, KeyModifiers::NONE)];
    let selected = vec![Emit::Select { index: 0, value: "tasks".into() }];
    assert_eq!(keys(b.as_mut(), &enter), selected);
    let typed = keys(b.as_mut(), &chars("x"));
    assert!(typed.is_empty(), "a button takes no text");
}

#[test]
fn composer_lets_down_go_when_it_has_nothing_below() {
    let mut c = build("composer", &Value::Map(vec![])).unwrap();
    let mut out = Vec::new();
    let down = Input::Key { code: KeyCode::Down, mods: KeyModifiers::NONE, pasted: false };
    assert!(!c.on_input(&down, &mut out), "an empty input with no history lets ↓ through");
}

#[test]
fn dialogs_leave_unused_letters_and_digits_for_the_input() {
    let mut confirm = build("confirm", &map(vec![("question", "Sure?".into())])).unwrap();
    let mut out = Vec::new();
    let key =
        |c: char| Input::Key { code: KeyCode::Char(c), mods: KeyModifiers::NONE, pasted: false };
    assert!(!confirm.on_input(&key('h'), &mut out), "only y and n are confirm's letters");
    assert!(confirm.on_input(&key('y'), &mut out));

    let actions = Value::Array(vec!["a".into(), "b".into()]);
    let mut card = build("card", &map(vec![("actions", actions)])).unwrap();
    assert!(!card.on_input(&key('7'), &mut out), "a digit with no button is not the card's");
    assert!(card.on_input(&key('2'), &mut out));
}

#[test]
fn a_boxed_composer_draws_its_border_and_keeps_the_caret_inside() {
    let props = map(vec![("boxed", true.into()), ("placeholder", "ask".into())]);
    let mut c = build("composer", &props).unwrap();
    assert_eq!(texts(c.as_ref(), 12), vec!["╭──────────╮", "│ > ask    │", "╰──────────╯"]);
    assert_eq!(c.cursor(12), Some((1, 4)));

    keys(c.as_mut(), &chars("abcdefghij"));
    let out = texts(c.as_ref(), 12);
    assert_eq!(out.len(), 4, "a long line wraps inside the box: {out:#?}");
    assert!(out.iter().all(|l| display_width(l) == 12), "{out:#?}");
    assert_eq!(texts(c.as_ref(), 6), vec!["› abcd", "  efgh", "  ij"], "too narrow to box");
}

#[test]
fn backslash_enter_inserts_a_newline_instead_of_submitting() {
    let mut c = build("composer", &map(vec![])).unwrap();
    let mut seq = chars("one\\");
    seq.push((KeyCode::Enter, KeyModifiers::NONE));
    seq.extend(chars("two"));
    seq.push((KeyCode::Enter, KeyModifiers::NONE));
    let out = keys(c.as_mut(), &seq);
    assert_eq!(out, vec![Emit::Submit("one\ntwo".into())]);
}

#[test]
fn rich_submit_tells_ctrl_enter_from_enter() {
    let mut c = build("composer", &map(vec![("rich_submit", true.into())])).unwrap();
    let mut seq = chars("hi");
    seq.push((KeyCode::Enter, KeyModifiers::CONTROL));
    seq.extend(chars("yo"));
    seq.push((KeyCode::Enter, KeyModifiers::NONE));
    // ctrl+s is the same "send now" where a terminal cannot tell ctrl+enter apart
    seq.extend(chars("go"));
    seq.push((KeyCode::Char('s'), KeyModifiers::CONTROL));
    let out = keys(c.as_mut(), &seq);
    let sub = |t: &str, now: bool| {
        Emit::Submit(Value::Map(vec![("text".into(), t.into()), ("now".into(), now.into())]))
    };
    assert_eq!(out, vec![sub("hi", true), sub("yo", false), sub("go", true)]);
}

#[test]
fn composer_submits_a_command_typed_in_full() {
    let cmds = Value::Array(vec![map(vec![("name", "model".into())]), "mode".into()]);
    let mut c = build("composer", &map(vec![("commands", cmds)])).unwrap();
    let mut seq = chars("/model");
    seq.push((KeyCode::Enter, KeyModifiers::NONE));
    let out = keys(c.as_mut(), &seq);
    assert_eq!(out, vec![Emit::Submit("/model".into())]);
}

#[test]
fn composer_completes_a_slash_command_before_submitting() {
    let cmds = Value::Array(vec![
        map(vec![("name", "model".into()), ("desc", "switch model".into())]),
        map(vec![("name", "clear".into())]),
    ]);
    let mut c = build("composer", &map(vec![("commands", cmds)])).unwrap();
    keys(c.as_mut(), &chars("/mo"));
    assert!(texts(c.as_ref(), 40).iter().any(|l| l.contains("/model")));
    let out = keys(c.as_mut(), &[(KeyCode::Enter, KeyModifiers::NONE)]);
    assert!(out.is_empty());
    assert_eq!(texts(c.as_ref(), 40)[0], "› /model ");
    let out = keys(c.as_mut(), &[(KeyCode::Enter, KeyModifiers::NONE)]);
    assert_eq!(out, vec![Emit::Submit("/model ".into())]);
}

#[test]
fn a_card_takes_an_answer_in_words() {
    let none = KeyModifiers::NONE;
    let actions = Value::Array(vec!["sea".into(), "none".into()]);
    let mut c = build("card", &map(vec![("actions", actions), ("words", true.into())])).unwrap();
    let draft = |text: &str| Emit::Change(map(vec![("draft", text.into())]));
    assert_eq!(keys(c.as_mut(), &chars("在1")), vec![draft("在"), draft("在1")]);
    assert_eq!(texts(c.as_ref(), 60)[0], "› 在1");
    let out = keys(c.as_mut(), &[(KeyCode::Enter, none)]);
    assert_eq!(out, vec![Emit::Submit("在1".into())]);
    let out = keys(c.as_mut(), &[(KeyCode::Backspace, none), (KeyCode::Backspace, none)]);
    assert_eq!(out, vec![draft("在"), draft("")]);
    // with nothing written the buttons are back, and a digit chooses one
    let out = keys(c.as_mut(), &chars("1"));
    assert_eq!(out, vec![Emit::Select { index: 0, value: "sea".into() }]);
}

#[test]
fn picker_filters_fuzzily_and_selects_the_original_index() {
    let items = Value::Array(vec!["gpt-5".into(), "claude-opus".into(), "gemini-pro".into()]);
    let mut p = build("picker", &map(vec![("items", items)])).unwrap();
    // before the first is the last, and after it the first
    let round = [KeyCode::Up, KeyCode::Enter, KeyCode::Down, KeyCode::Enter];
    let out = keys(p.as_mut(), &round.map(|key| (key, KeyModifiers::NONE)));
    let last = Emit::Select { index: 2, value: "gemini-pro".into() };
    assert_eq!(out, vec![last, Emit::Select { index: 0, value: "gpt-5".into() }]);
    keys(p.as_mut(), &chars("cop"));
    let shown = texts(p.as_ref(), 40);
    assert!(shown.iter().any(|l| l.contains("claude-opus")), "{shown:?}");
    assert!(!shown.iter().any(|l| l.contains("gpt-5")), "{shown:?}");
    let out = keys(p.as_mut(), &[(KeyCode::Enter, KeyModifiers::NONE)]);
    assert_eq!(out, vec![Emit::Select { index: 1, value: "claude-opus".into() }]);
}

#[test]
fn picker_rows_with_choices_group_open_on_current_and_cycle_options() {
    let none = KeyModifiers::NONE;
    let opts = |v: &[&str]| Value::Array(v.iter().map(|o| (*o).into()).collect());
    let model = |name: &str, group: &str, current: bool, choices: Value| {
        map(vec![
            ("label", name.into()),
            ("value", format!("{group}/{name}").as_str().into()),
            ("group", group.into()),
            ("current", current.into()),
            ("choices", choices),
            ("chosen", map(vec![("reasoning", "high".into())])),
        ])
    };
    let groups = Value::Array(vec![
        Value::Array(vec!["reasoning".into(), opts(&["low", "high", "max"])]),
        Value::Array(vec!["speed".into(), opts(&["normal", "fast"])]),
    ]);
    let items = Value::Array(vec![
        model("gpt-5.5", "openai", false, Value::Array(vec![])),
        model("gpt-6-astra", "codex", true, groups),
        model("gpt-5.4", "codex", false, Value::Array(vec![])),
    ]);
    let mut p = build("picker", &map(vec![("items", items)])).unwrap();

    let shown = texts(p.as_ref(), 80);
    assert!(
        shown.contains(&"openai".to_owned()) && shown.contains(&"codex".to_owned()),
        "{shown:?}"
    );
    let row = shown.iter().find(|l| l.contains("gpt-6-astra")).unwrap();
    assert!(row.starts_with("› gpt-6-astra  [reasoning=high]  [speed=normal]"), "{row}");
    let hint = shown.last().unwrap();
    assert!(hint.contains("↑↓ move") && hint.contains("→ options"), "{hint}");

    // → focuses the options; ↑↓ change the focused one, → moves to the next group
    keys(p.as_mut(), &[(KeyCode::Right, none)]);
    let hint = texts(p.as_ref(), 80).last().unwrap().clone();
    assert!(hint.contains("↑↓ change reasoning") && hint.contains("← list"), "{hint}");
    let seq = [
        (KeyCode::Down, none),
        (KeyCode::Right, none),
        (KeyCode::Up, none),
    ];
    assert!(keys(p.as_mut(), &seq).is_empty());
    let out = keys(p.as_mut(), &[(KeyCode::Enter, none)]);
    let chosen = map(vec![("reasoning", "max".into()), ("speed", "fast".into())]);
    let value = Value::Map(vec![
        ("value".into(), "codex/gpt-6-astra".into()),
        ("choices".into(), chosen),
    ]);
    assert_eq!(out, vec![Emit::Select { index: 1, value }]);

    // the filter matches the group too; plain rows still select their plain value
    keys(p.as_mut(), &chars("open"));
    let out = keys(p.as_mut(), &[(KeyCode::Enter, none)]);
    assert_eq!(out, vec![Emit::Select { index: 0, value: "openai/gpt-5.5".into() }]);
}

#[test]
fn a_multi_picker_ticks_with_space_and_answers_every_ticked_value_in_order() {
    let none = KeyModifiers::NONE;
    let item = |v: &str, checked: bool| {
        map(vec![
            ("label", v.into()),
            ("value", v.into()),
            ("checked", checked.into()),
        ])
    };
    let items = Value::Array(vec![item("red", false), item("green", true), item("blue", false)]);
    let mut p = build("picker", &map(vec![("items", items), ("multi", true.into())])).unwrap();
    let rows = texts(p.as_ref(), 40);
    assert_eq!(rows[1].trim_end(), "› ☐ red");
    assert_eq!(rows[2].trim_end(), "  ☑ green");
    assert!(rows.last().unwrap().contains("space tick"));

    // tick blue (after green in item order), untick nothing else; enter answers both
    let seq = [
        (KeyCode::Down, none),
        (KeyCode::Down, none),
        (KeyCode::Char(' '), none),
    ];
    assert!(keys(p.as_mut(), &seq).is_empty(), "space ticks, it does not filter");
    let out = keys(p.as_mut(), &[(KeyCode::Enter, none)]);
    let picked = Value::Array(vec!["green".into(), "blue".into()]);
    assert_eq!(out, vec![Emit::Select { index: 2, value: picked }]);

    // nothing ticked: enter answers the highlighted row alone
    let items = Value::Array(vec![item("a", false), item("b", false)]);
    let mut p = build("picker", &map(vec![("items", items), ("multi", true.into())])).unwrap();
    let out = keys(p.as_mut(), &[(KeyCode::Down, none), (KeyCode::Enter, none)]);
    let only = Value::Array(vec!["b".into()]);
    assert_eq!(out, vec![Emit::Select { index: 1, value: only }]);
}

#[test]
fn the_focused_area_is_tinted_and_its_selected_row_is_a_selection_bar() {
    use crate::text::theme;
    let none = KeyModifiers::NONE;
    let item = |name: &str, group: &str| {
        map(vec![
            ("label", name.into()),
            ("value", name.into()),
            ("group", group.into()),
        ])
    };
    let items = Value::Array(vec![item("a1", "alpha"), item("a2", "alpha"), item("b1", "beta")]);
    let props = map(vec![
        ("items", items),
        ("sidebar", true.into()),
        ("max_visible", 3.into()),
    ]);
    let mut p = build("picker", &props).unwrap();
    let tint = theme::focus_area().bg.expect("the default theme tints");
    let bar = theme::selection_bg().bg.unwrap();
    assert_ne!(tint, bar, "the area and the selection must look different");

    // backgrounds of the sections column and of the list column on body row `r`
    // the column fits the longest section name ("alpha" + 8); then "│ " separates the list
    let side_w = 13;
    let bgs = |p: &dyn Component, r: usize| {
        let line = &p.lines(50, &ctx())[1 + r];
        let (mut col, mut side, mut list) = (0usize, Vec::new(), Vec::new());
        for span in &line.spans {
            let w = crate::text::display_width(&span.content);
            match col {
                c if c < side_w => side.push(span.style.bg),
                c if c >= side_w + 2 => list.push(span.style.bg),
                _ => {}
            }
            col += w;
        }
        (side, list)
    };

    // list focused: the list is tinted, its selected row is the bar, the sections are plain
    let (side, list) = bgs(p.as_ref(), 0);
    assert!(side.iter().all(|b| b.is_none() || *b == Some(bar)), "{side:?}");
    assert!(list.iter().skip(1).all(|b| *b == Some(bar)), "selected row: {list:?}");
    let (_, list) = bgs(p.as_ref(), 1);
    assert!(list.iter().skip(1).all(|b| *b == Some(tint)), "other rows: {list:?}");

    // sections focused: now the column is tinted and the current section is the bar
    keys(p.as_mut(), &[(KeyCode::Left, none)]);
    let (side, list) = bgs(p.as_ref(), 1);
    assert!(side.iter().all(|b| *b == Some(tint)), "{side:?}");
    assert!(list.iter().all(|b| b.is_none()), "the list is no longer tinted: {list:?}");
    let (side, _) = bgs(p.as_ref(), 0);
    assert!(side.contains(&Some(bar)), "current section: {side:?}");

    // rows past a short section keep the separator in its column, focused area or not
    for zone_key in [KeyCode::Right, KeyCode::Left] {
        keys(p.as_mut(), &[(zone_key, none)]);
        let rows = texts(p.as_ref(), 50);
        let cols: Vec<usize> = rows[1..4]
            .iter()
            .map(|r| r.chars().position(|c| c == '│').unwrap())
            .collect();
        assert!(cols.iter().all(|c| *c == side_w), "{rows:#?}");
    }
}

#[test]
fn a_sidebar_picker_lists_one_category_at_a_time_and_follows_the_filter() {
    let none = KeyModifiers::NONE;
    let opts = |v: &[&str]| Value::Array(v.iter().map(|o| (*o).into()).collect());
    let item = |name: &str, group: &str, current: bool| {
        let choices = Value::Array(vec![
            Value::Array(vec!["reasoning".into(), opts(&["low", "high"])]),
            Value::Array(vec!["speed".into(), opts(&["normal", "fast"])]),
        ]);
        map(vec![
            ("label", name.into()),
            ("value", format!("{group}/{name}").as_str().into()),
            ("group", group.into()),
            ("current", current.into()),
            (
                "choices",
                if group == "codex" {
                    choices
                } else {
                    Value::Array(vec![])
                },
            ),
        ])
    };
    let items = Value::Array(vec![
        item("gpt-5.5", "openai", false),
        item("gpt-6-astra", "codex", true),
        item("gpt-5.4", "codex", false),
        item("claude-opus", "anthropic", false),
    ]);
    let props = map(vec![
        ("items", items),
        ("sidebar", true.into()),
        ("max_visible", 4.into()),
    ]);
    let mut p = build("picker", &props).unwrap();

    // opens on the current item's category; the column counts items per category
    let shown = texts(p.as_ref(), 70);
    let rows = &shown[1..5];
    let first = rows[0].starts_with("  openai") && rows[0].contains("1 │ › gpt-6-astra");
    assert!(first, "{shown:#?}");
    let second = rows[1].starts_with("› codex") && rows[1].contains("2 │   gpt-5.4");
    assert!(second, "{shown:#?}");
    assert!(
        shown
            .iter()
            .all(|l| !l.contains("gpt-5.5") && !l.contains("claude")),
        "{shown:#?}"
    );
    assert_eq!(shown.len(), 6, "title-less: filter, 4 fixed rows, hint");
    assert!(shown[5].contains("← sections") && shown[5].contains("→ options"), "{shown:#?}");

    // ← focuses the sections: ↓ is the next section there, not the next item
    keys(p.as_mut(), &[(KeyCode::Left, none)]);
    let hint = texts(p.as_ref(), 70)[5].clone();
    assert!(hint.contains("↑↓ section") && hint.contains("→ list"), "{hint}");
    keys(p.as_mut(), &[(KeyCode::Down, none)]);
    assert!(texts(p.as_ref(), 70)
        .iter()
        .any(|l| l.contains("claude-opus")));
    keys(p.as_mut(), &[(KeyCode::Up, none)]);
    // → back to the list, → into the options, → to the speed group, ↓ to fast
    let seq = [
        (KeyCode::Right, none),
        (KeyCode::Right, none),
        (KeyCode::Right, none),
        (KeyCode::Down, none),
        (KeyCode::Enter, none),
    ];
    let out = keys(p.as_mut(), &seq);
    let chosen = map(vec![("reasoning", "low".into()), ("speed", "fast".into())]);
    let value = Value::Map(vec![
        ("value".into(), "codex/gpt-6-astra".into()),
        ("choices".into(), chosen),
    ]);
    assert_eq!(out, vec![Emit::Select { index: 1, value }]);

    // typing always filters (and gives the keys to the list); with no match here the list
    // moves to a category that has one
    keys(p.as_mut(), &chars("opus"));
    assert!(texts(p.as_ref(), 70).last().unwrap().contains("↑↓ move"));
    let shown = texts(p.as_ref(), 70);
    assert!(shown.iter().any(|l| l.starts_with("› anthropic")), "{shown:#?}");
    assert!(shown[1].contains("│ › claude-opus"), "{shown:#?}");
    assert!(
        shown
            .iter()
            .any(|l| l.starts_with("  codex") && l.contains(" 0 │")),
        "{shown:#?}"
    );

    // nothing matches yet: the list goes to the first match that is appended, and stays
    // there when another category gets one
    keys(p.as_mut(), &chars("-9"));
    for group in ["openai", "codex"] {
        p.append(&Value::Array(vec![item("opus-9", group, false)]))
            .unwrap();
        let shown = texts(p.as_ref(), 70);
        assert!(shown.iter().any(|l| l.starts_with("› openai")), "{shown:#?}");
        assert!(shown[1].contains("│ › opus-9"), "{shown:#?}");
    }

    // `section` opens on a named section
    let named = map(vec![
        (
            "items",
            Value::Array(vec![item("x", "openai", false), item("y", "anthropic", false)]),
        ),
        ("sidebar", true.into()),
        ("section", "anthropic".into()),
    ]);
    let q = build("picker", &named).unwrap();
    assert!(texts(q.as_ref(), 70).iter().any(|l| l.contains("› y")));

    // narrow: a tab row instead of the column
    let narrow = texts(p.as_ref(), 40);
    assert!(narrow[1].contains("openai · codex · anthropic"), "{narrow:#?}");
}

#[test]
fn a_scroll_box_windows_its_content_follows_the_tail_and_maps_action_keys() {
    use ratatui::text::Line;
    let none = KeyModifiers::NONE;
    let keys_map = map(vec![("k", "stop".into())]);
    let props = map(vec![
        ("height", 3.into()),
        ("keys", keys_map),
        ("dock", "input".into()),
    ]);
    let mut sc = build("scroll", &props).unwrap();
    let content = |n: usize| {
        (0..n)
            .map(|i| Line::from(format!("line {i}")))
            .collect::<Vec<_>>()
    };
    let shown = |sc: &dyn Component, n: usize| -> Vec<String> {
        sc.frame_children(content(n), 60)
            .iter()
            .map(crate::text::plain)
            .collect()
    };

    // follows the tail, with a hint naming the range, the keys and esc
    let rows = shown(sc.as_ref(), 10);
    assert_eq!(&rows[..3], ["line 7", "line 8", "line 9"]);
    assert!(
        rows[3].contains("8–10 of 10")
            && rows[3].contains("k stop")
            && rows[3].contains("esc close")
    );

    // ↑ scrolls back, home goes to the top, new content does not move a scrolled view
    keys(sc.as_mut(), &[(KeyCode::Up, none)]);
    assert_eq!(shown(sc.as_ref(), 10)[..3], ["line 6", "line 7", "line 8"]);
    keys(sc.as_mut(), &[(KeyCode::Home, none)]);
    assert_eq!(shown(sc.as_ref(), 10)[0], "line 0");
    keys(sc.as_mut(), &[(KeyCode::End, none)]);
    assert_eq!(
        shown(sc.as_ref(), 12)[..3],
        ["line 9", "line 10", "line 11"],
        "back to following"
    );

    // a text to read opens at its first line and goes on from there
    let top = map(vec![("height", 3.into()), ("top", true.into())]);
    let mut text = build("scroll", &top).unwrap();
    assert_eq!(shown(text.as_ref(), 10)[..3], ["line 0", "line 1", "line 2"]);
    keys(text.as_mut(), &[(KeyCode::Down, none)]);
    assert_eq!(shown(text.as_ref(), 10)[..3], ["line 1", "line 2", "line 3"]);

    // a mapped key selects its action; an unmapped one is not consumed
    let out = keys(sc.as_mut(), &chars("k"));
    assert_eq!(out, vec![Emit::Select { index: 0, value: "stop".into() }]);
    assert!(!sc.on_input(
        &Input::Key { code: KeyCode::Char('z'), mods: none, pasted: false },
        &mut Vec::new()
    ));

    // short content is shown whole, with no range in the hint
    let rows = shown(sc.as_ref(), 2);
    assert_eq!(&rows[..2], ["line 0", "line 1"]);
    assert!(!rows[2].contains(" of "));
}

#[test]
fn a_secret_prompt_draws_dots_and_answers_the_real_text() {
    let props = map(vec![("question", "API key".into()), ("secret", true.into())]);
    let mut p = build("prompt", &props).unwrap();
    keys(p.as_mut(), &chars("sk-abc"));
    let shown = texts(p.as_ref(), 40);
    assert_eq!(shown[1], "› ••••••");
    assert!(!shown.iter().any(|l| l.contains("sk-abc")));
    assert_eq!(p.cursor(40), Some((1, 8)));
    let out = keys(p.as_mut(), &[(KeyCode::Enter, KeyModifiers::NONE)]);
    assert_eq!(out, vec![Emit::Submit("sk-abc".into())]);
}

#[test]
fn confirm_and_card_emit_their_choice() {
    let mut c = build("confirm", &map(vec![("question", "Go?".into())])).unwrap();
    assert_eq!(keys(c.as_mut(), &chars("y")), vec![Emit::Submit(Value::Boolean(true))]);
    let actions = Value::Array(vec![
        map(vec![("id", "ok".into()), ("label", "OK".into())]),
        map(vec![("id", "no".into()), ("label", "Cancel".into())]),
    ]);
    let mut card = build("card", &map(vec![("actions", actions)])).unwrap();
    let out = keys(
        card.as_mut(),
        &[
            (KeyCode::Right, KeyModifiers::NONE),
            (KeyCode::Enter, KeyModifiers::NONE),
        ],
    );
    assert_eq!(out, vec![Emit::Select { index: 1, value: "no".into() }]);
}

#[test]
fn log_rewrites_the_line_on_carriage_return_and_keeps_the_tail() {
    let mut log = build("log", &map(vec![("height", 2.into())])).unwrap();
    log.append(&"a\nb\nprogress 10%\rprogress 90%\n".into())
        .unwrap();
    assert_eq!(texts(log.as_ref(), 40), vec!["b", "progress 90%"]);
    assert!(log.append(&Value::from(3)).is_err());
}

#[test]
fn sparkline_marks_nan_as_a_gap() {
    let mut s = build("sparkline", &map(vec![("label", "loss".into())])).unwrap();
    s.append(&Value::Array(vec![Value::F64(1.0), Value::F64(f64::NAN), Value::F64(0.5)]))
        .unwrap();
    let line = &texts(s.as_ref(), 40)[0];
    assert!(line.starts_with("loss █·▁"), "{line:?}");
}

#[test]
fn cell_header_shows_title_detail_and_only_meaningful_status() {
    let props = map(vec![
        ("role", "tool".into()),
        ("title", "bash".into()),
        ("detail", "pytest -q".into()),
        ("status", "running".into()),
        ("tone", "tool".into()),
    ]);
    let mut c = build("cell", &props).unwrap();
    let header = texts(c.as_ref(), 40);
    assert_eq!(header.len(), 1);
    assert!(
        header[0].ends_with("bash  pytest -q"),
        "running is shown by the spinner: {header:?}"
    );
    c.update(&map(vec![("status", "waiting for approval".into())]))
        .unwrap();
    assert!(texts(c.as_ref(), 60)[0].starts_with("⚙ bash  pytest -q  waiting for approval"));
    c.update(&map(vec![("status", "interrupted".into())]))
        .unwrap();
    assert_eq!(texts(c.as_ref(), 60)[0], "○ bash  pytest -q");
}

#[test]
fn chart_keeps_the_whole_run_and_draws_it_across_the_width() {
    let mut c = build("chart", &map(vec![("label", "loss".into()), ("height", 4.into())])).unwrap();
    let falling: Vec<Value> = (0..1000)
        .map(|i| Value::F64(10.0 - i as f64 / 100.0))
        .collect();
    c.append(&map(vec![("loss", Value::Array(falling))]))
        .unwrap();
    c.append(&map(vec![("ema", 5.into())])).unwrap();

    let out = texts(c.as_ref(), 40);
    assert_eq!(out.len(), 1 + 4 + 1, "header, 4 plot rows, x axis: {out:#?}");
    assert!(out[0].starts_with("loss  ■ loss 0.0100  ■ ema 5.0000"), "{out:#?}");
    assert!(out.iter().all(|l| display_width(l) <= 40), "{out:#?}");
    assert!(out[5].ends_with("1000"), "the x axis spans the whole run: {out:#?}");

    let top = out[1].chars().skip_while(|c| *c != '┤').nth(1);
    assert!(top.is_some_and(|c| c != ' '), "the curve starts at the top left: {out:#?}");
    let bottom_last = out[4].trim_end().chars().last();
    assert!(bottom_last.is_some_and(|c| ('\u{2800}'..='\u{28ff}').contains(&c)), "{out:#?}");
}

#[test]
fn chart_halves_its_points_past_max_points_but_keeps_counting() {
    let props = map(vec![("label", "x".into()), ("max_points", 100.into())]);
    let mut c = build("chart", &props).unwrap();
    for i in 0..1000 {
        c.append(&Value::F64(f64::from(i))).unwrap();
    }
    c.append(&Value::F64(f64::NAN)).unwrap();
    let out = texts(c.as_ref(), 40);
    assert!(out[0].contains("(1 nan)"), "{out:#?}");
    assert!(out.last().unwrap().ends_with("1001"), "{out:#?}");
    assert!(c.append(&"text".into()).is_err());
}

#[test]
fn progress_shows_value_total_and_percentage() {
    let p = build(
        "progress",
        &map(vec![
            ("value", 25.into()),
            ("total", 100.into()),
            ("label", "epoch".into()),
        ]),
    )
    .unwrap();
    let line = &texts(p.as_ref(), 60)[0];
    assert!(line.starts_with("epoch ━"), "{line:?}");
    assert!(line.contains("25/100  25%"), "{line:?}");
    assert!(display_width(line) <= 60);
}

#[test]
fn a_still_progress_is_a_short_line_without_a_speed() {
    let props = |v: i64| {
        map(vec![
            ("value", v.into()),
            ("total", 50.into()),
            ("label", "Moved".into()),
            ("still", true.into()),
        ])
    };
    let mut p = build("progress", &props(10)).unwrap();
    std::thread::sleep(Duration::from_millis(70));
    p.update(&props(34)).unwrap();
    let line = texts(p.as_ref(), 100).remove(0);
    assert!(line.ends_with(" 34/50  68%") && line.starts_with("Moved ━"), "{line}");
    assert_eq!(line.matches(['━', '─']).count(), 40, "{line}");
    p.update(&map(vec![("total", 100.into())])).unwrap();
    let line = texts(p.as_ref(), 60).remove(0);
    assert!(line.ends_with("─  34%"), "{line}");
}

#[test]
fn table_reads_rows_as_arrays_or_maps() {
    let cols = Value::Array(vec![
        map(vec![("key", "n".into()), ("label", "Name".into())]),
        "v".into(),
    ]);
    let mut t = build("table", &map(vec![("columns", cols)])).unwrap();
    t.append(&map(vec![("n", "a".into()), ("v", 1.into())]))
        .unwrap();
    t.append(&Value::Array(vec!["bb".into(), 22.into()]))
        .unwrap();
    let out = texts(t.as_ref(), 40);
    assert_eq!(out[0], "Name │ v ");
    assert_eq!(out[2], "a    │ 1 ");
    assert_eq!(out[3], "bb   │ 22");
}

#[test]
fn a_table_sets_numbers_right_and_its_header_chooses_a_column() {
    let cols = Value::Array(vec![
        "name".into(),
        map(vec![
            ("key", "n".into()),
            ("label", "Count".into()),
            ("align", "right".into()),
        ]),
    ]);
    let rows = Value::Array(vec![
        Value::Array(vec!["a".into(), 7.into()]),
        Value::Array(vec!["b".into(), 123.into()]),
    ]);
    let props = vec![("columns", cols), ("rows", rows), ("borders", false.into())];
    let mut t = build("table", &map(props)).unwrap();
    assert_eq!(
        texts(t.as_ref(), 40),
        vec![
            "name   Count",
            "────────────",
            "a          7",
            "b        123"
        ]
    );
    assert!(!t.focusable(), "nothing to choose");

    t.update(&map(vec![
        ("sortable", true.into()),
        ("sorted", map(vec![("key", "n".into()), ("desc", true.into())])),
    ]))
    .unwrap();
    assert!(t.focusable());
    assert_eq!(texts(t.as_ref(), 40)[0], "name     Count ▾");
    let none = KeyModifiers::NONE;
    let got = keys(
        t.as_mut(),
        &[
            (KeyCode::Right, none),
            (KeyCode::Right, none),
            (KeyCode::Enter, none),
        ],
    );
    let count = Emit::Select { index: 1, value: "n".into() };
    assert_eq!(got, vec![count], "the last column holds");
    // a click on a name; one on a row is not the header's
    let click = |t: &mut dyn Component, col, row| {
        let mut out = Vec::new();
        t.on_mouse(&Mouse { act: MouseAct::Click, col, row, width: 40 }, &mut out);
        out
    };
    assert_eq!(click(t.as_mut(), 2, 0), vec![Emit::Select { index: 0, value: "name".into() }]);
    assert_eq!(click(t.as_mut(), 10, 0), vec![Emit::Select { index: 1, value: "n".into() }]);
    assert!(click(t.as_mut(), 2, 2).is_empty());
}

#[test]
fn text_runs_keep_their_styles_and_later_rows_hang() {
    let run = |text: &str, key: &'static str, v: Value| map(vec![("text", text.into()), (key, v)]);
    let spans = Value::Array(vec![
        run("✓ ", "tone", "ok".into()),
        "one two".into(),
        run(" three", "bold", true.into()),
    ]);
    let t = build("text", &map(vec![("spans", spans), ("hang", 2.into())])).unwrap();
    assert_eq!(texts(t.as_ref(), 11), vec!["✓ one two", "  three"]);
    let rows = t.lines(11, &ctx());
    let bold = |line: &ratatui::text::Line| {
        line.spans.iter().any(|s| {
            s.style
                .add_modifier
                .contains(ratatui::style::Modifier::BOLD)
        })
    };
    assert!(!bold(&rows[0]) && bold(&rows[1]));
    let lines = Value::Array(vec!["a b".into(), "c\nd".into()]);
    let two = build("text", &map(vec![("spans", lines), ("hang", 1.into())])).unwrap();
    assert_eq!(texts(two.as_ref(), 20), vec!["a bc", "d"], "a run may end a line");
    // too narrow for the hang: plain wrapping, nothing lost
    assert_eq!(texts(t.as_ref(), 3).concat().replace(' ', ""), "✓onetwothree");
}

#[test]
fn text_of_code_keeps_its_indentation_line_by_line() {
    let value = "+    one two six\n plain";
    let t = build("text", &map(vec![("value", value.into()), ("code", true.into())])).unwrap();
    assert_eq!(texts(t.as_ref(), 14), vec!["+    one two", "       six", " plain"]);
}

#[test]
fn a_bar_stands_at_every_row_and_a_heading_before_its_rule() {
    let bar = build("frame", &map(vec![("bar", true.into()), ("title", "Take care".into())]));
    let bar = bar.unwrap();
    assert_eq!(texts(bar.as_ref(), 8), vec!["▌ Take", "▌ care"]);
    assert_eq!(bar.inset(), 2);
    let body = vec![ratatui::text::Line::from("text")];
    assert_eq!(plain(&bar.frame_children(body, 20)[0]), "▌ text");
    let quote = build("frame", &map(vec![("bar", true.into())])).unwrap();
    assert!(texts(quote.as_ref(), 20).is_empty(), "no row without a title");
    let props = map(vec![("label", "Section".into()), ("heading", true.into())]);
    let rule = build("divider", &props).unwrap();
    assert_eq!(texts(rule.as_ref(), 12), vec!["Section ────"]);
    assert_eq!(texts(rule.as_ref(), 7), vec!["Section"]);
}

#[test]
fn an_area_is_filled_from_zero_with_the_lower_series_in_front() {
    let props = map(vec![
        ("mode", "area".into()),
        ("height", 4.into()),
        ("digits", 0.into()),
        ("clear", true.into()),
    ]);
    let mut c = build("chart", &props).unwrap();
    c.append(&map(vec![
        ("low", numbers(&[2.0, 2.0])),
        ("high", numbers(&[8.0, 4.0])),
    ]))
    .unwrap();
    let rows = texts(c.as_ref(), 13);
    let plot: Vec<String> = rows[1..5]
        .iter()
        .map(|r| r.chars().skip(3).collect())
        .collect();
    assert!(rows[4].starts_with("0 ┤"), "{rows:#?}");
    assert!(plot[0].starts_with('█') && plot[0].ends_with(' '), "{rows:#?}");
    assert!(plot[3].chars().all(|g| g != ' '), "{rows:#?}");
    let foot = &c.lines(13, &ctx())[4];
    let styles: Vec<_> = foot.spans[1..].iter().map(|s| s.style).collect();
    assert!(styles.windows(2).all(|w| w[0] == w[1]), "one series covers the foot: {foot:?}");
}

#[test]
fn what_can_be_typed_into_and_the_open_tab_stand_on_a_layer_not_the_selection() {
    let raised = crate::text::theme::layer("raised").bg;
    let selected = crate::text::theme::selection().bg;
    assert!(raised.is_some() && raised != selected);
    let background = |c: &dyn Component, word: &str, focused: bool| {
        let line = c.lines(60, &ctx().focused(focused)).remove(0);
        let span = line.spans.iter().find(|s| s.content.contains(word));
        span.unwrap_or_else(|| panic!("{word}: {line:?}")).style.bg
    };
    let props = map(vec![("control", "text".into()), ("value", "Ann".into())]);
    let text = build("field", &props).unwrap();
    assert_eq!(background(text.as_ref(), "Ann", false), raised);
    let labels = Value::Array(vec!["One".into(), "Two".into()]);
    let tabs = build("tabs", &map(vec![("labels", labels)])).unwrap();
    assert_eq!(background(tabs.as_ref(), "One", false), raised);
    assert_eq!(background(tabs.as_ref(), "One", true), selected);
    assert_eq!(background(tabs.as_ref(), "Two", false), None);
}

#[test]
fn a_text_box_keeps_its_width_when_it_takes_the_keys_and_a_date_is_a_short_one() {
    let raised = crate::text::theme::layer("raised").bg;
    let width = |control: &str, focused: bool| {
        let field = build("field", &map(vec![("control", control.into())])).unwrap();
        let line = field.lines(50, &ctx().focused(focused)).remove(0);
        let boxed = line.spans.iter().filter(|s| s.style.bg == raised);
        boxed.map(|s| display_width(&s.content)).sum::<usize>()
    };
    assert_eq!(width("text", false), width("text", true));
    for text in ["例如", &"寬".repeat(40), &"x".repeat(90)] {
        for (prop, focused) in [("placeholder", false), ("value", false), ("value", true)] {
            let props = map(vec![("control", "text".into()), (prop, text.into())]);
            let field = build("field", &props).unwrap();
            let line = field.lines(50, &ctx().focused(focused)).remove(0);
            let boxed = line.spans.iter().filter(|s| s.style.bg == raised);
            let columns = boxed.map(|s| display_width(&s.content)).sum::<usize>();
            // a wide character that does not fit leaves one column
            assert!(columns.abs_diff(width("text", false)) <= 1, "{prop} {text}: {columns}");
            let caret = |s: &Span| s.style.add_modifier.contains(Modifier::REVERSED);
            assert_eq!(line.spans.iter().any(caret), focused, "{line:?}");
        }
    }
    assert_eq!((width("date", false), width("date", true)), (14, 14));
}

#[test]
fn the_current_row_of_a_tree_is_marked_on_its_own_text() {
    let items = Value::Array(vec!["a".into(), "b".into()]);
    let tree = build("tree", &map(vec![("items", items)])).unwrap();
    for focused in [true, false] {
        let line = tree.lines(20, &ctx().focused(focused)).remove(0);
        assert_eq!(line.style.bg, None, "an edge before it stays as it is");
        assert!(line.spans.iter().any(|s| s.style.bg.is_some()) || !focused, "{line:?}");
    }
}

#[test]
fn a_button_takes_a_tone_and_its_segments_a_separator() {
    let segments = Value::Array(vec!["[ a ]".into(), "[ b ]".into()]);
    let props = map(vec![
        ("segments", segments),
        ("separator", " ".into()),
        ("tone", "danger".into()),
    ]);
    let mut b = build("button", &props).unwrap();
    assert_eq!(texts(b.as_ref(), 40)[0], "[ a ] [ b ]");
    let focused = plain(&b.lines(40, &ctx().focused(true))[0]);
    assert_eq!(focused, "[ a ] [ b ]", "nothing moves when it takes the keys");
    let first = b.lines(40, &ctx()).remove(0).spans.remove(0);
    assert_eq!(first.style.fg, crate::text::theme::danger().fg);
    let mut out = Vec::new();
    b.on_mouse(&Mouse { act: MouseAct::Click, col: 6, row: 0, width: 40 }, &mut out);
    assert_eq!(out, vec![Emit::Select { index: 1, value: "[ b ]".into() }]);
}

fn changes(emits: &[Emit]) -> Vec<Value> {
    emits
        .iter()
        .filter_map(|e| match e {
            Emit::Change(v) => Some(v.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn fields_step_choose_flip_and_type_and_ignore_their_own_echoes() {
    let none = KeyModifiers::NONE;
    let field = |props: Value| build("field", &props).unwrap();

    // a slider steps on its grid from min, clamps, and shift steps ten at once
    let props = map(vec![
        ("control", "slider".into()),
        ("label", "Rate".into()),
        ("value", 0.2.into()),
        ("min", 0.into()),
        ("max", 1.into()),
        ("step", 0.1.into()),
    ]);
    let mut slider = field(props);
    let got = keys(slider.as_mut(), &[(KeyCode::Right, none), (KeyCode::Right, none)]);
    assert_eq!(changes(&got), vec![Value::from(0.3), Value::from(0.4)], "no float drift");
    let got = keys(slider.as_mut(), &[(KeyCode::Right, KeyModifiers::SHIFT)]);
    assert_eq!(changes(&got), vec![Value::from(1)], "clamped to max");
    assert!(changes(&keys(slider.as_mut(), &[(KeyCode::Right, none)])).is_empty());
    let row = texts(slider.as_ref(), 60).remove(0);
    assert!(row.starts_with("Rate  1    ━━━━") && row.ends_with("●  0–1"), "{row}");

    // radio and select choose among options by value
    let options = Value::Array(vec![
        "team".into(),
        map(vec![("label", "Business".into()), ("value", "biz".into())]),
    ]);
    let props = map(vec![
        ("control", "radio".into()),
        ("value", "team".into()),
        ("options", options),
    ]);
    let mut radio = field(props);
    let got = keys(radio.as_mut(), &[(KeyCode::Right, none), (KeyCode::Right, none)]);
    assert_eq!(changes(&got), vec![Value::from("biz")], "stops at the last option");
    assert_eq!(texts(radio.as_ref(), 60)[0], "○ team  ● Business");

    // a checkbox flips with space
    let mut check = field(map(vec![("control", "checkbox".into()), ("label", "Annual".into())]));
    let got = keys(check.as_mut(), &[(KeyCode::Char(' '), none)]);
    assert_eq!(changes(&got), vec![Value::from(true)]);
    assert_eq!(texts(check.as_ref(), 60)[0], "Annual  [✓] on");

    // text: every edit is a change; an echo of an older value never undoes newer typing
    let mut text = field(map(vec![("control", "text".into()), ("label", "Name".into())]));
    let got = keys(text.as_mut(), &chars("Ann"));
    assert_eq!(changes(&got), vec!["A".into(), "An".into(), "Ann".into()]);
    text.update(&map(vec![("value", "A".into())])).unwrap();
    text.update(&map(vec![("value", "An".into())])).unwrap();
    assert!(
        texts(text.as_ref(), 40)[0].starts_with("Name   Ann "),
        "{:?}",
        texts(text.as_ref(), 40)
    );
    // a value from elsewhere (not an echo) replaces the text
    text.update(&map(vec![("value", "Bo".into())])).unwrap();
    assert!(texts(text.as_ref(), 40)[0].starts_with("Name   Bo "));

    // a number takes typed digits, replacing the shown value
    let mut number = field(map(vec![("control", "number".into()), ("value", 100.into())]));
    let got = keys(number.as_mut(), &chars("25"));
    assert_eq!(changes(&got), vec![Value::from(2), Value::from(25)]);
    let bad = map(vec![("control", "dial".into())]);
    assert!(build("field", &bad).is_err());
}

#[test]
fn bars_draw_grouped_stacked_gauge_and_percent_rows() {
    let series = |rows: Vec<(&str, Vec<i64>)>| {
        Value::Array(
            rows.into_iter()
                .map(|(name, data)| {
                    let data = Value::Array(data.into_iter().map(Value::from).collect());
                    map(vec![("name", name.into()), ("data", data)])
                })
                .collect(),
        )
    };
    let labels = Value::Array(vec!["Q1".into(), "Q2".into()]);
    let bars = |extra: Vec<(&str, Value)>, s: Value| {
        let mut props = vec![("labels", labels.clone()), ("series", s)];
        props.extend(extra);
        build("bars", &map(props)).unwrap()
    };

    // one series: the longest bar fills the room, values right of it
    let one = bars(vec![], series(vec![("", vec![2, 4])]));
    let rows = texts(one.as_ref(), 30);
    // half the value, half the length to the eighth of a cell: an odd room ends the shorter
    // bar in a half block
    let full = |r: &str| r.chars().filter(|c| *c == '█').count();
    assert_eq!(full(&rows[0]) * 2 + 1, full(&rows[1]), "{rows:?}");
    assert!(rows[0].contains("█▌"), "{rows:?}");
    assert!(rows[1].ends_with(" 4") && rows[0].starts_with("Q1 │"), "{rows:?}");

    // two series side by side: a legend, then one row per label and series
    let two = series(vec![("a", vec![3, 5]), ("b", vec![2, 1])]);
    let rows = texts(bars(vec![], two.clone()).as_ref(), 30);
    assert_eq!(rows.len(), 5, "{rows:?}");
    assert!(rows[0].starts_with("■ a  ■ b") && rows[2].starts_with("   │"));
    // stacked: one bar per label holding the sum
    let rows = texts(bars(vec![("stacked", true.into())], two).as_ref(), 30);
    assert_eq!(rows.len(), 3);
    assert!(rows[1].ends_with(" 5") && rows[2].ends_with(" 6"), "{rows:?}");

    // a gauge shows value / max; percent shows shares of the total
    let gauge = bars(vec![("max", 100.into())], series(vec![("", vec![62, 0])]));
    assert!(texts(gauge.as_ref(), 40)[0].ends_with("62 / 100"));
    let pie = bars(vec![("percent", true.into())], series(vec![("", vec![1, 3])]));
    let rows = texts(pie.as_ref(), 30);
    assert!(rows[0].ends_with("25%") && rows[1].ends_with("75%"), "{rows:?}");
    // shares are drawn against the whole: 75% is three times 25%, and short of the full room
    let full = |r: &str| r.chars().filter(|c| *c == '█').count();
    assert!(full(&rows[1]) >= 3 * full(&rows[0]) && full(&rows[1]) <= 3 * full(&rows[0]) + 3);
    assert!(rows[1].contains("│") && rows[1].contains("  "), "75% leaves room: {rows:?}");
}

#[test]
fn a_short_chart_series_is_joined_into_a_line() {
    let mut chart = build("chart", &map(vec![("height", 4.into())])).unwrap();
    for v in [1, 4] {
        chart.append(&map(vec![("s", v.into())])).unwrap();
    }
    // every plot column between the two points carries a dot: no gaps in the line
    let rows = texts(chart.as_ref(), 30);
    let plot: Vec<&String> = rows[1..5].iter().collect();
    let width = plot[0].chars().count();
    let start = plot[0]
        .find('┤')
        .map(|b| plot[0][..b].chars().count() + 1)
        .unwrap();
    for col in start..width {
        let inked = plot.iter().any(|r| {
            r.chars()
                .nth(col)
                .is_some_and(|c| ('\u{2801}'..='\u{28ff}').contains(&c))
        });
        assert!(inked, "column {col} has no dot: {rows:#?}");
    }
}

#[test]
fn markdown_shows_a_new_source_of_the_same_length() {
    // the render cache is keyed by width and source length: drawn, then replaced by an
    // equally long source, it must draw the new text (a state value 3 -> 5 in a sentence)
    let mut md = build("markdown", &map(vec![("source", "will start 3 workers".into())])).unwrap();
    assert_eq!(texts(md.as_ref(), 40), vec!["will start 3 workers"]);
    md.update(&map(vec![("source", "will start 5 workers".into())]))
        .unwrap();
    assert_eq!(texts(md.as_ref(), 40), vec!["will start 5 workers"]);
}

#[test]
fn tabs_switch_by_arrow_and_by_a_click_on_their_label() {
    let labels = Value::Array(vec!["One".into(), "Two".into(), "Three".into()]);
    let mut tabs = build("tabs", &map(vec![("labels", labels)])).unwrap();
    let none = KeyModifiers::NONE;
    // ← at the first tab stays put; → moves on and reports the new index
    assert!(keys(tabs.as_mut(), &[(KeyCode::Left, none)]).is_empty());
    let out = keys(tabs.as_mut(), &[(KeyCode::Right, none)]);
    assert_eq!(out, vec![Emit::Change(Value::from(1u64))]);

    // " One │ Two │ Three ": each click inside a label picks that tab
    let row = texts(tabs.as_ref(), 40)[0].clone();
    for (i, label) in ["One", "Two", "Three"].iter().enumerate() {
        let col = row[..row.find(label).unwrap()].chars().count() as u16 + 1;
        let mut out = Vec::new();
        tabs.on_mouse(&click(0, col, 40), &mut out);
        let picked = if i == 1 {
            vec![]
        } else {
            vec![Emit::Change(Value::from(i as u64))]
        };
        assert_eq!(out, picked, "click at {col} on {label} in {row:?}");
        if i != 1 {
            // back to Two so each click is a change
            tabs.on_mouse(
                &click(0, row[..row.find("Two").unwrap()].chars().count() as u16, 40),
                &mut Vec::new(),
            );
        }
    }
}

fn key(code: KeyCode) -> (KeyCode, KeyModifiers) {
    (code, KeyModifiers::NONE)
}

fn ctrl(c: char) -> (KeyCode, KeyModifiers) {
    (KeyCode::Char(c), KeyModifiers::CONTROL)
}

#[test]
fn composer_asks_for_completions_and_puts_the_chosen_one_in_place() {
    let props = map(vec![("triggers", Value::Array(vec!["@".into()]))]);
    let mut c = build("composer", &props).unwrap();
    let out = keys(c.as_mut(), &chars("see @sr"));
    let asks: Vec<_> = out
        .iter()
        .filter_map(|e| match e {
            Emit::Change(v) => Some(format!("{v:?}")),
            _ => None,
        })
        .collect();
    assert!(asks.last().unwrap().contains("\"sr\""), "{asks:?}");
    let sug = |label: &str| map(vec![("label", label.into()), ("value", label.into())]);
    let props = map(vec![("suggestions", Value::Array(vec![sug("src/"), sug("README.md")]))]);
    c.update(&props).unwrap();
    assert!(texts(c.as_ref(), 40).iter().any(|l| l.trim() == "src/"));
    // a folder keeps completing: the word is now @src/ and asked about again
    let out = keys(c.as_mut(), &[key(KeyCode::Tab)]);
    assert!(texts(c.as_ref(), 40)[0].ends_with("see @src/"));
    assert!(matches!(out.last(), Some(Emit::Change(_))));
    let props = map(vec![("suggestions", Value::Array(vec![sug("src/main.rs")]))]);
    c.update(&props).unwrap();
    keys(c.as_mut(), &[key(KeyCode::Enter)]);
    assert_eq!(texts(c.as_ref(), 40)[0], "› see @src/main.rs ");
}

#[test]
fn composer_says_which_list_esc_closed() {
    let cmds = Value::Array(vec![map(vec![("name", "help".into())])]);
    let triggers = Value::Array(vec!["@".into()]);
    let props = map(vec![("triggers", triggers), ("commands", cmds)]);
    let mut c = build("composer", &props).unwrap();
    let dismissed = |which: &str| Emit::Change(map(vec![("dismissed", which.into())]));
    keys(c.as_mut(), &chars("/he"));
    assert_eq!(keys(c.as_mut(), &[key(KeyCode::Esc)]), vec![dismissed("commands")]);

    keys(c.as_mut(), &[ctrl('u')]);
    keys(c.as_mut(), &chars("@s"));
    c.update(&map(vec![("suggestions", Value::Array(vec!["src/".into()]))]))
        .unwrap();
    assert_eq!(keys(c.as_mut(), &[key(KeyCode::Esc)]), vec![dismissed("suggestions")]);
    assert_eq!(texts(c.as_ref(), 40), vec!["› @s"], "the text stays");
    // nothing is listed any more: esc is not the input's
    assert_eq!(keys(c.as_mut(), &[key(KeyCode::Esc)]), vec![]);
}

#[test]
fn composer_ctrl_r_searches_history_and_esc_restores_the_draft() {
    let history = Value::Array(vec!["git status".into(), "cargo test".into(), "git log".into()]);
    let mut c = build("composer", &map(vec![("history", history)])).unwrap();
    keys(c.as_mut(), &chars("draft"));
    let mut seq = vec![ctrl('r')];
    seq.extend(chars("git"));
    keys(c.as_mut(), &seq);
    assert!(texts(c.as_ref(), 60)[0].contains("› git log"));
    keys(c.as_mut(), &[ctrl('r')]);
    assert!(texts(c.as_ref(), 60)[0].contains("› git status"));
    keys(c.as_mut(), &[key(KeyCode::Esc)]);
    assert_eq!(texts(c.as_ref(), 60)[0], "› draft");
    keys(c.as_mut(), &[ctrl('r'), key(KeyCode::Char('c')), key(KeyCode::Enter)]);
    assert_eq!(texts(c.as_ref(), 60)[0], "› cargo test");
}

/// A caret drawn as `|` in the text.
fn with_caret(ed: &TextEditor) -> String {
    let (before, after) = ed.text().split_at(ed.cursor());
    format!("{before}|{after}")
}

#[test]
fn an_input_is_edited_with_the_keys_of_a_shell() {
    let alt = |c| (KeyCode::Char(c), KeyModifiers::ALT);
    let with = |code, mods| (code, mods);
    let (c, a) = (KeyModifiers::CONTROL, KeyModifiers::ALT);
    type Press = (KeyCode, KeyModifiers);
    let cases: &[(&str, &[Press], &str)] = &[
        ("one two-three", &[with(KeyCode::Left, c)], "one two-|three"),
        ("one two-three", &[with(KeyCode::Left, a), alt('b')], "one |two-three"),
        ("one two", &[ctrl('a'), with(KeyCode::Right, c)], "one| two"),
        ("one two", &[ctrl('a'), alt('f'), alt('f')], "one two|"),
        ("one two-three", &[ctrl('w')], "one |"),
        ("one two-three", &[with(KeyCode::Backspace, a)], "one two-|"),
        ("one two-three", &[with(KeyCode::Backspace, c)], "one two-|"),
        ("one two", &[ctrl('a'), alt('d')], "| two"),
        ("one two", &[ctrl('a'), with(KeyCode::Delete, c)], "| two"),
        ("one", &[ctrl('h')], "on|"),
        ("one two", &[ctrl('b'), ctrl('k'), ctrl('a'), ctrl('y')], "o|one tw"),
        ("one two", &[ctrl('u'), ctrl('y'), ctrl('y')], "one twoone two|"),
        ("one two", &[ctrl('w'), ctrl('_')], "one two|"),
        ("one", &[key(KeyCode::Char('x')), key(KeyCode::Char('y')), ctrl('7')], "one|"),
        ("one", &[alt('x'), ctrl('_')], "one|"),
        // AltGr writes, and so does alt with a letter another layout has there
        ("", &[with(KeyCode::Char('@'), c | a), alt('ł')], "@ł|"),
    ];
    for (text, pressed, want) in cases {
        let mut ed = TextEditor::default();
        ed.set(text);
        for (code, mods) in *pressed {
            ed.edit_key(*code, *mods);
        }
        assert_eq!(with_caret(&ed), *want, "{text:?} {pressed:?}");
    }
}

#[test]
fn a_paste_has_one_kind_of_line_end_in_every_input() {
    let pasted = Input::Paste("a\r\nb\rc".into());
    let cases = [
        ("composer", map(vec![]), "a\nb\nc"),
        ("prompt", map(vec![("multiline", true.into())]), "a\nb\nc"),
        ("prompt", map(vec![]), "a b c"),
    ];
    for (kind, props, want) in cases {
        let mut c = build(kind, &props).unwrap();
        let mut out = Vec::new();
        c.on_input(&pasted, &mut out);
        out.extend(keys(c.as_mut(), &[key(KeyCode::Enter)]));
        assert_eq!(out.last(), Some(&Emit::Submit(want.into())), "{kind}");
    }
}

#[test]
fn a_picker_finds_items_by_words_it_does_not_show_and_offers_more_on_the_right() {
    let item = |label: &str, words: &str| {
        map(vec![
            ("label", label.into()),
            ("value", label.into()),
            ("words", words.into()),
            ("more", "rename, delete".into()),
        ])
    };
    let items = vec![
        item("Monday", "why is the Scheduler late"),
        item("sched notes", ""),
    ];
    let mut p = build("picker", &map(vec![("items", Value::Array(items))])).unwrap();
    let all = texts(p.as_ref(), 80).join("\n");
    assert!(!all.contains("Scheduler") && all.contains("→ rename, delete"), "{all}");
    keys(p.as_mut(), &chars("sched"));
    let found = texts(p.as_ref(), 80);
    let at = |name: &str| found.iter().position(|l| l.contains(name));
    assert!(at("sched notes") < at("Monday") && at("Monday").is_some(), "{found:?}");
    keys(p.as_mut(), &chars("uler late"));
    let out = keys(p.as_mut(), &[key(KeyCode::Right), key(KeyCode::Enter)]);
    let more = map(vec![("value", "Monday".into()), ("more", true.into())]);
    assert_eq!(
        out,
        vec![
            Emit::Select { index: 0, value: more },
            Emit::Select { index: 0, value: "Monday".into() },
        ]
    );
}

#[test]
fn composer_folds_a_long_paste_and_submits_it_whole() {
    let mut c = build("composer", &map(vec![("fold_paste", 3.0.into())])).unwrap();
    let body = "a\nb\nc\nd\ne";
    let mut out = Vec::new();
    c.on_input(&Input::Paste(body.into()), &mut out);
    assert_eq!(texts(c.as_ref(), 60)[0], "› [Pasted text #1 +5 lines]");
    out.extend(keys(c.as_mut(), &[key(KeyCode::Enter)]));
    assert_eq!(out, vec![Emit::Submit(body.into())]);
    // it comes back folded, and whole when it is sent again
    keys(c.as_mut(), &[key(KeyCode::Up)]);
    assert_eq!(texts(c.as_ref(), 60)[0], "› [Pasted text #1 +5 lines]");
    let out_again = keys(c.as_mut(), &[key(KeyCode::Enter)]);
    assert_eq!(out_again, vec![Emit::Submit(body.into())]);
    // undo takes a paste back whole
    c.on_input(&Input::Paste("x\ny".into()), &mut out);
    keys(c.as_mut(), &[ctrl('_')]);
    assert_eq!(texts(c.as_ref(), 60)[0], "› ");
    // backspace after the token drops the paste whole
    c.on_input(&Input::Paste(body.into()), &mut out);
    keys(c.as_mut(), &[key(KeyCode::Backspace)]);
    assert_eq!(texts(c.as_ref(), 60)[0], "› ");
}

#[test]
fn composer_modes_chips_detach_and_the_editor_hook() {
    let modes = Value::Array(vec![map(vec![("prefix", "!".into()), ("label", "shell".into())])]);
    let props = map(vec![
        ("boxed", true.into()),
        ("modes", modes),
        ("attachments", Value::Array(vec!["a.png".into()])),
    ]);
    let mut c = build("composer", &props).unwrap();
    keys(c.as_mut(), &chars("!ls"));
    let lines = texts(c.as_ref(), 40);
    assert!(lines[0].contains(" shell "), "{lines:?}");
    assert!(lines[1].contains("[⎘ a.png]"), "{lines:?}");
    let out = keys(c.as_mut(), &[ctrl('g')]);
    assert!(matches!(&out[..], [Emit::Change(v)] if format!("{v:?}").contains("!ls")));
    let back = vec![key(KeyCode::Backspace); 4];
    let out = keys(c.as_mut(), &back);
    assert!(matches!(&out[..], [Emit::Change(v)] if format!("{v:?}").contains("detach")));

    // with report_draft every change of the text is reported; a value set by the app is not
    c.update(&map(vec![("report_draft", true.into()), ("value", "draft".into())]))
        .unwrap();
    let out = keys(c.as_mut(), &chars("!"));
    assert!(
        matches!(&out[..], [Emit::Change(v)] if format!("{v:?}").contains("draft!")),
        "{out:?}"
    );
    let out = keys(c.as_mut(), &[key(KeyCode::Left)]);
    assert!(out.is_empty(), "a move is not a change: {out:?}");

    // enter with nothing written is heard of only when asked for
    c.update(&map(vec![("value", "".into()), ("attachments", Value::Array(vec![]))]))
        .unwrap();
    let enter = [key(KeyCode::Enter)];
    assert!(keys(c.as_mut(), &enter).is_empty());
    c.update(&map(vec![("report_enter", true.into())])).unwrap();
    let empty = map(vec![("enter", "empty".into())]);
    assert_eq!(keys(c.as_mut(), &enter), vec![Emit::Change(empty)]);
}

#[test]
fn a_marked_value_gives_way_to_what_is_typed() {
    let props = map(vec![("marked", true.into()), ("value", "old name".into())]);
    let answer = |pasted: &str, typed: &[(KeyCode, KeyModifiers)]| {
        let mut c = build("prompt", &props).unwrap();
        if !pasted.is_empty() {
            c.on_input(&Input::Paste(pasted.into()), &mut Vec::new());
        }
        keys(c.as_mut(), typed);
        match &keys(c.as_mut(), &[key(KeyCode::Enter)])[..] {
            [Emit::Submit(v)] => v.as_str().unwrap_or_default().to_owned(),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(answer("", &[]), "old name");
    assert_eq!(answer("", &chars("new")), "new");
    assert_eq!(answer("pasted", &[]), "pasted");
    assert_eq!(answer("", &[key(KeyCode::Backspace)]), "");
    assert_eq!(answer("", &[key(KeyCode::End), key(KeyCode::Char('s'))]), "old names");
    assert_eq!(answer("", &[key(KeyCode::Left), key(KeyCode::Backspace)]), "old nae");
}

#[test]
fn a_line_end_inside_a_paste_does_not_answer() {
    let many = map(vec![("multiline", true.into())]);
    let text = map(vec![("control", "text".into())]);
    for (kind, props, left) in [
        ("prompt", many, "a\nb"),
        ("prompt", map(vec![]), "a b"),
        ("field", text, "a b"),
    ] {
        let mut c = build(kind, &props).unwrap();
        let mut out = keys(c.as_mut(), &chars("a"));
        let mods = KeyModifiers::NONE;
        c.on_input(&Input::Key { code: KeyCode::Enter, mods, pasted: true }, &mut out);
        assert!(!out.iter().any(|e| matches!(e, Emit::Submit(_))), "{kind}: {out:?}");
        let mut typed = chars("b");
        typed.push(key(KeyCode::Enter));
        let out = keys(c.as_mut(), &typed);
        assert_eq!(out.last(), Some(&Emit::Submit(left.into())), "{kind}");
    }
}

#[test]
fn a_prompt_reports_what_is_typed_only_when_asked() {
    let mut silent = build("prompt", &map(vec![("question", "why?".into())])).unwrap();
    assert!(keys(silent.as_mut(), &chars("no")).is_empty());

    let props = map(vec![("report_draft", true.into()), ("value", "be".into())]);
    let mut c = build("prompt", &props).unwrap();
    let out = keys(c.as_mut(), &[key(KeyCode::Left), key(KeyCode::End)]);
    assert!(out.is_empty(), "a move is not a change: {out:?}");
    let out = keys(c.as_mut(), &chars("e"));
    assert!(
        matches!(&out[..], [Emit::Change(v)] if format!("{v:?}").contains("bee")),
        "{out:?}"
    );
    let out = keys(c.as_mut(), &[key(KeyCode::Enter)]);
    assert!(matches!(&out[..], [Emit::Submit(_)]), "{out:?}");
}

#[test]
fn diff_compares_old_and_new_into_numbered_hunks() {
    let old = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj";
    let new = "a\nb\nc\nd\nE\nf\ng\nh\ni\nj\nk";
    let props = map(vec![
        ("old", old.into()),
        ("new", new.into()),
        ("path", "x.txt".into()),
        ("context", 1.0.into()),
    ]);
    let c = build("diff", &props).unwrap();
    let lines = texts(c.as_ref(), 40);
    assert_eq!(lines[0], "x.txt  +2 -1");
    assert!(lines.contains(&"@@ -4 +4 @@".to_owned()), "{lines:?}");
    assert!(lines.iter().any(|l| l.trim_start() == "5 - e"), "{lines:?}");
    assert!(lines.iter().any(|l| l.trim_start() == "5 + E"), "{lines:?}");
    assert!(lines.iter().any(|l| l.trim_start() == "11 + k"), "{lines:?}");
    // unchanged lines far from a change are left out
    assert!(!lines.iter().any(|l| l.ends_with(" b")), "{lines:?}");
}

#[test]
fn diff_reads_a_unified_diff_and_cuts_at_max_lines() {
    let text = "--- a/f\n+++ b/f\n@@ -10,3 +10,3 @@\n keep\n-old\n+new\n keep2\n";
    let c = build("diff", &map(vec![("text", text.into()), ("max_lines", 3.0.into())])).unwrap();
    let lines = texts(c.as_ref(), 40);
    assert_eq!(lines[0], "@@ -10,3 +10,3 @@");
    assert_eq!(lines[1].trim_start(), "10   keep");
    assert_eq!(lines[2].trim_start(), "11 - old");
    assert_eq!(lines.last().unwrap(), "… 2 more lines");
}

#[test]
fn image_draws_two_pixels_per_cell_and_scales_down() {
    let row = |c: &str| Value::Array(vec![c.into(); 8]);
    let pixels = Value::Array(vec![row("#ff0000"), row("#0000ff"), row(""), row("#00ff00")]);
    let c = build("image", &map(vec![("pixels", pixels), ("alt", "pic".into())])).unwrap();
    assert_eq!(texts(c.as_ref(), 20), vec!["▀▀▀▀▀▀▀▀", "▄▄▄▄▄▄▄▄"]);
    // half the width: half the rows too
    assert_eq!(texts(c.as_ref(), 4).len(), 1);
    let empty = build("image", &map(vec![("alt", "pic".into())])).unwrap();
    assert_eq!(texts(empty.as_ref(), 20), vec!["[image: pic]"]);
}

fn tree(items: Vec<Vec<(&str, Value)>>, mut props: Vec<(&str, Value)>) -> Box<dyn Component> {
    let items = items.into_iter().map(map).collect();
    props.push(("items", Value::Array(items)));
    build("tree", &map(props)).unwrap()
}

#[test]
fn a_tree_reports_its_cursor_and_its_keys_only_when_asked() {
    let items = || {
        let item = |v: &'static str| vec![("label", v.into()), ("value", v.into())];
        let mut b = item("b");
        b.push(("children", Value::Array(vec![map(item("b1"))])));
        vec![item("a"), b, item("c")]
    };
    let down = key(KeyCode::Down);
    let mut quiet = tree(items(), vec![]);
    assert!(keys(quiet.as_mut(), &[down, key(KeyCode::Char('s'))]).is_empty());

    let asked = vec![
        ("report_cursor", true.into()),
        ("keys", map(vec![("s", "stop".into())])),
    ];
    let mut t = tree(items(), asked);
    let cursor = |v: &str| map(vec![("cursor", v.into())]);
    assert_eq!(changes(&keys(t.as_mut(), &[down])), [cursor("b")]);
    let pressed = map(vec![("key", "stop".into()), ("value", "b".into())]);
    assert_eq!(changes(&keys(t.as_mut(), &chars("s"))), [pressed]);
    // a key with ctrl is not that key; opening an item does not move the cursor
    assert!(keys(t.as_mut(), &[ctrl('s')]).is_empty());
    let opened = changes(&keys(t.as_mut(), &[key(KeyCode::Right)]));
    assert_eq!(opened, [map(vec![("expand", "b".into())])]);
    assert_eq!(changes(&keys(t.as_mut(), &[key(KeyCode::Right)])), [cursor("b1")]);

    // a click moves first and selects then; on the same item it only selects
    for moved in [true, false] {
        let mut out = Vec::new();
        t.on_mouse(&click(3, 4, 20), &mut out);
        assert_eq!(changes(&out), if moved { vec![cursor("c")] } else { vec![] });
        assert!(matches!(out.last(), Some(Emit::Select { index: 3, .. })), "{out:?}");
    }
    assert!(keys(t.as_mut(), &[down]).is_empty(), "the end moves nowhere");
}

#[test]
fn a_trees_cursor_stays_on_its_item_when_the_items_change() {
    let item = |v: &'static str| vec![("label", v.into()), ("value", v.into())];
    let list = |vs: &[&'static str]| Value::Array(vs.iter().map(|v| map(item(v))).collect());
    let mut t = tree(vec![item("a"), item("b"), item("c")], vec![]);
    keys(t.as_mut(), &[key(KeyCode::Down)]);
    let chosen =
        |t: &mut Box<dyn Component>| match keys(t.as_mut(), &[key(KeyCode::Enter)]).as_slice() {
            [Emit::Select { index, value }] => (*index, value.as_str().unwrap().to_owned()),
            other => panic!("{other:?}"),
        };
    for (now, at) in [
        (list(&["new", "a", "b", "c"]), (2, "b")),
        // several items may share a value: the nearest, not the first
        (list(&["b", "x", "b", "c"]), (2, "b")),
        // it is gone: what took its place, else the last one
        (list(&["a", "c", "d"]), (2, "d")),
        (list(&["a"]), (0, "a")),
    ] {
        t.update(&map(vec![("items", now)])).unwrap();
        assert_eq!(chosen(&mut t), (at.0, at.1.to_owned()));
    }
}

#[test]
fn a_tree_aligns_details_right_and_marks_its_cursor() {
    let items = || {
        vec![
            vec![("label", "tests".into()), ("detail", "0:42".into())],
            vec![
                ("label", "a rather long label here".into()),
                ("detail", "9 calls".into()),
            ],
            vec![("label", "plain".into())],
        ]
    };
    let props = vec![
        ("detail_align", "right".into()),
        ("cursor_mark", "›".into()),
    ];
    let t = tree(items(), props);
    assert_eq!(
        texts(t.as_ref(), 24),
        [
            "›   tests           0:42",
            "    a rather l…  9 calls",
            "    plain",
        ]
    );
    // at every width the row fits, and what is short of room is cut, not dropped
    for width in 8..40 {
        for line in texts(t.as_ref(), width) {
            assert!(display_width(&line) <= width as usize, "{width}: {line:?}");
        }
        assert!(texts(t.as_ref(), width)[1].contains('9') || width < 12, "{width}");
    }
    let today = tree(items(), vec![]);
    assert_eq!(texts(today.as_ref(), 24)[0], "  tests  0:42");

    // the click on ▸ follows the mark's columns
    let kids = Value::Array(vec!["x".into()]);
    let folder = vec![("label", "dir".into()), ("children", kids)];
    let mut t = tree(vec![folder], vec![("cursor_mark", "›".into())]);
    let mut out = Vec::new();
    t.on_mouse(&click(0, 2, 20), &mut out);
    assert_eq!(changes(&out), [map(vec![("expand", "dir".into())])]);
}

#[test]
fn a_trees_icon_has_its_own_tone() {
    use crate::text::theme;
    let item = vec![
        ("label", "idle".into()),
        ("icon", "●".into()),
        ("tone", "text".into()),
        ("icon_tone", "attention".into()),
    ];
    let t = tree(vec![item], vec![]);
    let line = &t.lines(20, &ctx())[0];
    let colour = |text: &str| {
        let found = |s: &&ratatui::text::Span| s.content.trim() == text;
        line.spans.iter().find(found).unwrap().style.fg
    };
    assert_eq!(colour("●"), theme::tone("attention").fg);
    assert_eq!(colour("idle"), theme::tone("text").fg);
}

#[test]
fn a_boxed_composer_writes_its_titles_into_the_top_edge() {
    let titles = vec![
        ("boxed", true.into()),
        ("title", "coder".into()),
        ("title_right", "gpt-5.6 · 18%".into()),
        (
            "modes",
            Value::Array(vec![map(vec![("prefix", "!".into()), ("label", "shell".into())])]),
        ),
    ];
    let mut c = build("composer", &map(titles)).unwrap();
    let top = |c: &dyn Component, width| texts(c, width)[0].clone();
    assert_eq!(top(c.as_ref(), 36), "╭─ coder ────────── gpt-5.6 · 18% ─╮");
    // no room for both: the right one goes, then the left one is cut
    assert_eq!(top(c.as_ref(), 24), "╭─ coder ──────────────╮");
    assert_eq!(top(c.as_ref(), 10), "╭─ co… ──╮");
    for width in 8..60 {
        let rows = texts(c.as_ref(), width);
        assert!(rows.iter().all(|r| display_width(r) == width as usize), "{width}: {rows:?}");
    }

    // a mode takes the title's place while its prefix is typed
    keys(c.as_mut(), &chars("!ls"));
    assert!(top(c.as_ref(), 40).starts_with("╭─ shell ─"));
    assert!(top(c.as_ref(), 40).ends_with(" gpt-5.6 · 18% ─╮"));

    let plain = build("composer", &map(vec![("boxed", true.into())])).unwrap();
    assert_eq!(top(plain.as_ref(), 10), "╭────────╮");
}

#[test]
fn a_value_the_app_sets_leaves_the_composers_history() {
    let history = Value::Array(vec!["one".into(), "two".into()]);
    let mut c = build("composer", &map(vec![("history", history)])).unwrap();
    keys(c.as_mut(), &[key(KeyCode::Up), key(KeyCode::Up)]);
    assert_eq!(texts(c.as_ref(), 20), ["› one"]);
    c.update(&map(vec![("value", "".into()), ("attachments", Value::Array(vec![]))]))
        .unwrap();
    // ↓ has nowhere to go, and ↑ starts at the newest again
    assert!(!c.on_input(&pressed(KeyCode::Down), &mut Vec::new()));
    keys(c.as_mut(), &[key(KeyCode::Up)]);
    assert_eq!(texts(c.as_ref(), 20), ["› two"]);
}

fn pressed(code: KeyCode) -> Input {
    Input::Key { code, mods: KeyModifiers::NONE, pasted: false }
}

#[test]
fn new_items_leave_a_picker_where_it_is_while_something_is_typed() {
    let item = |group: &str, label: &str, words: &str| -> Value {
        map(vec![
            ("group", group.into()),
            ("label", label.into()),
            ("value", label.into()),
            ("words", words.into()),
        ])
    };
    let items = |late: &str| {
        let rows = vec![
            item("running", "boat", ""),
            item("saved", "lamp one", ""),
            item("saved", "chair", late),
            item("saved", "lamp two", ""),
        ];
        map(vec![("items", Value::Array(rows)), ("sidebar", true.into())])
    };
    let enter = [key(KeyCode::Enter)];
    let chosen = |c: &mut dyn Component| match keys(c, &enter).pop() {
        Some(Emit::Select { value, .. }) => value,
        other => panic!("{other:?}"),
    };

    let mut c = build("picker", &items("")).unwrap();
    keys(c.as_mut(), &chars("lamp"));
    keys(c.as_mut(), &[key(KeyCode::Down)]);
    c.update(&items("a lamp was said in it")).unwrap();
    assert_eq!(chosen(c.as_mut()), "lamp two".into());

    // Nothing was found before: the first that is.
    let mut c = build("picker", &items("")).unwrap();
    keys(c.as_mut(), &chars("walrus"));
    c.update(&items("a walrus")).unwrap();
    assert_eq!(chosen(c.as_mut()), "chair".into());

    // With nothing typed it opens anew.
    let mut c = build("picker", &items("")).unwrap();
    keys(c.as_mut(), &[key(KeyCode::Left), key(KeyCode::Down), key(KeyCode::Right)]);
    c.update(&items("")).unwrap();
    assert_eq!(chosen(c.as_mut()), "boat".into());
}

#[test]
fn a_picker_reports_its_filter_only_when_asked() {
    let items = || Value::Array(vec!["alpha".into(), "beta".into()]);
    let typed = |mut props: Vec<(&str, Value)>| {
        props.push(("items", items()));
        let mut p = build("picker", &map(props)).unwrap();
        let mut seq = chars("be");
        seq.extend([key(KeyCode::Down), key(KeyCode::Backspace), ctrl('u')]);
        changes(&keys(p.as_mut(), &seq))
    };
    assert!(typed(vec![]).is_empty());
    let filter = |t: &str| map(vec![("filter", t.into())]);
    let asked = typed(vec![("report_filter", true.into())]);
    assert_eq!(asked, [filter("b"), filter("be"), filter("b"), filter("")]);
}

fn strings(items: &[&str]) -> Value {
    Value::Array(items.iter().map(|s| (*s).into()).collect())
}

fn numbers(items: &[f64]) -> Value {
    Value::Array(items.iter().map(|v| (*v).into()).collect())
}

#[test]
fn a_chart_names_its_lines_and_its_steps_where_they_are() {
    let props = map(vec![
        ("label", "Revenue".into()),
        ("height", 6.into()),
        ("digits", 0.into()),
        ("end_labels", true.into()),
        ("labels", strings(&["Q1", "Q2", "Q3", "Q4"])),
    ]);
    let mut c = build("chart", &props).unwrap();
    // both end on the same row: the second takes the row beside it
    c.append(&map(vec![
        ("old", numbers(&[0.0, 20.0, 50.0, 99.0])),
        ("new", numbers(&[60.0, 80.0, 90.0, 100.0])),
    ]))
    .unwrap();
    let rows = texts(c.as_ref(), 40);
    assert_eq!(rows[0].trim_end(), "Revenue");
    assert!(rows[1].ends_with(" old 99"), "{rows:#?}");
    assert!(rows[2].ends_with(" new 100"), "{rows:#?}");
    let axis = rows[7].trim_end();
    assert!(axis.contains("└Q1 ") && axis.ends_with("Q4"), "{axis}");
    assert!(axis.contains(" Q2 ") && axis.contains(" Q3 "), "{axis}");

    // too narrow for both: the legend is back, and labels that would touch are left out
    let rows = texts(c.as_ref(), 18);
    assert!(rows[0].contains("■ old"), "{rows:#?}");
    for width in 3..60 {
        let rows = texts(c.as_ref(), width);
        assert!(rows.iter().all(|r| display_width(r) <= width as usize), "{width}: {rows:?}");
    }
}

#[test]
fn the_axis_of_a_chart_writes_three_different_numbers() {
    let props = map(vec![("digits", 0.into()), ("height", 5.into())]);
    let mut chart = build("chart", &props).unwrap();
    chart
        .append(&map(vec![("s", Value::Array(vec![1.into(), 1.into()]))]))
        .unwrap();
    let text = texts(chart.as_ref(), 40).join("\n");
    for tick in ["1.1 ┤", "1.0 ┤", "0.9 ┤"] {
        assert!(text.contains(tick), "{tick}: {text}");
    }
}

#[test]
fn a_scatter_chart_draws_points_where_they_lie() {
    let props = map(vec![
        ("mode", "scatter".into()),
        ("height", 4.into()),
        ("digits", 0.into()),
    ]);
    let mut c = build("chart", &props).unwrap();
    let points = |p: &[[f64; 2]]| Value::Array(p.iter().map(|xy| numbers(xy)).collect());
    c.append(&map(vec![("a", points(&[[0.0, 0.0], [10.0, 9.0], [10.0, 9.0]]))]))
        .unwrap();
    c.append(&map(vec![("b", numbers(&[5.0, f64::NAN]))]))
        .unwrap();
    let rows = texts(c.as_ref(), 23);
    // the lowest at the left foot, the two that share a cell heavier, at the right top
    assert!(rows[1].ends_with('●'), "{rows:#?}");
    assert!(rows[4].contains("0 ┤•"), "{rows:#?}");
    assert_eq!(rows.concat().matches(['•', '●']).count(), 2, "{rows:#?}");
    assert!(rows[5].contains("└0") && rows[5].ends_with("10"), "{rows:#?}");
    for bad in [Value::from(3), numbers(&[1.0]), numbers(&[1.0, 2.0, 3.0])] {
        assert!(c.append(&bad).is_err(), "{bad:?}");
    }
}

#[test]
fn series_take_the_colours_they_are_given() {
    let series = Value::Array(
        ["a", "b", "c"]
            .iter()
            .map(|name| map(vec![("name", (*name).into()), ("data", numbers(&[1.0]))]))
            .collect(),
    );
    let colours = |colors: Value| {
        let props = map(vec![
            ("labels", strings(&["x"])),
            ("series", series.clone()),
            ("colors", colors),
        ]);
        let c = build("bars", &props).unwrap();
        let head = c.lines(60, &ctx()).remove(0);
        let squares = head
            .spans
            .into_iter()
            .filter(|s| s.content.starts_with('■'));
        squares.map(|s| s.style.fg).collect::<Vec<_>>()
    };
    use ratatui::style::Color;
    assert_eq!(
        colours(Value::Nil),
        [Color::Cyan, Color::Magenta, Color::Yellow].map(Some),
        "the default stays"
    );
    let tones = |names: [&str; 3]| names.map(|n| crate::text::theme::tone(n).fg);
    assert_eq!(colours("theme".into()), tones(["sapphire", "amber", "sage"]));
    assert_eq!(colours(strings(&["ok", "danger"])), tones(["ok", "danger", "ok"]));
}

#[test]
fn a_gap_keeps_the_rows_of_a_label_together() {
    let data = |v: &[f64]| map(vec![("name", "s".into()), ("data", numbers(v))]);
    let props = map(vec![
        ("labels", strings(&["Q1", "Q2"])),
        ("series", Value::Array(vec![data(&[1.0, 2.0]), data(&[3.0, 4.0])])),
        ("gap", 1.into()),
    ]);
    let rows = texts(build("bars", &props).unwrap().as_ref(), 40);
    let starts: Vec<&str> = rows[1..].iter().map(|r| r.get(..2).unwrap_or("")).collect();
    assert_eq!(starts, ["Q1", "  ", "", "Q2", "  "]);
}

#[test]
fn a_heatmap_shades_each_value_and_leaves_gaps_empty() {
    let row = |v: &[f64]| numbers(v);
    let props = |extra: Vec<(&str, Value)>| {
        let mut props = vec![
            ("columns", strings(&["Mon", "Tue", "Wed"])),
            ("rows", strings(&["am", "pm"])),
            ("values", Value::Array(vec![row(&[1.0, 5.0, 9.0]), row(&[3.0, f64::NAN])])),
        ];
        props.extend(extra);
        build("heatmap", &map(props)).unwrap()
    };
    let c = props(vec![]);
    assert_eq!(
        texts(c.as_ref(), 40),
        [
            "    Mon  Tue  Wed ",
            "am   1    5    9  ",
            "pm   3            "
        ]
    );
    let backgrounds = |c: &dyn Component, row: usize| {
        let line = c.lines(40, &ctx()).remove(row);
        line.spans[2..]
            .iter()
            .map(|s| s.style.bg)
            .collect::<Vec<_>>()
    };
    let first = backgrounds(c.as_ref(), 1);
    assert!(first.iter().all(Option::is_some) && first[0] != first[1] && first[1] != first[2]);
    assert_eq!(backgrounds(c.as_ref(), 2)[1..], [None, None]);

    // no room for the values, then not for all the columns
    let narrow = texts(c.as_ref(), 11);
    assert!(!narrow[1].contains('5'), "{narrow:?}");
    assert!(texts(props(vec![("show_values", false.into())]).as_ref(), 40)[1].trim() == "am");
    for width in 1..40 {
        let rows = texts(c.as_ref(), width);
        assert!(rows.iter().all(|r| display_width(r) <= width as usize), "{width}: {rows:?}");
    }
}

/// Three creatures and their two channels; `ops` is between the first and the last.
fn channels(extra: Vec<(&str, Value)>) -> Box<dyn Component> {
    let column = |name: &str, detail: &str| {
        map(vec![
            ("label", name.into()),
            ("detail", detail.into()),
            ("icon", "●".into()),
        ])
    };
    let row = |name: &str, cells: Vec<(&str, Value)>| {
        map(vec![
            ("label", format!("# {name}").into()),
            ("value", name.into()),
            ("cells", map(cells)),
        ])
    };
    let columns = vec![
        column("lead", "idle\nctx 3%"),
        column("coder", "bash"),
        column("critic", ""),
    ];
    let rows = vec![
        row("ops", vec![("lead", "◉".into()), ("critic", "○".into())]),
        row("log", vec![("coder", "●".into())]),
    ];
    let mut props = vec![
        ("columns", Value::Array(columns)),
        ("rows", Value::Array(rows)),
    ];
    props.extend(extra);
    build("matrix", &map(props)).unwrap()
}

fn spot(row: Option<&str>, column: Option<&str>) -> Value {
    let or_nil = |v: Option<&str>| v.map_or(Value::Nil, Value::from);
    map(vec![("row", or_nil(row)), ("column", or_nil(column))])
}

#[test]
fn a_matrix_joins_each_rows_cells_across_the_columns() {
    let rows = texts(channels(vec![]).as_ref(), 50);
    let rows: Vec<&str> = rows.iter().map(|r| r.trim_end()).collect();
    assert_eq!(
        rows,
        [
            "       ● lead        ● coder       ● critic",
            "         idle          bash",
            "         ctx 3%",
            "         │             │             │",
            "# ops    ◉━━━━━━━━━━━━━━━━━━━━━━━━━━━○",
            "         │             │             │",
            "# log    │             ●             │",
        ]
    );
    for width in 1..70 {
        let c = channels(vec![("gap", 0.into())]);
        let rows = texts(c.as_ref(), width);
        assert_eq!(rows.len(), 5);
        assert!(rows.iter().all(|r| display_width(r) <= width as usize), "{width}: {rows:?}");
    }
    assert_eq!(texts(build("matrix", &map(vec![])).unwrap().as_ref(), 20), ["(empty)"]);
}

#[test]
fn the_cursor_of_a_matrix_goes_over_cells_and_names_and_reports_itself() {
    let mut keys_of = vec![("report_cursor", true.into())];
    keys_of.push(("keys", map(vec![("d", "remove".into())])));
    let mut c = channels(keys_of);
    let seq = [
        KeyCode::Right,
        KeyCode::Up,
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Down,
    ];
    let seq: Vec<_> = seq.into_iter().map(key).collect();
    let cursor = |row, column| map(vec![("cursor", spot(row, column))]);
    let got = changes(&keys(c.as_mut(), &seq));
    // the second ↑ had nowhere to go
    assert_eq!(
        got,
        [
            cursor(Some("ops"), Some("lead")),
            cursor(None, Some("lead")),
            cursor(Some("ops"), Some("lead")),
            cursor(Some("log"), Some("lead")),
        ]
    );
    let got = keys(c.as_mut(), &[key(KeyCode::End), key(KeyCode::Char('d'))]);
    let removed = map(vec![
        ("key", "remove".into()),
        ("row", "log".into()),
        ("column", "critic".into()),
    ]);
    assert_eq!(changes(&got)[1], removed);
    let got = keys(c.as_mut(), &[key(KeyCode::Enter)]);
    let chosen = |row, column, index| Emit::Select { index, value: spot(row, column) };
    assert_eq!(got, [chosen(Some("log"), Some("critic"), 1)]);
    // the corner is no place: from a row's name ↑ at the top and ← do nothing
    let home = [key(KeyCode::Home), key(KeyCode::Up)];
    keys(c.as_mut(), &home);
    assert!(!c.on_input(&pressed(KeyCode::Up), &mut Vec::new()));
    assert!(!c.on_input(&pressed(KeyCode::Left), &mut Vec::new()));

    // rows and columns come and go under the cursor: it stays on its own, else on the nearest
    c.update(&map(vec![("selected", spot(Some("log"), Some("coder")))]))
        .unwrap();
    let heads = |names: &[&str]| Value::Array(names.iter().map(|n| (*n).into()).collect());
    c.update(&map(vec![("rows", heads(&["new", "ops", "log"]))]))
        .unwrap();
    c.update(&map(vec![("columns", heads(&["coder", "critic"]))]))
        .unwrap();
    let got = keys(c.as_mut(), &[key(KeyCode::Enter)]);
    assert_eq!(got, [chosen(Some("log"), Some("coder"), 2)]);
    c.update(&map(vec![("rows", heads(&["new"]))])).unwrap();
    let got = keys(c.as_mut(), &[key(KeyCode::Enter)]);
    assert_eq!(got, [chosen(Some("new"), Some("coder"), 0)]);
    c.update(&map(vec![("rows", heads(&[])), ("columns", heads(&[]))]))
        .unwrap();
    keys(c.as_mut(), &seq);
}

#[test]
fn a_click_on_a_matrix_moves_the_cursor_and_a_second_one_selects() {
    let mut c = channels(vec![("report_cursor", true.into())]);
    texts(c.as_ref(), 50);
    let mut at = |row, col| {
        let mut out = Vec::new();
        let used = c.on_mouse(&click(row, col, 50), &mut out);
        (used, out)
    };
    let cursor = |row, column| Emit::Change(map(vec![("cursor", spot(row, column))]));
    assert_eq!(at(6, 22), (true, vec![cursor(Some("log"), Some("coder"))]));
    let select = Emit::Select { index: 1, value: spot(Some("log"), Some("coder")) };
    assert_eq!(at(6, 22), (true, vec![select]));
    assert_eq!(at(0, 9), (true, vec![cursor(None, Some("lead"))]));
    assert_eq!(at(4, 1), (true, vec![cursor(Some("ops"), None)]));
    for nowhere in [(5, 20), (0, 1), (4, 49)] {
        assert_eq!(at(nowhere.0, nowhere.1), (false, vec![]), "{nowhere:?}");
    }
}

#[test]
fn a_matrix_scrolls_sideways_with_the_cursor() {
    let names: Vec<String> = (0..12).map(|i| format!("worker-{i:02}")).collect();
    let ends = map(vec![
        (names[0].as_str(), "●".into()),
        (names[11].as_str(), "●".into()),
    ]);
    let row = map(vec![("label", "# all".into()), ("cells", ends)]);
    let columns = Value::Array(names.iter().map(|n| n.as_str().into()).collect());
    let props = map(vec![("columns", columns), ("rows", Value::Array(vec![row]))]);
    let mut c = build("matrix", &props).unwrap();
    let rows = texts(c.as_ref(), 60);
    assert!(rows[0].contains("worker-00") && rows[0].contains("+9 →"), "{rows:#?}");
    for name in &names {
        keys(c.as_mut(), &[key(KeyCode::Right)]);
        let rows = texts(c.as_ref(), 60);
        assert!(rows[0].contains(name.as_str()), "{name}: {rows:#?}");
        // the row runs through every column on its way to the last
        assert!(rows[2].starts_with("# all") && rows[2].contains("━━━━━━━━━━"), "{rows:#?}");
    }
    let rows = texts(c.as_ref(), 60);
    assert!(rows[0].starts_with("← 9") && !rows[0].contains('→'), "{rows:#?}");
    keys(c.as_mut(), &[key(KeyCode::Home), key(KeyCode::Right)]);
    assert!(texts(c.as_ref(), 60)[0].contains("worker-00"));
}

#[test]
fn a_suggested_message_gives_way_to_the_first_letter() {
    let suggest = || {
        let props = vec![
            ("value", "What is here?".into()),
            ("gives_way", true.into()),
        ];
        let mut c = build("composer", &map(vec![("report_draft", true.into())])).unwrap();
        c.update(&map(props)).unwrap();
        c
    };
    let enter = [key(KeyCode::Enter)];
    let sent = |c: &mut dyn Component| keys(c, &enter);

    let mut c = suggest();
    keys(c.as_mut(), &chars("你好 all"));
    assert!(sent(c.as_mut()).contains(&Emit::Submit("你好 all".into())));
    let mut c = suggest();
    c.on_input(&Input::Paste("pasted".into()), &mut Vec::new());
    assert!(sent(c.as_mut()).contains(&Emit::Submit("pasted".into())));
    let mut c = suggest();
    assert!(sent(c.as_mut()).contains(&Emit::Submit("What is here?".into())));
    let mut c = suggest();
    keys(c.as_mut(), &[key(KeyCode::Backspace)]);
    keys(c.as_mut(), &chars("mine"));
    assert!(sent(c.as_mut()).contains(&Emit::Submit("mine".into())));
    // a cursor key makes it the user's own
    let mut c = suggest();
    keys(c.as_mut(), &[key(KeyCode::End)]);
    keys(c.as_mut(), &chars(" Please"));
    assert!(sent(c.as_mut()).contains(&Emit::Submit("What is here? Please".into())));
}

#[test]
fn a_row_of_a_tree_that_is_too_long_loses_its_detail_first_and_its_label_last() {
    let row = |label: &str, detail: &str, note: &str, least: Option<i64>| {
        let item = map(vec![
            ("label", label.into()),
            ("detail", detail.into()),
            ("note", note.into()),
        ]);
        let mut props = vec![("items", Value::Array(vec![item]))];
        if let Some(least) = least {
            props.push(("label_min", least.into()));
        }
        build("tree", &map(props)).unwrap()
    };
    let one = |tree: &dyn Component, width: u16| {
        let line = texts(tree, width).remove(0);
        assert!(display_width(&line) <= usize::from(width), "{width}: {line:?}");
        line.trim_start().to_owned()
    };
    let tree = row("reviewer", "reads what the others changed", "creature", None);
    for width in 24..90 {
        let line = one(&*tree, width);
        assert!(line.starts_with("reviewer") && line.ends_with("  creature"), "{line:?}");
        assert_eq!(line.contains("changed"), !line.contains('…') && width > 50, "{line:?}");
    }
    // then the note, and the label only down to its least
    assert!(one(&*tree, 16).starts_with("reviewer"));
    let long = row("a name of twenty cells", "", "a long note as well", Some(12));
    assert!(one(&*long, 40).ends_with("  a long note as well"));
    let line = one(&*long, 24);
    assert!(line.starts_with("a name of t…") && line.ends_with("  a long…"), "{line:?}");
    // no blank before the sign where the text is cut
    let wide = row("name", "送審的修改 每一個", "", Some(4));
    let cut = one(&*wide, 20);
    assert!(cut.ends_with("修改…"), "{cut:?}");
}

#[test]
fn tree_wheel_scrolls_without_changing_selection() {
    let items = (0..20)
        .map(|i| map(vec![("label", format!("run-{i:02}").into())]))
        .collect();
    let mut tree =
        build("tree", &map(vec![("items", Value::Array(items)), ("height", 4.into())])).unwrap();
    let mut out = Vec::new();
    for _ in 0..10 {
        tree.on_mouse(&Mouse { act: MouseAct::ScrollDown, row: 0, col: 0, width: 24 }, &mut out);
    }
    assert!(texts(tree.as_ref(), 24)[3].contains("run-19"));
    assert!(out.is_empty());
    tree.update(&map(vec![("selected", "run-00".into())]))
        .unwrap();
    assert!(texts(tree.as_ref(), 24)[3].contains("run-19"));
    let selected = keys(tree.as_mut(), &[(KeyCode::Enter, KeyModifiers::NONE)]);
    assert!(
        matches!(selected.last(), Some(Emit::Select { value, .. }) if *value == Value::from("run-00"))
    );
    assert!(texts(tree.as_ref(), 24)[0].contains("run-00"));
    tree.on_mouse(&Mouse { act: MouseAct::ScrollDown, row: 0, col: 0, width: 24 }, &mut out);
    assert!(texts(tree.as_ref(), 24)[0].contains("run-03"));
    tree.on_mouse(&Mouse { act: MouseAct::Click, row: 1, col: 3, width: 24 }, &mut out);
    assert!(
        matches!(out.last(), Some(Emit::Select { value, .. }) if *value == Value::from("run-04"))
    );
    keys(tree.as_mut(), &[(KeyCode::End, KeyModifiers::NONE)]);
    assert!(texts(tree.as_ref(), 24)[3].contains("run-19"));
}

/// `n` items of a tree: "run-00", "run-01", …
fn runs(n: usize) -> Value {
    let label = |i| map(vec![("label", format!("run-{i:02}").into())]);
    Value::Array((0..n).map(label).collect())
}

#[test]
fn a_tree_that_cannot_move_lets_the_wheel_go_on() {
    let wheel = |act| Mouse { act, row: 0, col: 0, width: 24 };
    let (up, down) = (wheel(MouseAct::ScrollUp), wheel(MouseAct::ScrollDown));
    for (rows, height, steps) in [
        (3, 4, 0),
        (4, 4, 0),
        (3, 0, 0),
        (0, 4, 0),
        (6, 4, 1),
        (9, 4, 2),
    ] {
        let props = map(vec![("items", runs(rows)), ("height", height.into())]);
        let mut tree = build("tree", &props).unwrap();
        let mut turn = |m| {
            (0..9)
                .take_while(|_| tree.on_mouse(m, &mut Vec::new()))
                .count()
        };
        assert_eq!((turn(&up), turn(&down)), (0, steps), "{rows} rows in {height}, from the top");
        assert_eq!((turn(&down), turn(&up)), (0, steps), "{rows} rows in {height}, from the end");
    }
}

#[test]
fn a_tree_keeps_its_row_in_view_until_the_wheel_leaves_it() {
    let selected = |at: &str| map(vec![("selected", at.into())]);
    let props = map(vec![
        ("items", runs(20)),
        ("height", 8.into()),
        ("selected", "run-07".into()),
    ]);
    let mut tree = build("tree", &props).unwrap();
    assert!(texts(tree.as_ref(), 24)[7].contains("run-07"));

    // fewer rows, as after a resize: the selected one stays
    tree.update(&map(vec![("height", 4.into())])).unwrap();
    assert!(texts(tree.as_ref(), 24)[3].contains("run-07"));

    // scrolled away, new items above the selected one leave the view where it is
    tree.update(&selected("run-00")).unwrap();
    let down = Mouse { act: MouseAct::ScrollDown, row: 0, col: 0, width: 24 };
    for _ in 0..2 {
        assert!(tree.on_mouse(&down, &mut Vec::new()));
    }
    let mut items = runs(20).as_array().unwrap().clone();
    items.insert(0, map(vec![("label", "new".into())]));
    tree.update(&map(vec![
        ("items", Value::Array(items)),
        ("selected", "run-00".into()),
    ]))
    .unwrap();
    assert!(texts(tree.as_ref(), 24)[0].contains("run-05"));

    // another list with its first item selected is shown from there
    let label = |s: &str| map(vec![("label", s.into())]);
    let others = ["new", "b", "c", "d", "e", "f", "g", "h"].map(label);
    tree.update(&selected("new")).unwrap();
    assert!(tree.on_mouse(&down, &mut Vec::new()));
    tree.update(&map(vec![("items", runs(20)), ("selected", "run-00".into())]))
        .unwrap();
    assert!(texts(tree.as_ref(), 24)[0].contains("run-00"));

    // a key brings the selected row back, also one that has no row to go to
    tree.update(&map(vec![
        ("items", Value::Array(others.into())),
        ("selected", "new".into()),
    ]))
    .unwrap();
    assert!(texts(tree.as_ref(), 24)[0].contains("new"));
    assert!(tree.on_mouse(&down, &mut Vec::new()));
    let up = Input::Key { code: KeyCode::Up, mods: KeyModifiers::NONE, pasted: false };
    assert!(tree.on_input(&up, &mut Vec::new()));
    assert!(texts(tree.as_ref(), 24)[0].contains("new"));
    assert!(!tree.on_input(&up, &mut Vec::new()), "there already: the key goes on");
}

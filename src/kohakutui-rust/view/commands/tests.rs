use crossterm::event::{KeyCode, KeyModifiers};

use super::*;
use crate::proto::value::map;
use crate::proto::Value;

const FILES: NodeId = 100;
const FILE: NodeId = 101;

/// (name, keys, where, when, changed by the user); its name is its hint.
type Row = (&'static str, &'static [&'static str], Option<NodeId>, &'static str, bool);

fn table(rows: &[Row]) -> Commands {
    let row = |(name, keys, place, when, changed): &Row| {
        map(vec![
            ("name", (*name).into()),
            ("keys", Value::Array(keys.iter().map(|k| (*k).into()).collect())),
            ("where", Value::Array(place.iter().map(|p| (*p).into()).collect())),
            ("when", (*when).into()),
            ("hint", (*name).into()),
            ("changed", (*changed).into()),
        ])
    };
    let rows = Value::Array(rows.iter().map(row).collect());
    let mut out = Commands::default();
    out.set(Command::parse_all(&rows).unwrap());
    out
}

fn key(name: &str) -> (KeyCode, KeyModifiers) {
    Chord::parse(name).unwrap().parts()
}

fn runs(name: &str) -> Press {
    Press::Runs(name.to_owned())
}

fn names(hints: Vec<(String, String)>) -> Vec<String> {
    hints
        .into_iter()
        .map(|(key, word)| format!("{key} {word}"))
        .collect()
}

#[test]
fn a_condition_is_read_with_the_usual_order_of_its_words() {
    let on = |name: &str| ["a", "b.c"].contains(&name);
    let cases = [
        ("", true),
        ("a", true),
        ("x", false),
        ("not x", true),
        ("x and x or a", true),
        ("a or x and x", true),
        ("(a or x) and x", false),
        ("not (x or b.c)", false),
        ("not x and not x", true),
    ];
    for (text, holds) in cases {
        assert_eq!(When::parse(text).unwrap().holds(&on), holds, "{text}");
    }
    assert_eq!(When::parse("a and not (b or a)").unwrap().flags(), ["a", "b", "a"]);
    for wrong in ["and", "a b", "a and", "(a", "a)", "a & b", "not", "()"] {
        assert!(When::parse(wrong).is_err(), "{wrong}");
    }
}

#[test]
fn the_nearest_command_wins_a_key() {
    let mut t = table(&[
        ("everywhere", &["ctrl+g"], None, "", false),
        ("busy", &["ctrl+g"], None, "busy", false),
        ("here", &["ctrl+g"], Some(FILES), "", false),
        ("mine", &["ctrl+g"], Some(FILE), "", false),
        ("chosen", &["ctrl+g"], Some(FILE), "", true),
    ]);
    let at = |area| Now { area, ..Now::default() };
    assert_eq!(t.press(&at(None), key("ctrl+g")), runs("everywhere"));
    assert_eq!(t.press(&at(Some(FILES)), key("ctrl+g")), runs("here"));
    assert_eq!(t.press(&at(Some(FILE)), key("ctrl+g")), runs("chosen"));
    t.set_flags(vec![("busy".into(), true)]);
    assert_eq!(t.press(&at(None), key("ctrl+g")), runs("busy"));
    assert_eq!(t.press(&at(None), key("ctrl+h")), Press::Passes);
}

#[test]
fn a_letter_belongs_to_the_field_one_writes_in() {
    let mut t = table(&[
        ("rename", &["r"], None, "", false),
        ("find", &["ctrl+p"], None, "", false),
    ]);
    let writing = Now { writing: true, ..Now::default() };
    assert_eq!(t.press(&writing, key("r")), Press::Passes);
    assert_eq!(names(t.hints(&writing)), ["ctrl+p find"]);
    assert_eq!(t.press(&Now::default(), key("r")), runs("rename"));
    assert_eq!(names(t.hints(&Now::default())), ["r rename", "ctrl+p find"]);
}

#[test]
fn a_sequence_shows_how_it_goes_on_and_takes_only_letters_away() {
    let mut t = table(&[
        ("stop", &["esc esc"], None, "", false),
        ("top", &["g g"], None, "", false),
        ("end", &["g e"], None, "", false),
    ]);
    let now = Now::default();
    // esc does what it always does, and begins the sequence
    assert_eq!(t.press(&now, key("esc")), Press::Passes);
    assert_eq!(names(t.hints(&now)), ["esc stop"]);
    assert_eq!(t.press(&now, key("esc")), runs("stop"));
    assert!(!t.waiting());

    assert_eq!(t.press(&now, key("g")), Press::Waits);
    assert_eq!(names(t.hints(&now)), ["g top", "e end"]);
    assert_eq!(t.press(&now, key("e")), runs("end"));

    // another key ends it and is itself again
    t.press(&now, key("g"));
    assert_eq!(t.press(&now, key("esc")), Press::Passes);
    assert_eq!(t.press(&now, key("esc")), runs("stop"));
}

#[test]
fn an_open_dialog_has_its_keys_first() {
    let mut t = table(&[
        ("back", &["esc"], None, "", false),
        ("tick", &["ctrl+a"], None, "dialog", false),
    ]);
    let now = Now { dialog: true, ..Now::default() };
    assert_eq!(t.press(&now, key("esc")), Press::Passes);
    assert_eq!(t.press(&now, key("ctrl+a")), runs("tick"));
    assert_eq!(names(t.hints(&now)), ["ctrl+a tick"]);
    assert_eq!(t.after_dialog(&now, key("esc")), Some("back".to_owned()));
}

#[test]
fn the_engine_has_its_own_keys_until_the_user_chooses_others() {
    let find = |t: &Commands, name: &str| {
        let (code, mods) = key(name);
        t.own(code, mods)
    };
    let mut t = Commands::default();
    assert_eq!(find(&t, "ctrl+f"), Some(Own::Find));
    // help is there only when the application says so
    assert_eq!(find(&t, "f1"), None);
    t = table(&[
        ("ui.find", &["ctrl+g"], None, "", true),
        ("ui.help", &["f1"], None, "", false),
    ]);
    assert_eq!(find(&t, "ctrl+f"), None);
    assert_eq!(find(&t, "ctrl+g"), Some(Own::Find));
    assert_eq!(find(&t, "f1"), Some(Own::Help));
    // what there is only in full screen is not valid inline
    let now = Now { fullscreen: true, ..Now::default() };
    let names = t.valid_names(&now);
    assert_eq!(names[..2], ["ui.find", "ui.help"]);
    assert!(names.contains(&"ui.pick".to_owned()));
    let names = t.valid_names(&Now::default());
    assert!(names.contains(&"ui.redraw".to_owned()) && names.contains(&"ui.help".to_owned()));
    assert!(!names.contains(&"ui.find".to_owned()) && !names.contains(&"ui.pick".to_owned()));
}

#[test]
fn keys_are_written_as_they_are_read() {
    let names = [
        "ctrl+t",
        "alt+enter",
        "f2",
        "shift+f6",
        "+",
        "ctrl++",
        "space",
        "ctrl+alt+x",
        "/",
    ];
    for name in names {
        let chord = Chord::parse(name).unwrap();
        assert_eq!(chord.to_string(), name);
        let (code, mods) = chord.parts();
        assert_eq!(Chord::of(code, mods), Some(chord), "{name}");
    }
    assert_eq!(Chord::of(KeyCode::Char('A'), KeyModifiers::SHIFT), Chord::parse("a"));
    assert_eq!(Chord::of(KeyCode::CapsLock, KeyModifiers::NONE), None);
    for wrong in ["", "ctrl+", "hyper+x", "f0x", "xy"] {
        assert_eq!(Chord::parse(wrong), None, "{wrong}");
    }
}

//! Stage: ask. What terminals answer against what is known of them afterwards.

use std::collections::VecDeque;
use std::io;
use std::time::Duration;

use super::*;

/// A terminal that answers in pieces, whatever it is asked.
struct Script {
    pieces: VecDeque<Vec<u8>>,
    asked: Vec<u8>,
}

impl Line for Script {
    fn say(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.asked.extend(bytes);
        Ok(())
    }

    fn hear(&mut self, _within: Duration) -> io::Result<Option<Vec<u8>>> {
        Ok(self.pieces.pop_front())
    }
}

fn asked(pieces: &[&str], around: Around) -> (Asked, String) {
    let pieces = pieces.iter().map(|p| p.as_bytes().to_vec()).collect();
    let mut script = Script { pieces, asked: Vec::new() };
    let asked = ask(&mut script, &around).unwrap();
    (asked, String::from_utf8(script.asked).unwrap())
}

fn xterm() -> Around {
    Around { term: "xterm-256color".into(), ..Around::default() }
}

#[test]
fn every_terminal_is_known_by_what_it_answers() {
    use Keyboard::{Kitty as Keys, Xterm};
    let tmux = |says: &str| Around { tmux: Some(says.into()), ..xterm() };
    let program = |name: &str| Around { program: name.into(), ..xterm() };
    let place = "\x1b[5;1R\x1b[5;2R";
    let all = |rest: &str| format!("{place}{rest}\x1b[?62;22c");
    // name, what it answers, around it; then: light, keys, pictures, cell
    let cases = [
        (
            "kitty over ssh",
            all("\x1b]11;rgb:1e1e/1e1e/2e2e\x1b\\\x1b[?0u\x1bP>|kitty(0.35.2)\x1b\\\x1b[6;40;18t"),
            xterm(),
            (false, Some(Keys), Some(Pictures::Kitty), Some((18, 40))),
        ),
        (
            "a kitty from before pictures were placed with text",
            all("\x1bP>|kitty(0.26.5)\x1b\\\x1b[?0u"),
            xterm(),
            (false, Some(Keys), None, None),
        ),
        (
            "ghostty by its name in the environment",
            all("\x1b]11;rgb:ff/ff/ff\x07\x1b[?0u"),
            program("ghostty"),
            (true, Some(Keys), Some(Pictures::Kitty), None),
        ),
        (
            "iTerm2",
            format!("{place}\x1bP>|iTerm2 3.5.0\x1b\\\x1b[?64;1;2;4;6;17;18;21;22c"),
            xterm(),
            (false, None, Some(Pictures::Iterm2), None),
        ),
        (
            "foot",
            format!("{place}\x1b]11;rgb:fafa/f0f0/e0e0\x1b\\\x1b[?0u\x1b[6;17;8t\x1b[?62;4;22c"),
            xterm(),
            (true, Some(Keys), Some(Pictures::Sixel), Some((8, 17))),
        ),
        (
            "Windows Terminal",
            format!("{place}\x1b]11;rgb:0c0c/0c0c/0c0c\x1b\\\x1b[6;20;10t\x1b[?61;4;6;7;14;21c"),
            Around { windows: true, ..Around::default() },
            (false, None, Some(Pictures::Sixel), Some((10, 20))),
        ),
        (
            "tmux, its keys set to be told apart",
            format!("{place}\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1bP>|tmux 3.5a\x1b\\\x1b[?1;2;4c"),
            tmux("256,extkeys,RGB,title keys=on as=csi-u\n"),
            (true, Some(Xterm), None, None),
        ),
        (
            "tmux in kitty, as it is set up at first",
            format!("{place}\x1bP>|tmux 3.5a\x1b\\\x1b[?1;2;4c"),
            Around { program: "tmux".into(), ..tmux("256,extkeys,title keys=off as=xterm\n") },
            (false, None, None, None),
        ),
        (
            "tmux that does not know its terminal sends such keys",
            format!("{place}\x1bP>|tmux 3.5a\x1b\\\x1b[?1;2;4c"),
            tmux("bpaste,title keys=on as=csi-u\n"),
            (false, None, None, None),
        ),
        (
            "Terminal of macOS",
            format!("{place}\x1b]11;rgb:ffff/ffff/ffff\x07\x1b[?1;2c"),
            program("Apple_Terminal"),
            (true, None, None, None),
        ),
    ];
    for (name, said, around, expected) in cases {
        let (got, _) = asked(&[&said], around);
        let t = &got.terminal;
        assert_eq!((t.light(), t.keyboard, t.pictures, t.cell), expected, "{name}");
        assert_eq!((got.cursor, got.typed.as_str(), got.late), (Some((0, 4)), "", false), "{name}");
        assert!(!t.wide_lines, "{name}");
    }
}

#[test]
fn answers_in_pieces_and_keys_between_them_are_told_apart() {
    let said = [
        "hel\x1b[5;9R\x1b[5;1",
        "1Rl\x1b]11;rgb:ffff/",
        "ffff/ffff\x1b",
        "\\o\r\x1b[A珠\x1b[?6",
        "2c",
    ];
    let (got, _) = asked(&said, xterm());
    assert!(got.terminal.light());
    assert!(got.terminal.wide_lines, "the line took two columns");
    assert_eq!(got.cursor, Some((8, 4)));
    assert_eq!((got.typed.as_str(), got.late), ("hello\n珠", false));
}

#[test]
fn a_terminal_that_does_not_answer_or_would_print_the_question_is_left_alone() {
    for term in ["", "dumb", "linux"] {
        let around = Around { term: term.into(), light: true, ..Around::default() };
        let (got, question) = asked(&["\x1b[?6c"], around);
        assert_eq!(question, "", "{term:?} is asked nothing");
        assert!(got.terminal.light() && !got.late, "{term:?}");
    }
    let (got, question) = asked(&[], xterm());
    assert!(!question.is_empty());
    assert_eq!(got.terminal, Terminal::default());
    assert!(got.late, "its answers may still come");
}

/// The last question is answered by GNU screen itself, the colour by the terminal around it.
#[test]
fn inside_gnu_screen_the_colour_may_come_after_the_end() {
    let screen = Around { screen: true, ..xterm() };
    let said = [
        "\x1b[1;1R\x1b[1;2R\x1b[?1;2c",
        "\x1b]11;rgb:ffff/ffff/ffff\x1b\\",
    ];
    assert!(asked(&said, screen).0.terminal.light());
}

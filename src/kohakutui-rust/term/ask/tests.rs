//! Stage: ask. What terminals answer against what is known of them afterwards.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::line::{Heard, Line};
use super::*;

/// A terminal that answers in pieces, whatever it is asked.
struct Script {
    pieces: Rc<RefCell<VecDeque<Vec<u8>>>>,
    asked: Rc<RefCell<Vec<u8>>>,
}

impl Script {
    /// The terminal, and where more is put for it to say.
    fn new(pieces: &[&str]) -> (Script, Rc<RefCell<VecDeque<Vec<u8>>>>) {
        let pieces: VecDeque<_> = pieces.iter().map(|p| p.as_bytes().to_vec()).collect();
        let pieces = Rc::new(RefCell::new(pieces));
        (Script { pieces: pieces.clone(), asked: Rc::default() }, pieces)
    }
}

impl Line for Script {
    fn say(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.asked.borrow_mut().extend(bytes);
        Ok(())
    }

    fn hear(&mut self, within: Duration) -> io::Result<Heard> {
        let next = self.pieces.borrow_mut().pop_front();
        match next {
            Some(piece) => Ok(Heard::Bytes(piece)),
            None => {
                std::thread::sleep(within);
                Ok(Heard::Nothing)
            }
        }
    }
}

/// A round heard until `AT_ONCE`, and what was asked.
fn asked(pieces: &[&str], around: Around) -> (Round<Script>, String) {
    let (script, _) = Script::new(pieces);
    let question = script.asked.clone();
    let mut round = Round::begin(script, around).unwrap();
    round.wait(AT_ONCE).unwrap();
    let question = String::from_utf8(question.take()).unwrap();
    (round, question)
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
        let (mut got, _) = asked(&[&said], around);
        let t = got.terminal();
        assert_eq!((t.light(), t.keyboard, t.pictures, t.cell), expected, "{name}");
        assert_eq!((got.cursor(), got.is_whole()), (Some((0, 4)), true), "{name}");
        assert!(got.typed().is_empty(), "{name}");
        assert!(!t.wide_lines, "{name}");
    }
}

#[test]
fn answers_in_pieces_and_keys_between_them_are_told_apart() {
    let said = [
        "hel\x1b[5;9R\x1b[5;1",
        "1Rl\x1b]11;rgb:ffff/",
        "ffff/ffff\x1b",
        "\\o\r\x1b[A珠\x1bx\x1b[?6",
        "2c",
    ];
    let (mut got, _) = asked(&said, xterm());
    assert!(got.is_whole() && got.terminal().light());
    assert!(got.terminal().wide_lines, "the line took two columns");
    assert_eq!(got.cursor(), Some((8, 4)));
    assert_eq!(got.typed(), "hello\r\x1b[A珠\x1bx".as_bytes());
}

#[test]
fn a_terminal_that_would_print_the_questions_is_asked_for_the_cursor_at_most() {
    let never = Around { never: true, ..xterm() };
    let named = |term: &str| Around { term: term.into(), light: true, ..Around::default() };
    let cases = [
        (named(""), "", None),
        (named("dumb"), "", None),
        (named("linux"), CURSOR, Some((2, 6))),
        (never, CURSOR, Some((2, 6))),
    ];
    for (around, question, cursor) in cases {
        let (light, term) = (around.light, around.term.clone());
        let answer: &[&str] = if question.is_empty() {
            &[]
        } else {
            &["\x1b[7;3R"]
        };
        let (got, said) = asked(answer, around);
        assert_eq!((said.as_str(), got.cursor()), (question, cursor), "{term:?}");
        assert_eq!((got.is_whole(), got.terminal().light()), (true, light), "{term:?}");
    }
}

/// Whoever is slow is not waited for, and what they say later counts.
#[test]
fn the_start_waits_a_moment_and_the_answers_are_heard_after_it() {
    let begun = Instant::now();
    let (script, later) = Script::new(&["\x1b[7;1R"]);
    let mut got = Round::begin(script, xterm()).unwrap();
    got.wait(AT_ONCE).unwrap();
    assert!(begun.elapsed() < AT_ONCE * 3, "{:?}", begun.elapsed());
    assert_eq!((got.is_whole(), got.is_over()), (false, false));
    assert_eq!(got.terminal(), Terminal::default());

    // an answer broken off over a slow line, a key alone, and Alt with the key answers begin with
    let come = |got: &mut Round<Script>, said: &str| {
        later.borrow_mut().push_back(said.as_bytes().to_vec());
        for _ in 0..3 {
            got.hear(Duration::from_millis(30)).unwrap();
        }
        String::from_utf8(got.typed()).unwrap()
    };
    assert_eq!(come(&mut got, "a\x1b]11;rgb:ff"), "a");
    assert_eq!(come(&mut got, "/ff/ff\x07\x1b"), "\x1b");
    assert_eq!(come(&mut got, "\x1b]"), "\x1b]");
    assert_eq!(come(&mut got, "\x1b[7;"), "");
    assert_eq!(come(&mut got, "2R\x1b[?62;4cb"), "b");
    assert!(got.is_whole() && got.terminal().light());
    assert_eq!(got.terminal().pictures, Some(Pictures::Sixel));
    assert_eq!(got.cursor(), Some((0, 6)));
}

/// The last question is answered by GNU screen itself, the colour by the terminal around it.
#[test]
fn inside_gnu_screen_the_colour_may_come_after_the_end() {
    let screen = Around { screen: true, ..xterm() };
    let said = [
        "\x1b[1;1R\x1b[1;2R\x1b[?1;2c",
        "\x1b]11;rgb:ffff/ffff/ffff\x1b\\",
    ];
    assert!(asked(&said, screen).0.terminal().light());
}

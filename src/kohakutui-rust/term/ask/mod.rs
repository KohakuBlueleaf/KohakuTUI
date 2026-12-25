//! What the terminal can do, asked once when the engine takes it.
//!
//! Every question goes out in one piece and ends with one that every terminal answers (its
//! device attributes), so one round trip tells what is there and what is not. Whoever does not
//! even answer that is given up after `PATIENCE`. What the user typed meanwhile is kept.

mod line;
mod replies;
#[cfg(test)]
mod tests;

use std::io;
use std::time::{Duration, Instant};

pub(super) use line::{Line, Tty};

/// How long a terminal may take, also one at the far end of ssh.
const PATIENCE: Duration = Duration::from_millis(1000);

/// Where the cursor is, a line character, where it is then, and all of it undone.
const PLACE: &str = "\x1b7\x1b[6n─\x1b[6n\x1b8\x1b[K";
const BACKGROUND: &str = "\x1b]11;?\x1b\\";
const KEYBOARD: &str = "\x1b[?u";
const NAME: &str = "\x1b[>0q";
/// The size of a cell in pixels.
const CELL: &str = "\x1b[16t";
/// The device attributes, which end the round.
const LAST: &str = "\x1b[c";

/// How a terminal is shown real pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pictures {
    /// Graphics of kitty, placed with characters.
    Kitty,
    /// Inline files of iTerm2.
    Iterm2,
    Sixel,
}

impl Pictures {
    pub fn parse(name: &str) -> Option<Pictures> {
        match name {
            "kitty" => Some(Pictures::Kitty),
            "iterm2" => Some(Pictures::Iterm2),
            "sixel" => Some(Pictures::Sixel),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Pictures::Kitty => "kitty",
            Pictures::Iterm2 => "iterm2",
            Pictures::Sixel => "sixel",
        }
    }
}

/// How a terminal is asked to tell keys apart that are one key without it, such as shift+enter
/// and enter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keyboard {
    /// The protocol of kitty.
    Kitty,
    /// xterm's way, which tmux takes where its settings allow it.
    Xterm,
}

/// What a terminal says of itself; nothing of it where it did not answer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Terminal {
    /// Its name and version, as it gives them.
    pub name: String,
    pub background: Option<(u8, u8, u8)>,
    /// `COLORFGBG` names a light background.
    pub light_by_env: bool,
    pub keyboard: Option<Keyboard>,
    pub pictures: Option<Pictures>,
    /// Width and height of a cell in pixels.
    pub cell: Option<(u16, u16)>,
    /// A line character takes two columns.
    pub wide_lines: bool,
}

impl Terminal {
    /// Whether the background is a light one.
    pub fn light(&self) -> bool {
        match self.background {
            Some((r, g, b)) => {
                let lit = 299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b);
                lit > 127_500
            }
            None => self.light_by_env,
        }
    }
}

/// What the environment says about the terminal.
#[derive(Debug, Clone, Default)]
pub(super) struct Around {
    /// `TERM` and `TERM_PROGRAM`.
    term: String,
    program: String,
    light: bool,
    screen: bool,
    /// Inside tmux: what it says of the terminal around it and of its keys.
    tmux: Option<String>,
    windows: bool,
}

impl Around {
    pub fn detect() -> Around {
        let get = |name: &str| std::env::var(name).unwrap_or_default();
        let set = |name| std::env::var_os(name).is_some();
        let light = get("COLORFGBG");
        Around {
            term: get("TERM"),
            program: get("TERM_PROGRAM"),
            light: matches!(light.rsplit(';').next(), Some("7" | "15")),
            screen: set("STY") && !set("TMUX"),
            tmux: set("TMUX").then(tmux_says),
            windows: cfg!(windows),
        }
    }

    /// Whether it would print the questions instead of answering them.
    fn is_mute(&self) -> bool {
        !self.windows && matches!(self.term.as_str(), "" | "dumb" | "linux")
    }

    fn questions(&self) -> String {
        if self.windows {
            // an older console garbles the answer about the name on its way to the program
            return [PLACE, BACKGROUND, CELL, LAST].concat();
        }
        [PLACE, BACKGROUND, KEYBOARD, NAME, CELL, LAST].concat()
    }
}

/// What tmux knows the terminal around it can do, and how it sends keys, in one line.
fn tmux_says() -> String {
    let what = "#{client_termfeatures} keys=#{extended-keys} as=#{extended-keys-format}";
    let said = std::process::Command::new("tmux")
        .args(["display-message", "-p", what])
        .stdin(std::process::Stdio::null())
        .output();
    said.map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// One round of questions and answers.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Asked {
    pub terminal: Terminal,
    /// The column and row of the cursor.
    pub cursor: Option<(u16, u16)>,
    /// What the user typed meanwhile.
    pub typed: String,
    /// It did not end the round: answers may still come.
    pub late: bool,
}

/// Asks the terminal behind `line`, which is in raw mode.
pub(super) fn ask(line: &mut impl Line, around: &Around) -> io::Result<Asked> {
    if around.is_mute() {
        return Ok(Asked {
            terminal: Terminal { light_by_env: around.light, ..Terminal::default() },
            ..Asked::default()
        });
    }
    line.say(around.questions().as_bytes())?;

    let until = Instant::now() + PATIENCE;
    let mut heard = Vec::new();
    let said = loop {
        let said = replies::read(&heard);
        // GNU screen ends the round by itself, before the terminal around it named its colour
        let whole = said.attributes.is_some() && (!around.screen || said.background.is_some());
        let left = until.saturating_duration_since(Instant::now());
        if whole || left.is_zero() {
            break said;
        }
        match line.hear(left)? {
            Some(more) => heard.extend(more),
            None => break said,
        }
    };
    line.put_back()?;
    Ok(Asked {
        cursor: said.cursor.first().copied(),
        late: said.attributes.is_none(),
        typed: replies::text(&said.rest),
        terminal: known(said, around),
    })
}

/// Whether a kitty places pictures with characters, which it does from 0.28 on. The name is
/// `kitty(0.35.2)`; one that gives none is taken for a new one.
fn places(name: &str) -> bool {
    let version = name.trim_end_matches(')').rsplit('(').next();
    let mut numbers = version.unwrap_or_default().split('.').map(str::parse);
    match (numbers.next(), numbers.next()) {
        (Some(Ok(major)), Some(Ok(minor))) => (major, minor) >= (0u32, 28u32),
        _ => true,
    }
}

fn known(said: replies::Said, around: &Around) -> Terminal {
    let name = said.name.unwrap_or_default();
    let is = |what: &str| {
        name.to_lowercase().starts_with(what)
            || around.program.to_lowercase().starts_with(what)
            || (around.tmux.is_none() && around.term.contains(what))
    };
    let tmux = around.tmux.as_deref().map(str::trim);
    let sixel = said.attributes.is_some_and(|all| all.contains(&4));
    let pictures = match tmux {
        // tmux keeps pictures its own way: it blackens what is clear and draws them cut off
        Some(_) => None,
        None if around.screen => None,
        None if is("kitty") && !places(&name) => None,
        None if is("kitty") || is("ghostty") => Some(Pictures::Kitty),
        None if is("iterm") || is("wezterm") => Some(Pictures::Iterm2),
        None => sixel.then_some(Pictures::Sixel),
    };
    let keyboard = match tmux {
        _ if around.windows => None,
        _ if said.keyboard => Some(Keyboard::Kitty),
        Some(says) => {
            let all = ["extkeys", "as=csi-u"]
                .iter()
                .all(|what| says.contains(what));
            (all && !says.contains("keys=off")).then_some(Keyboard::Xterm)
        }
        _ => None,
    };
    let wide_lines = match said.cursor[..] {
        [(before, _), (behind, _)] => behind == before + 2,
        _ => false,
    };
    Terminal {
        background: said.background,
        light_by_env: around.light,
        cell: said.cell,
        name,
        keyboard,
        pictures,
        wide_lines,
    }
}

//! Drops the answers of a terminal that come after nobody waits for them any more.
//!
//! crossterm knows no answer about colours or names: it reads one as Alt and a character, and
//! then the rest as text, which would stand in the input box.

use std::collections::VecDeque;
use std::io;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyModifiers};

use super::pasting::Source;
use super::InputEv;
use crate::widgets::Input;

/// How long after the start an answer may still come.
const LONGEST_WAY: Duration = Duration::from_secs(15);
/// The rest of an answer comes in one piece with its beginning, or soon after it.
const REST: Duration = Duration::from_millis(40);
/// More characters than this has no answer.
const LONGEST: usize = 200;

/// A `Source` without late answers.
pub(crate) struct Late<S> {
    source: S,
    /// None: every answer came in time.
    until: Option<Instant>,
    /// Read already, and no answer.
    ahead: VecDeque<InputEv>,
}

impl<S: Source> Late<S> {
    pub fn new(source: S, late: bool) -> Self {
        let until = late.then(|| source.now() + LONGEST_WAY);
        Late { source, until, ahead: VecDeque::new() }
    }

    /// Reads on behind the key an answer would begin with; whether it was one. If not, what was
    /// read is kept.
    fn is_answer(&mut self, begins: &str) -> io::Result<bool> {
        let mut said = String::new();
        while said.len() < LONGEST {
            let Some(ev) = self.source.next(REST)? else {
                break;
            };
            let key = key(&ev);
            self.ahead.push_back(ev);
            match key {
                Some((KeyCode::Char('g'), KeyModifiers::CONTROL))
                | Some((KeyCode::Char('\\'), KeyModifiers::ALT)) => {
                    let whole = said.starts_with(begins);
                    if whole {
                        self.ahead.clear();
                    }
                    return Ok(whole);
                }
                Some((KeyCode::Char(c), _)) => said.push(c),
                _ => break,
            }
        }
        Ok(false)
    }
}

impl<S: Source> Source for Late<S> {
    fn now(&self) -> Instant {
        self.source.now()
    }

    fn next(&mut self, within: Duration) -> io::Result<Option<InputEv>> {
        loop {
            if let Some(ev) = self.ahead.pop_front() {
                return Ok(Some(ev));
            }
            let Some(ev) = self.source.next(within)? else {
                return Ok(None);
            };
            let begins = match key(&ev) {
                Some((KeyCode::Char(']'), KeyModifiers::ALT)) => "11;",
                Some((KeyCode::Char('P'), mods)) if mods.contains(KeyModifiers::ALT) => ">|",
                _ => return Ok(Some(ev)),
            };
            if !self.until.is_some_and(|until| self.source.now() < until) {
                return Ok(Some(ev));
            }
            if !self.is_answer(begins)? {
                return Ok(Some(ev));
            }
        }
    }
}

fn key(ev: &InputEv) -> Option<(KeyCode, KeyModifiers)> {
    match ev {
        InputEv::Input(Input::Key { code, mods, .. }) => Some((*code, *mods)),
        _ => None,
    }
}

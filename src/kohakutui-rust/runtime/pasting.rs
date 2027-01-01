//! Tells an Enter that was pressed from one that ends a line of a paste.
//!
//! A terminal with bracketed paste sends a paste as one event, and there every Enter is a key.
//! A console without it (Windows, and ssh from an old one) sends the text as keys: an Enter
//! right after text is a line of a paste when more text comes right behind it. The answer is
//! worth a short wait, since such a paste arrives in pieces that may end at any key. Many keys
//! at once are one paste, whatever they write.

use std::collections::VecDeque;
use std::io;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyModifiers};

use super::InputEv;
use crate::widgets::Input;

/// The keys of a paste follow each other within this time; a hand and a held key are slower.
pub(crate) const TOGETHER: Duration = Duration::from_millis(30);

/// This many keys that wait together were pasted: nobody types so many at once.
const PASTED: usize = 8;

/// Where input comes from, with the clock it arrives by.
pub(crate) trait Source {
    fn now(&self) -> Instant;

    /// The next input, waiting at most `within` for it.
    fn next(&mut self, within: Duration) -> io::Result<Option<InputEv>>;
}

/// Reads a `Source` and marks the keys that belong to a paste.
pub(crate) struct Reader<S> {
    pub source: S,
    /// When the input that was read last arrived.
    pub at: Instant,
    /// Read already to see what comes behind an Enter, with the time of arrival.
    ahead: VecDeque<(Instant, InputEv)>,
    /// A paste came as one event: this terminal marks them.
    marked: bool,
    /// The last Enter was a line of a paste that may still go on.
    in_lines: bool,
    /// When the last text arrived, if nothing else was pressed since.
    text_at: Option<Instant>,
}

/// What a key means for the question whether text comes behind an Enter.
enum Kind {
    Text,
    Enter,
    Tab,
    OtherKey,
    NoKey,
}

fn kind(ev: &InputEv) -> Kind {
    let InputEv::Input(Input::Key { code, mods, .. }) = ev else {
        return Kind::NoKey;
    };
    let (ctrl, alt) = (mods.contains(KeyModifiers::CONTROL), mods.contains(KeyModifiers::ALT));
    match code {
        KeyCode::Enter if !alt && !mods.contains(KeyModifiers::SHIFT) => Kind::Enter,
        KeyCode::Tab => Kind::Tab,
        KeyCode::Char(_) if !ctrl || alt => Kind::Text,
        _ => Kind::OtherKey,
    }
}

/// What a key of a paste writes.
fn written(ev: &InputEv) -> Option<char> {
    let InputEv::Input(Input::Key { code, .. }) = ev else {
        return None;
    };
    match (kind(ev), code) {
        (Kind::Text, KeyCode::Char(c)) => Some(*c),
        (Kind::Enter, _) => Some('\n'),
        (Kind::Tab, _) => Some('\t'),
        _ => None,
    }
}

impl<S: Source> Reader<S> {
    pub fn new(source: S) -> Self {
        Reader {
            at: source.now(),
            source,
            ahead: VecDeque::new(),
            marked: false,
            in_lines: false,
            text_at: None,
        }
    }

    /// The next input, waiting at most `within` for it.
    pub fn read(&mut self, within: Duration) -> io::Result<Option<InputEv>> {
        let (at, mut ev) = match self.ahead.pop_front() {
            Some(read) => read,
            None => match self.source.next(within)? {
                Some(ev) => (self.source.now(), ev),
                None => return Ok(None),
            },
        };

        self.at = at;
        if matches!(kind(&ev), Kind::Text) && !self.marked {
            if let Some(text) = self.pasted(&ev)? {
                self.in_lines = text.contains('\n');
                self.text_at = Some(self.source.now());
                return Ok(Some(InputEv::Input(Input::Paste(text))));
            }
        }

        let close = self
            .text_at
            .is_some_and(|t| at.saturating_duration_since(t) < TOGETHER);
        match kind(&ev) {
            Kind::Enter => {
                self.in_lines = close && !self.marked && (self.in_lines || self.text_behind()?);
                self.text_at = self.in_lines.then_some(at);
                if let InputEv::Input(Input::Key { pasted, .. }) = &mut ev {
                    *pasted = self.in_lines;
                }
            }
            Kind::Text | Kind::Tab => {
                self.in_lines &= close;
                self.text_at = Some(at);
            }
            Kind::OtherKey => (self.in_lines, self.text_at) = (false, None),
            Kind::NoKey if matches!(ev, InputEv::Input(Input::Paste(_))) => {
                (self.marked, self.in_lines, self.text_at) = (true, false, None);
            }
            Kind::NoKey => {}
        }
        Ok(Some(ev))
    }

    /// The text of a paste that begins with `first`; `None` when that key is typed. Line ends
    /// with nothing behind them belong to it only when it has more lines.
    fn pasted(&mut self, first: &InputEv) -> io::Result<Option<String>> {
        let mut text = String::from_iter(written(first));
        let (mut keys, mut end) = (0, 0);
        loop {
            while let Some((_, ev)) = self.ahead.get(keys) {
                let Some(c) = written(ev) else { break };
                text.push(c);
                keys += 1;
                if c != '\n' {
                    end = keys;
                }
            }
            if keys < self.ahead.len() {
                break;
            }
            let within = if keys + 1 < PASTED {
                Duration::ZERO
            } else {
                TOGETHER
            };
            match self.source.next(within)? {
                Some(ev) => self.ahead.push_back((self.source.now(), ev)),
                None => break,
            }
        }
        if !text.trim_end_matches('\n').contains('\n') {
            (keys, text) = (end, text.trim_end_matches('\n').to_owned());
        }
        if keys + 1 < PASTED {
            return Ok(None);
        }
        self.ahead.drain(..keys);
        Ok(Some(text))
    }

    /// Whether text comes right behind, after more line ends and tabs at most.
    fn text_behind(&mut self) -> io::Result<bool> {
        let until = self.source.now() + TOGETHER;
        let mut seen = 0;
        loop {
            while let Some((_, ev)) = self.ahead.get(seen) {
                match kind(ev) {
                    Kind::Text => return Ok(true),
                    Kind::OtherKey => return Ok(false),
                    Kind::Enter | Kind::Tab | Kind::NoKey => seen += 1,
                }
            }
            let left = until.saturating_duration_since(self.source.now());
            match self.source.next(left)? {
                Some(ev) => self.ahead.push_back((self.source.now(), ev)),
                None => return Ok(false),
            }
        }
    }
}

/// Injected input: each piece arrives when its keys say, by a clock of its own, so that
/// nothing waits. Whatever is pushed later arrives after a pause.
pub(crate) struct Injected {
    now: Instant,
    last: Instant,
    queue: VecDeque<(Instant, InputEv)>,
}

impl Injected {
    pub fn new() -> Self {
        let now = Instant::now();
        Injected { now, last: now, queue: VecDeque::new() }
    }

    pub fn push(&mut self, evs: Vec<InputEv>) {
        self.last += Duration::from_secs(1);
        for ev in evs {
            let ev = match ev {
                InputEv::Typed { code, mods, gap } => {
                    self.last += gap;
                    InputEv::Input(Input::Key { code, mods, pasted: false })
                }
                other => other,
            };
            self.queue.push_back((self.last, ev));
        }
    }
}

impl Source for Injected {
    fn now(&self) -> Instant {
        self.now
    }

    fn next(&mut self, within: Duration) -> io::Result<Option<InputEv>> {
        let until = self.now + within;
        match self.queue.pop_front() {
            Some((at, ev)) if at <= until => {
                self.now = self.now.max(at);
                Ok(Some(ev))
            }
            Some(later) => {
                self.queue.push_front(later);
                self.now = until;
                Ok(None)
            }
            None => Ok(None),
        }
    }
}

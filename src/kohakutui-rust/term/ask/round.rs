//! One round of questions, heard until all of it is answered or the patience is over.

use std::io;
use std::time::{Duration, Instant};

use super::line::{Heard, Line};
use super::{known, replies, Around, Terminal};

/// How long nothing is drawn: what is drawn before the answers may have the wrong colours, widths
/// and place.
pub const AT_ONCE: Duration = Duration::from_millis(100);
/// How long a terminal may take, also one at the far end of ssh.
pub const PATIENCE: Duration = Duration::from_millis(2000);
/// What came of a key is followed by its rest within this time.
const REST: Duration = Duration::from_millis(50);

/// A round that is under way.
pub struct Round<L> {
    line: L,
    around: Around,
    begun: Instant,
    /// The beginning of something whose end has not come, and when that came.
    tail: Vec<u8>,
    tail_at: Instant,
    said: replies::Said,
}

impl<L: Line> Round<L> {
    /// Asks the terminal behind `line`, which is in raw mode.
    pub fn begin(mut line: L, around: Around) -> io::Result<Self> {
        // a console that cannot say it is asked the rest all the same
        let cursor = line.place().unwrap_or_default();
        let said = replies::Said { cursor, ..Default::default() };
        line.say(around.questions().as_bytes())?;
        let now = Instant::now();
        Ok(Round { line, around, begun: now, tail: Vec::new(), tail_at: now, said })
    }

    /// Waits for the whole of it until `within` after its begin, then shares the line.
    pub fn wait(&mut self, within: Duration) -> io::Result<()> {
        let until = self.begun + within;
        while !self.is_whole() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            self.hear(left)?;
        }
        self.line.share()
    }

    /// Listens for a moment, at most `within`. Whether a key stands in front that whoever reads
    /// the keys has to take.
    pub fn hear(&mut self, within: Duration) -> io::Result<bool> {
        let end = self.tail_at + REST;
        let broken = !self.tail.is_empty() && !replies::is_awaited(&self.tail);
        let within = match broken {
            true => within.min(end.saturating_duration_since(Instant::now())),
            false => within,
        };
        match self.line.hear(within)? {
            Heard::Bytes(more) => {
                self.tail.extend(more);
                self.tail_at = Instant::now();
                self.said.read(&mut self.tail, false);
            }
            Heard::Nothing if broken && Instant::now() >= end => {
                self.said.read(&mut self.tail, true);
            }
            Heard::Nothing => {}
            Heard::Other => return Ok(true),
        }
        Ok(false)
    }

    /// Whether every answer is there. GNU screen ends the round by itself, before the terminal
    /// around it named its colour.
    pub fn is_whole(&self) -> bool {
        if self.around.is_short() {
            return !self.said.cursor.is_empty() || self.around.questions().is_empty();
        }
        let screen = self.around.screen && self.said.background.is_none();
        self.said.attributes.is_some() && !screen
    }

    /// Whether nothing is waited for any more.
    pub fn is_over(&self) -> bool {
        self.is_whole() || self.begun.elapsed() >= PATIENCE
    }

    pub fn begun(&self) -> Instant {
        self.begun
    }

    /// The column and row the cursor was at when the round began.
    pub fn cursor(&self) -> Option<(u16, u16)> {
        self.said.cursor.first().copied()
    }

    /// What the terminal says of itself, as far as it is known.
    pub fn terminal(&self) -> Terminal {
        known(&self.said, &self.around)
    }

    /// Takes what the user typed meanwhile, in whole sequences.
    pub fn typed(&mut self) -> Vec<u8> {
        if self.is_over() {
            self.said.read(&mut self.tail, true);
        }
        std::mem::take(&mut self.said.rest)
    }
}

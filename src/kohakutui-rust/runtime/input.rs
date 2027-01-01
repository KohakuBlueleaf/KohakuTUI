//! The input thread: reads terminal events and forwards keys, pastes, resizes, clicks and wheel
//! steps.

use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver};
use crossterm::event::{
    self, Event as TermEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton,
    MouseEventKind,
};
use crossterm::terminal;

use super::bytes::Bytes;
use super::late::Late;
use super::meta::Meta;
use super::pasting::{Reader, Source};
#[cfg(windows)]
use super::waiting::{Came, Waiting};
use super::InputEv;
use crate::term::{Answers, Round, Tty};
use crate::widgets::Input;

/// The shortest time that is waited; crossterm looks at what it has read only while there is time.
const MOMENT: Duration = Duration::from_millis(1);

/// The terminal, as crossterm reads it, and before that the round of questions it still answers.
struct Terminal {
    /// Keys that are there already.
    ahead: VecDeque<InputEv>,
    round: Option<Round<Tty>>,
    /// Reads the keys that come in the round.
    bytes: Bytes,
    size: (u16, u16),
    #[cfg(windows)]
    waiting: Waiting,
}

impl Terminal {
    /// `round`: what was typed in it comes first; one that is not over is listened to.
    fn new(round: Option<Round<Tty>>, size: (u16, u16)) -> Self {
        let mut made = Terminal {
            ahead: VecDeque::new(),
            round,
            bytes: Bytes::default(),
            size,
            #[cfg(windows)]
            waiting: Waiting::new(),
        };
        made.take_typed();
        made.round = made.round.filter(|round| !round.is_whole());
        made
    }

    fn take_typed(&mut self) {
        if let Some(round) = &mut self.round {
            self.bytes.read(&round.typed(), &mut self.ahead);
        }
    }

    /// Listens for answers, at most `within`: keys and, at the end, the answers go to `ahead`.
    fn listen(&mut self, within: Duration) -> io::Result<()> {
        let Some(round) = &mut self.round else {
            return Ok(());
        };
        let came = round.hear(within);
        if matches!(came, Ok(true)) && event::poll(MOMENT)? {
            self.ahead.extend(known(event::read()?));
        }
        let over = came.is_err() || round.is_over();
        let answers = Answers { terminal: round.terminal(), cursor: round.cursor() };
        self.take_typed();
        self.look_at_size();
        if over {
            self.round = None;
            self.ahead.push_back(InputEv::Answers(Box::new(answers)));
            // crossterm reports sizes from its first look on
            event::poll(Duration::ZERO)?;
            self.look_at_size();
        }
        Ok(())
    }

    /// Reports another size than the last one: nobody else does while the terminal is asked.
    fn look_at_size(&mut self) {
        let size = terminal::size().unwrap_or(self.size);
        if cfg!(unix) && size != self.size {
            self.size = size;
            self.ahead.push_back(InputEv::Resize(size.0, size.1));
        }
    }
}

impl Source for Terminal {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn next(&mut self, within: Duration) -> io::Result<Option<InputEv>> {
        let until = Instant::now() + within;
        loop {
            // what comes in one piece may take a moment to be there whole
            let left = until.saturating_duration_since(Instant::now()).max(MOMENT);
            if let Some(ev) = self.ahead.pop_front() {
                return Ok(Some(ev));
            }
            if self.round.is_some() {
                self.listen(left)?;
                if self.ahead.is_empty() && Instant::now() >= until {
                    return Ok(None);
                }
                continue;
            }
            #[cfg(windows)]
            let left = {
                match self.waiting.look(left, &mut self.ahead) {
                    Came::Text => continue,
                    Came::Nothing => return Ok(None),
                    // only what stands in front: the text behind it is read above
                    Came::Other => MOMENT,
                }
            };
            // what nothing is done with, such as the release of a key, hides nothing behind it
            if event::poll(left)? {
                if let Some(ev) = known(event::read()?) {
                    return Ok(Some(ev));
                }
            } else if Instant::now() >= until {
                return Ok(None);
            }
        }
    }
}

/// The input an event stands for; none for those nothing is done with.
fn known(ev: TermEvent) -> Option<InputEv> {
    Some(match ev {
        // Windows reports releases too; only presses and repeats are input
        TermEvent::Key(k) if k.kind != KeyEventKind::Release && !for_the_system(&k) => {
            InputEv::Input(Input::Key { code: k.code, mods: k.modifiers, pasted: false })
        }
        TermEvent::Paste(s) => InputEv::Input(Input::Paste(s)),
        TermEvent::FocusGained => InputEv::Focus(true),
        TermEvent::FocusLost => InputEv::Focus(false),
        TermEvent::Resize(c, r) => InputEv::Resize(c, r),
        TermEvent::Mouse(me)
            if matches!(
                me.kind,
                MouseEventKind::Down(MouseButton::Left)
                    | MouseEventKind::Down(MouseButton::Middle)
                    | MouseEventKind::ScrollUp
                    | MouseEventKind::ScrollDown
                    | MouseEventKind::Moved
                    | MouseEventKind::Drag(MouseButton::Left)
                    | MouseEventKind::Up(MouseButton::Left)
            ) =>
        {
            InputEv::Mouse { kind: me.kind, col: me.column, row: me.row }
        }
        _ => return None,
    })
}

/// A character with cmd or the Windows key, which a terminal that tells keys apart sends as well:
/// it writes nothing.
fn for_the_system(key: &KeyEvent) -> bool {
    let theirs = KeyModifiers::SUPER | KeyModifiers::HYPER | KeyModifiers::META;
    matches!(key.code, KeyCode::Char(_)) && key.modifiers.intersects(theirs)
}

/// Starts reading; the thread stops within one poll interval after `stop` is set.
/// While `paused` is set it reads nothing, so another program (an editor) gets the keys. What
/// came in `round` is read first; `size` is the one the app began with.
pub(crate) fn spawn(
    round: Option<Round<Tty>>,
    size: (u16, u16),
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
) -> (Receiver<(Instant, InputEv)>, Option<JoinHandle<()>>) {
    let (tx, rx) = unbounded();
    let handle = thread::Builder::new()
        .name("kohakutui-input".into())
        .spawn(move || {
            let late = round.as_ref().is_some_and(|round| !round.is_whole());
            let mut reader = Reader::new(Meta::new(Late::new(Terminal::new(round, size), late)));
            while !stop.load(Ordering::SeqCst) {
                if paused.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(30));
                    continue;
                }
                let msg = match reader.read(Duration::from_millis(50)) {
                    Ok(Some(ev)) => ev,
                    Ok(None) => continue,
                    Err(_) => break,
                };
                if tx.send((reader.at, msg)).is_err() {
                    break;
                }
            }
        })
        .ok();
    (rx, handle)
}

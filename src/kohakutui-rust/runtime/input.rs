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

use super::late::Late;
use super::meta::Meta;
use super::pasting::{Reader, Source};
#[cfg(windows)]
use super::waiting::{Came, Waiting};
use super::InputEv;
use crate::widgets::Input;

/// The shortest time that is waited; crossterm looks at what it has read only while there is time.
const MOMENT: Duration = Duration::from_millis(1);

/// The terminal, as crossterm reads it.
struct Terminal {
    /// Text keys that are there already.
    ahead: VecDeque<InputEv>,
    #[cfg(windows)]
    waiting: Waiting,
}

impl Terminal {
    /// `typed`: what came before anybody read keys.
    fn new(typed: &str) -> Self {
        let key = |c| {
            InputEv::Input(Input::Key {
                code: if c == '\n' {
                    KeyCode::Enter
                } else {
                    KeyCode::Char(c)
                },
                mods: KeyModifiers::NONE,
                pasted: false,
            })
        };
        Terminal {
            ahead: typed.chars().map(key).collect(),
            #[cfg(windows)]
            waiting: Waiting::new(),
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
/// While `paused` is set it reads nothing, so another program (an editor) gets the keys. `typed`
/// came before, and with `late` answers of the terminal may be among the keys.
pub(crate) fn spawn(
    typed: String,
    late: bool,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
) -> (Receiver<InputEv>, Option<JoinHandle<()>>) {
    let (tx, rx) = unbounded();
    let handle = thread::Builder::new()
        .name("kohakutui-input".into())
        .spawn(move || {
            let mut reader = Reader::new(Meta::new(Late::new(Terminal::new(&typed), late)));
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
                if tx.send(msg).is_err() {
                    break;
                }
            }
        })
        .ok();
    (rx, handle)
}

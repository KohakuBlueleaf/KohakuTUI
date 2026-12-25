//! The input thread: reads terminal events and forwards keys, pastes, resizes, clicks and wheel
//! steps.

#[cfg(windows)]
use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver};
use crossterm::event::{self, Event as TermEvent, KeyEventKind, MouseButton, MouseEventKind};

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
    /// Text keys that were taken out at once.
    #[cfg(windows)]
    ahead: VecDeque<InputEv>,
    #[cfg(windows)]
    waiting: Waiting,
}

impl Terminal {
    fn new() -> Self {
        Terminal {
            #[cfg(windows)]
            ahead: VecDeque::new(),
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
            #[cfg(windows)]
            let left = {
                if let Some(ev) = self.ahead.pop_front() {
                    return Ok(Some(ev));
                }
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
        TermEvent::Key(k) if k.kind != KeyEventKind::Release => {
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

/// Starts reading; the thread stops within one poll interval after `stop` is set.
/// While `paused` is set it reads nothing, so another program (an editor) gets the keys.
pub(crate) fn spawn(
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
) -> (Receiver<InputEv>, Option<JoinHandle<()>>) {
    let (tx, rx) = unbounded();
    let handle = thread::Builder::new()
        .name("kohakutui-input".into())
        .spawn(move || {
            let mut reader = Reader::new(Meta::new(Terminal::new()));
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

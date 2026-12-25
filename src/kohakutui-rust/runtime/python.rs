//! pyo3 bindings: `kohakutui._rs._Session`, wrapped by `kohakutui.App` (design §8).
//!
//! The class is frozen and keeps its session behind a lock it never holds while waiting, so a
//! `poll` blocked on the pump thread never conflicts with `stop` on the main thread.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

use super::{Config, InputEv, Interrupt, RuntimeError, Session};
use crate::proto::python::{to_py, to_value};
use crate::proto::{Event, Mode};
use crate::term::{reset_terminal, Answers, Backend, Keyboard, Pictures, Terminal, TestScreen};
use crate::text::theme::rgb;
use crate::view::{sequence, Chord, Now, When, OWN};
use crate::widgets::Input;

impl From<RuntimeError> for PyErr {
    fn from(e: RuntimeError) -> PyErr {
        PyRuntimeError::new_err(e.to_string())
    }
}

/// Whether the terminal of this process shows real pictures: nobody knows before it answered.
static PICTURES: AtomicU8 = AtomicU8::new(UNKNOWN);
const UNKNOWN: u8 = 0;
const BLOCKS: u8 = 1;
const SHOWS: u8 = 2;

fn know_pictures(session: &Session) {
    let shows = session.terminal().pictures.is_some();
    PICTURES.store(if shows { SHOWS } else { BLOCKS }, Ordering::SeqCst);
}

/// What a test says its terminal can do.
fn told(said: &Bound<'_, PyDict>) -> PyResult<Terminal> {
    let mut out = Terminal::default();
    for (key, value) in said {
        let key: String = key.extract()?;
        match key.as_str() {
            "name" => out.name = value.extract()?,
            "background" => {
                let text: String = value.extract()?;
                let known = rgb(&text)
                    .ok_or_else(|| PyValueError::new_err(format!("no colour {text:?}")))?;
                out.background = Some(known);
            }
            "keyboard" => {
                out.keyboard = value.extract::<bool>()?.then_some(Keyboard::Kitty);
            }
            "pictures" => {
                let name: Option<String> = value.extract()?;
                out.pictures = name.as_deref().and_then(Pictures::parse);
            }
            "cell" => out.cell = value.extract()?,
            "wide_lines" => out.wide_lines = value.extract()?,
            other => return Err(PyValueError::new_err(format!("a terminal says no {other:?}"))),
        }
    }
    Ok(out)
}

/// One engine: start it, send it op dicts, poll its event dicts, stop it.
#[pyclass(module = "kohakutui._rs", name = "_Session", frozen)]
pub struct PySession {
    cfg: Mutex<Option<Config>>,
    session: Mutex<Option<Arc<Session>>>,
    screen: Option<TestScreen>,
    /// What the terminal said, also after the session ended.
    terminal: Mutex<Option<Terminal>>,
}

impl PySession {
    fn running(&self) -> PyResult<Arc<Session>> {
        self.session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| PyRuntimeError::new_err("the UI is not running"))
    }

    fn learn(&self, session: &Session) {
        let mut known = self.terminal.lock().unwrap_or_else(|e| e.into_inner());
        *known = Some(session.terminal());
    }

    fn test_screen(&self) -> PyResult<&TestScreen> {
        self.screen
            .as_ref()
            .ok_or_else(|| PyRuntimeError::new_err("only a backend=\"test\" session has a screen"))
    }
}

#[pymethods]
impl PySession {
    #[new]
    #[pyo3(signature = (backend="auto", mode="inline", size=None, interrupt="event", max_fps=60, links="auto", answer_key="f2", report_keys=false, backlog=None, backlog_note=None, pictures="auto", terminal=None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        backend: &str,
        mode: &str,
        size: Option<(u16, u16)>,
        interrupt: &str,
        max_fps: u32,
        links: &str,
        answer_key: &str,
        report_keys: bool,
        backlog: Option<usize>,
        backlog_note: Option<String>,
        pictures: &str,
        terminal: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Self> {
        let pictures = match pictures {
            "auto" => None,
            "blocks" => Some(None),
            name => match Pictures::parse(name) {
                Some(way) => Some(Some(way)),
                None => return Err(PyValueError::new_err(format!("unknown pictures {name:?}"))),
            },
        };
        if terminal.is_some() && backend != "test" {
            return Err(PyValueError::new_err(
                "only a backend=\"test\" session is told `terminal`",
            ));
        }
        let told = terminal.map(told).transpose()?;
        if Chord::parse(answer_key).is_none() {
            return Err(PyValueError::new_err(format!("unknown key {answer_key:?}")));
        }
        let links = match links {
            "auto" | "osc8" => true,
            "text" => false,
            other => return Err(PyValueError::new_err(format!("unknown links {other:?}"))),
        };
        let screen = (backend == "test").then(|| {
            let (cols, rows) = size.unwrap_or((80, 24));
            TestScreen::new(cols, rows)
        });
        let backend = match (backend, &screen) {
            ("auto", _) => Backend::Auto,
            ("tty", _) => Backend::Tty,
            ("plain", _) => Backend::Plain,
            ("test", Some(s)) => Backend::Test(s.clone()),
            (other, _) => return Err(PyValueError::new_err(format!("unknown backend {other:?}"))),
        };
        let mode = Mode::parse(mode).map_err(|e| PyValueError::new_err(e.to_string()))?;
        let interrupt = match interrupt {
            "event" | "raise" => Interrupt::Event,
            "signal" => Interrupt::Signal,
            "exit" => Interrupt::Exit,
            other => return Err(PyValueError::new_err(format!("unknown interrupt {other:?}"))),
        };
        let defaults = Config::default();
        let cfg = Config {
            backend,
            mode,
            interrupt,
            max_fps,
            links,
            answer_key: answer_key.to_owned(),
            report_keys,
            backlog,
            backlog_note: backlog_note.unwrap_or(defaults.backlog_note),
            pictures,
            told,
        };
        Ok(PySession {
            cfg: Mutex::new(Some(cfg)),
            session: Mutex::new(None),
            screen,
            terminal: Mutex::new(None),
        })
    }

    /// Opens the terminal and starts the engine thread. A session starts once.
    fn start(&self, py: Python<'_>) -> PyResult<()> {
        let cfg = self
            .cfg
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .ok_or_else(|| PyRuntimeError::new_err("the session was already started"))?;
        let session = py.detach(move || Session::start(cfg))?;
        PICTURES.store(UNKNOWN, Ordering::SeqCst);
        self.learn(&session);
        if !session.began_asking() {
            know_pictures(&session);
        }
        *self.session.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(session));
        Ok(())
    }

    /// What the terminal said of itself so far: `name`, `background`
    /// (`#rrggbb` or None), `light`, `keyboard` (keys such as shift+enter are told apart),
    /// `pictures` (`kitty`, `iterm2`, `sixel` or None), `cell` (its width and height in pixels
    /// or None) and `wide_lines`.
    fn terminal(&self, py: Python<'_>) -> PyResult<Py<PyDict>> {
        let known = self.terminal.lock().unwrap_or_else(|e| e.into_inner());
        let t = known
            .as_ref()
            .ok_or_else(|| PyRuntimeError::new_err("the UI was not started"))?;
        let out = PyDict::new(py);
        out.set_item("name", &t.name)?;
        let hex = |(r, g, b)| format!("#{r:02x}{g:02x}{b:02x}");
        out.set_item("background", t.background.map(hex))?;
        out.set_item("light", t.light())?;
        out.set_item("keyboard", t.keyboard.is_some())?;
        out.set_item("pictures", t.pictures.map(Pictures::name))?;
        out.set_item("cell", t.cell)?;
        out.set_item("wide_lines", t.wide_lines)?;
        Ok(out.unbind())
    }

    /// Sends op dicts; each is decoded on the engine thread, a bad one becomes an error event.
    fn apply(&self, ops: &Bound<'_, PyList>) -> PyResult<()> {
        let values = ops
            .iter()
            .map(|o| to_value(&o))
            .collect::<PyResult<Vec<_>>>()?;
        self.running()?.apply(values)?;
        Ok(())
    }

    /// Waits for event dicts (None: forever), without holding the GIL.
    #[pyo3(signature = (timeout=None, max=256))]
    fn poll(&self, py: Python<'_>, timeout: Option<f64>, max: usize) -> PyResult<Vec<Py<PyAny>>> {
        let session = self.running()?;
        let timeout = timeout.map(|t| Duration::from_secs_f64(t.max(0.0)));
        let events = py.detach(|| session.poll(timeout, max));
        if events.contains(&Event::Terminal) {
            self.learn(&session);
            know_pictures(&session);
        }
        events.iter().map(|e| to_py(py, &e.to_value())).collect()
    }

    /// Makes a blocked `poll` return an empty list now.
    fn wake(&self) {
        if let Ok(s) = self.running() {
            s.wake();
        }
    }

    /// Waits until every op sent so far is applied and drawn; False on timeout.
    #[pyo3(signature = (timeout=2.0))]
    fn sync(&self, py: Python<'_>, timeout: f64) -> PyResult<bool> {
        let session = self.running()?;
        let timeout = Duration::from_secs_f64(timeout.max(0.0));
        Ok(py.detach(move || session.sync(timeout)))
    }

    /// Flushes the transcript, restores the terminal and ends the engine. Idempotent.
    fn stop(&self, py: Python<'_>) {
        let session = self
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(s) = session {
            py.detach(move || s.stop());
        }
    }

    #[getter(running)]
    fn is_running(&self) -> bool {
        self.running().is_ok_and(|s| s.is_running())
    }

    /// The test terminal's visible rows.
    fn screen(&self) -> PyResult<Vec<String>> {
        Ok(self.test_screen()?.screen())
    }

    /// The test terminal's visible rows as style runs: per row a list of
    /// `(text, fg, bg, flags)`, colours None (default), an index string or `#rrggbb`, flags a
    /// set of "bold", "dim", "italic", "underline", "inverse".
    #[allow(clippy::type_complexity)]
    fn screen_cells(
        &self,
    ) -> PyResult<Vec<Vec<(String, Option<String>, Option<String>, Vec<&'static str>)>>> {
        let rows = self.test_screen()?.cells();
        Ok(rows
            .into_iter()
            .map(|runs| {
                runs.into_iter()
                    .map(|run| {
                        let s = run.style;
                        let flags = [
                            (s.bold, "bold"),
                            (s.dim, "dim"),
                            (s.italic, "italic"),
                            (s.underline, "underline"),
                            (s.inverse, "inverse"),
                        ]
                        .into_iter()
                        .filter_map(|(on, name)| on.then_some(name))
                        .collect();
                        (run.text, s.fg, s.bg, flags)
                    })
                    .collect()
            })
            .collect())
    }

    /// The test terminal's scrollback followed by its visible rows.
    fn history(&self) -> PyResult<Vec<String>> {
        Ok(self.test_screen()?.history())
    }

    /// The test terminal's cursor as (row, col), or None while hidden.
    fn cursor(&self) -> PyResult<Option<(u16, u16)>> {
        let s = self.test_screen()?;
        Ok(s.cursor_visible().then(|| s.cursor()))
    }

    /// Feeds synthetic input to a test session: `{"text": s}` types at human pace,
    /// `{"burst": s}` all at once, `{"key": "ctrl+t"}`, `{"paste": s}`, `{"resize": [c, r]}`,
    /// `{"click": [col, row]}`, `{"scroll": n}` (wheel steps, positive is up).
    fn inject(&self, events: &Bound<'_, PyList>) -> PyResult<()> {
        self.test_screen()?;
        let mut out = Vec::new();
        for ev in events.iter() {
            let ev = ev
                .cast::<PyDict>()
                .map_err(|_| PyValueError::new_err("inject takes dicts"))?;
            out.extend(parse_inject(ev)?);
        }
        self.running()?.inject(out)?;
        Ok(())
    }
}

fn typed(text: &str, gap: Duration) -> Vec<InputEv> {
    text.chars()
        .map(|c| InputEv::Typed {
            code: if c == '\n' {
                KeyCode::Enter
            } else {
                KeyCode::Char(c)
            },
            mods: KeyModifiers::NONE,
            gap,
        })
        .collect()
}

fn parse_inject(ev: &Bound<'_, PyDict>) -> PyResult<Vec<InputEv>> {
    if let Some(t) = ev.get_item("text")? {
        return Ok(typed(&t.extract::<String>()?, Duration::from_millis(60)));
    }
    if let Some(t) = ev.get_item("burst")? {
        return Ok(typed(&t.extract::<String>()?, Duration::ZERO));
    }
    if let Some(t) = ev.get_item("paste")? {
        return Ok(vec![InputEv::Input(Input::Paste(t.extract()?))]);
    }
    if let Some(t) = ev.get_item("told")? {
        let terminal = told(&t.extract()?)?;
        return Ok(vec![InputEv::Answers(Box::new(Answers {
            terminal,
            cursor: None,
        }))]);
    }
    if let Some(r) = ev.get_item("resize")? {
        let (cols, rows): (u16, u16) = r.extract()?;
        return Ok(vec![InputEv::Resize(cols, rows)]);
    }
    if let Some(c) = ev.get_item("click")? {
        let (col, row): (u16, u16) = c.extract()?;
        // a whole click: press then release where it was pressed (a press alone acts on nothing)
        let down = MouseEventKind::Down(MouseButton::Left);
        let up = MouseEventKind::Up(MouseButton::Left);
        return Ok(vec![
            InputEv::Mouse { kind: down, col, row },
            InputEv::Mouse { kind: up, col, row },
        ]);
    }
    if let Some(d) = ev.get_item("drag")? {
        // press at `from`, move to `to` on the same row, then to the row it ends on, release
        let (from, row, to, end) = match d.extract::<(u16, u16, u16, u16)>() {
            Ok(d) => d,
            Err(_) => {
                let (from, row, to): (u16, u16, u16) = d.extract()?;
                (from, row, to, row)
            }
        };
        let mut out =
            vec![InputEv::Mouse { kind: MouseEventKind::Down(MouseButton::Left), col: from, row }];
        let step: i32 = if to >= from { 1 } else { -1 };
        let mut col = i32::from(from);
        while col != i32::from(to) {
            col += step;
            out.push(InputEv::Mouse {
                kind: MouseEventKind::Drag(MouseButton::Left),
                col: col as u16,
                row,
            });
        }
        if end != row {
            let kind = MouseEventKind::Drag(MouseButton::Left);
            out.push(InputEv::Mouse { kind, col: to, row: end });
        }
        let kind = MouseEventKind::Up(MouseButton::Left);
        out.push(InputEv::Mouse { kind, col: to, row: end });
        return Ok(out);
    }
    if let Some(c) = ev.get_item("middle")? {
        let (col, row): (u16, u16) = c.extract()?;
        let kind = MouseEventKind::Down(MouseButton::Middle);
        return Ok(vec![InputEv::Mouse { kind, col, row }]);
    }
    if let Some(n) = ev.get_item("scroll")? {
        let n: i32 = n.extract()?;
        let kind = if n > 0 {
            MouseEventKind::ScrollUp
        } else {
            MouseEventKind::ScrollDown
        };
        let steps = n.unsigned_abs() as usize;
        // where the pointer is: {"scroll": n, "at": [col, row]}, else the top-left cell
        let (col, row): (u16, u16) = match ev.get_item("at")? {
            Some(at) => at.extract()?,
            None => (0, 0),
        };
        return Ok(vec![InputEv::Mouse { kind, col, row }; steps]);
    }
    if let Some(k) = ev.get_item("key")? {
        let name: String = k.extract()?;
        let chord = Chord::parse(&name)
            .ok_or_else(|| PyValueError::new_err(format!("unknown key {name:?}")))?;
        let (code, mods) = chord.parts();
        return Ok(vec![InputEv::Typed { code, mods, gap: Duration::from_millis(60) }]);
    }
    Err(PyValueError::new_err(
        "inject event needs text, burst, paste, resize, key, click or scroll",
    ))
}

/// Restores a terminal left in raw mode or on the alternate screen.
#[pyfunction(name = "reset_terminal")]
fn py_reset_terminal() {
    reset_terminal();
}

/// Whether the terminal shows real pictures; None before a session started.
#[pyfunction(name = "shows_pictures")]
fn py_shows_pictures() -> Option<bool> {
    match PICTURES.load(Ordering::SeqCst) {
        UNKNOWN => None,
        shows => Some(shows == SHOWS),
    }
}

/// Raises a ValueError unless `keys` is a key, or several one after another ("esc esc").
#[pyfunction(name = "check_keys")]
fn py_check_keys(keys: &str) -> PyResult<()> {
    sequence(keys)
        .map(|_| ())
        .map_err(|e| PyValueError::new_err(format!("{keys:?}: {e}")))
}

/// The flags a condition names; a ValueError when it cannot be read.
#[pyfunction(name = "check_when")]
fn py_check_when(when: &str) -> PyResult<Vec<String>> {
    let read = When::parse(when);
    let read = read.map_err(|e| PyValueError::new_err(format!("{when:?}: {e}")))?;
    Ok(read.flags().into_iter().map(str::to_owned).collect())
}

/// The flags the engine sets itself.
#[pyfunction(name = "engine_flags")]
fn py_engine_flags() -> Vec<&'static str> {
    Now::default().flags().map(|(name, _)| name).to_vec()
}

/// The commands the engine has itself: (name, key, title).
#[pyfunction(name = "engine_commands")]
fn py_engine_commands() -> Vec<(&'static str, &'static str, &'static str)> {
    let there = OWN.iter().filter(|o| o.exists());
    there.map(|o| (o.name(), o.key(), o.title())).collect()
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PySession>()?;
    m.add_function(wrap_pyfunction!(py_reset_terminal, m)?)?;
    m.add_function(wrap_pyfunction!(py_shows_pictures, m)?)?;
    m.add_function(wrap_pyfunction!(py_check_keys, m)?)?;
    m.add_function(wrap_pyfunction!(py_check_when, m)?)?;
    m.add_function(wrap_pyfunction!(py_engine_flags, m)?)?;
    m.add_function(wrap_pyfunction!(py_engine_commands, m)?)?;
    Ok(())
}

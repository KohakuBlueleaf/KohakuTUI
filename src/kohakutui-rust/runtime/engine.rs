//! The engine thread: applies ops, routes input, flushes scrollback and draws coalesced frames.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{never, select, unbounded, Receiver, Sender};
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::buffer::Buffer;

use super::pasting::{Injected, Reader};
use super::{input, Config, Inbound, InputEv, Interrupt, Outbound};
use crate::model::{Model, OVERLAYS, TRANSCRIPT};
use crate::proto::value::get;
use crate::proto::{CopyTo, Event, Mode, Op, Value};
use crate::term::{install_panic_hook, Answers, Backend, Clipboard, Keyboard, Term, Terminal};
use crate::text::clip;
use crate::text::words::fill;
use crate::view::{self, Backlog, Chord, Command, Layouts, Outcome, Own, Toast, ViewState};
use crate::widgets::{Ctx, Input};

/// How often animated components (spinners, elapsed time) redraw.
const TICK: Duration = Duration::from_millis(80);
/// How often a drag held at an edge scrolls the text under it.
const EDGE: Duration = Duration::from_millis(50);
/// How long after it was asked a terminal is still waited for before another program gets it: its
/// answers would be typed there.
const ANSWER_GRACE: Duration = Duration::from_millis(500);
/// How long the end of the app waits for a copy still going on.
const COPY_GRACE: Duration = Duration::from_secs(6);
/// Presses this close together count as one ctrl+c sequence.
const INTERRUPT_WINDOW: Duration = Duration::from_secs(1);
/// After the third ctrl+c, how long the app gets to stop before the engine exits the process.
const HARD_EXIT_GRACE: Duration = Duration::from_secs(3);

/// Runs the engine until `Stop` or until every sender is gone; reports startup on `opened`.
pub(crate) fn run(
    cfg: Config,
    rx: Receiver<Inbound>,
    tx: Sender<Outbound>,
    opened: Sender<Result<bool, String>>,
    terminal: Arc<Mutex<Terminal>>,
) {
    let mut term = match Term::open(&cfg.backend) {
        Ok(t) => t,
        Err(e) => {
            let _ = opened.send(Err(e.to_string()));
            return;
        }
    };
    install_panic_hook();
    term.told(&cfg.told.clone().unwrap_or_default(), cfg.pictures);
    let silent = matches!(cfg.backend, Backend::Test(_)) && cfg.told.is_none();

    let stop = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));
    let (input_rx, input_thread) = if term.is_tty() {
        input::spawn(term.round(), term.size(), stop.clone(), paused.clone())
    } else {
        (never(), None)
    };

    *terminal.lock().unwrap_or_else(|e| e.into_inner()) = term.terminal().clone();
    let _ = opened.send(Ok(silent || term.asking().is_some()));
    let mut eng = Engine::new(cfg, term, tx.clone());
    eng.paused = paused;
    eng.terminal = terminal;
    eng.input_rx = input_rx;

    // a panic still restores the terminal (Term's Drop) and still ends with Stopped
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        eng.start();
        eng.run(&rx);
        eng.shutdown();
    }));
    drop(eng);

    stop.store(true, Ordering::SeqCst);
    if let Some(t) = input_thread {
        let _ = t.join();
    }
    if outcome.is_err() {
        let message = "the UI engine crashed; the terminal was restored".to_owned();
        let _ = tx.send(Outbound::Event(Event::Error { id: None, message }));
    }
    let _ = tx.send(Outbound::Event(Event::Stopped));
}

/// A copy that ended: where the text went (None: the terminal is still to be asked), and
/// whether the user selected it.
struct Copied {
    text: String,
    to: Option<CopyTo>,
    selected: bool,
}

struct Engine {
    cfg: Config,
    term: Term,
    /// What the session is told of the terminal.
    terminal: Arc<Mutex<Terminal>>,
    /// What the user did, with the time it arrived.
    input_rx: Receiver<(Instant, InputEv)>,
    /// The theme that follows the background of the terminal, while it is that one.
    follows: Option<Op>,
    model: Model,
    vs: ViewState,
    tx: Sender<Outbound>,
    epoch: Instant,
    frame: Duration,
    dirty: bool,
    next_draw: Instant,
    next_tick: Instant,
    next_edge: Instant,
    syncs: Vec<Sender<()>>,
    /// The node keys go to, as last reported.
    keys_at: Option<u64>,
    interrupts: u8,
    last_interrupt: Option<Instant>,
    /// Full screen was entered with ctrl+o from inline: the next ctrl+o goes back.
    expand_return: bool,
    hard_exit_at: Option<Instant>,
    /// Injected input, which is read as the terminal's is.
    injected: Reader<Injected>,
    /// Inline: lines for scrollback that belong to no node (a document switch's divider).
    notes: Vec<String>,
    /// The next inline flush is a catch-up (the transcript is shown inline again), so
    /// `Config::backlog` bounds it.
    catching_up: bool,
    /// Shared with the input thread: set while the terminal is suspended for another program.
    paused: Arc<AtomicBool>,
    /// Suspended: Some(whether full screen was on). Nothing is drawn meanwhile.
    suspended: Option<bool>,
    /// Where a tree's cursor came to since the last frame, reported when that is drawn (or
    /// before whatever the user does next).
    cursor: Option<Event>,
    clipboard: Clipboard,
    /// Copies under way on threads of their own, and where they report.
    copying: usize,
    copied_tx: Sender<Copied>,
    copied_rx: Receiver<Copied>,
}

impl Engine {
    fn new(cfg: Config, term: Term, tx: Sender<Outbound>) -> Engine {
        let now = Instant::now();
        let fps = cfg.max_fps.clamp(1, 240);
        let mut vs = ViewState::new(Mode::Inline);
        let (copied_tx, copied_rx) = unbounded();
        vs.answer_key = Chord::parse(&cfg.answer_key).map(|c| (c, cfg.answer_key.clone()));
        Engine {
            vs,
            frame: Duration::from_secs(1) / fps,
            cfg,
            term,
            terminal: Arc::default(),
            input_rx: never(),
            follows: None,
            model: Model::new(),
            notes: Vec::new(),
            catching_up: false,
            paused: Arc::new(AtomicBool::new(false)),
            suspended: None,
            cursor: None,
            clipboard: Clipboard::detect(),
            copying: 0,
            copied_tx,
            copied_rx,
            tx,
            epoch: now,
            dirty: true,
            next_draw: now,
            next_tick: now + TICK,
            next_edge: now,
            syncs: Vec::new(),
            keys_at: None,
            interrupts: 0,
            last_interrupt: None,
            expand_return: false,
            hard_exit_at: None,
            injected: Reader::new(Injected::new()),
        }
    }

    fn emit(&self, ev: Event) {
        let _ = self.tx.send(Outbound::Event(ev));
    }

    /// Raises what the user did, a cursor on the move only once per frame.
    fn raise(&mut self, events: Vec<Event>) {
        for ev in events {
            let moving = match &ev {
                Event::Change { id, value } if get(value, "cursor").is_some() => Some(*id),
                _ => None,
            };
            let same =
                matches!(&self.cursor, Some(Event::Change { id, .. }) if Some(*id) == moving);
            if !same {
                self.raise_cursor();
            }
            match moving {
                Some(_) => self.cursor = Some(ev),
                None => self.emit(ev),
            }
        }
    }

    fn raise_cursor(&mut self) {
        if let Some(ev) = self.cursor.take() {
            self.emit(ev);
        }
    }

    /// Reports where keys go, when that is another node than last time.
    fn report_keys(&mut self) {
        if !self.cfg.report_keys {
            return;
        }
        let id = view::input_target(&self.model, &self.vs);
        if id != self.keys_at {
            self.keys_at = id;
            self.emit(Event::Keys { id });
        }
    }

    fn report(&self, id: Option<u64>, err: impl std::fmt::Display) {
        self.emit(Event::Error { id, message: err.to_string() });
    }

    fn start(&mut self) {
        // plain output cannot be clicked: links are written as "text (url)" there
        crate::text::link::set_osc8(self.cfg.links && !self.term.is_plain());
        // the keys of another app of this process
        crate::text::words::set_keys(Vec::new());
        if self.cfg.mode == Mode::Fullscreen {
            self.set_mode(Mode::Fullscreen);
        }
        let (cols, rows) = self.term.size();
        self.emit(Event::Ready { cols, rows, tty: !self.term.is_plain() });
    }

    fn run(&mut self, rx: &Receiver<Inbound>) {
        loop {
            let wait = self.wait_time();
            let mut running = true;
            let (copied_rx, input_rx) = (self.copied_rx.clone(), self.input_rx.clone());
            select! {
                recv(copied_rx) -> done => if let Ok(done) = done {
                    self.copied(done);
                },
                recv(rx) -> msg => match msg {
                    Ok(m) => running = self.inbound(m),
                    Err(_) => running = false,
                },
                recv(input_rx) -> ev => match ev {
                    Ok((at, ev)) => self.input(at, ev),
                    Err(_) => self.input_rx = never(),
                },
                default(wait) => {}
            }

            // drain what queued meanwhile, so a burst of ops becomes one frame
            while running {
                match rx.try_recv() {
                    Ok(m) => running = self.inbound(m),
                    Err(_) => break,
                }
            }
            if !running {
                return;
            }
            self.housekeeping();
            if self.dirty && (Instant::now() >= self.next_draw || !self.syncs.is_empty()) {
                self.draw();
            }
        }
    }

    /// How long the loop may sleep: until the next frame, tick, toast expiry or hard exit.
    fn wait_time(&self) -> Duration {
        let now = Instant::now();
        let mut until = now + Duration::from_millis(500);
        if self.dirty {
            until = until.min(self.next_draw);
        }
        if self.animating() {
            until = until.min(self.next_tick);
        }
        if view::at_edge(&self.vs) {
            until = until.min(self.next_edge);
        }
        if let Some(t) = self.vs.commands.until() {
            until = until.min(t);
        }
        if let Some(t) = self.vs.toasts.iter().map(|t| t.until).min() {
            until = until.min(t);
        }
        if let Some(t) = self.hard_exit_at {
            until = until.min(t);
        }
        until.saturating_duration_since(now)
    }

    fn animating(&self) -> bool {
        self.model.animating()
    }

    fn housekeeping(&mut self) {
        let now = Instant::now();
        if now >= self.next_tick {
            self.next_tick = now + TICK;
            if self.animating() {
                self.dirty = true;
            }
        }
        if now >= self.next_edge && view::at_edge(&self.vs) {
            self.next_edge = now + EDGE;
            self.dirty |= view::autoscroll(&mut self.vs);
        }
        self.dirty |= view::settle(&mut self.vs);
        self.dirty |= self.vs.commands.expire();
        if self.vs.expire_toasts(now) {
            self.dirty = true;
        }
        if self.hard_exit_at.is_some_and(|t| now >= t) {
            let _ = self.term.close();
            std::process::exit(130);
        }
    }

    /// Handles one message; false means stop.
    fn inbound(&mut self, msg: Inbound) -> bool {
        match msg {
            Inbound::Ops(batch) => {
                for raw in batch {
                    self.raw_op(raw);
                }
            }
            Inbound::Sync(done) => {
                self.syncs.push(done);
                self.dirty = true;
            }
            Inbound::Inject(at, evs) => {
                self.injected.source.push(evs);
                while let Ok(Some(ev)) = self.injected.read(Duration::from_secs(3600)) {
                    self.input(at, ev);
                }
            }
            Inbound::Stop => return false,
        }
        true
    }

    fn raw_op(&mut self, raw: Value) {
        match Op::from_value(&raw) {
            Ok(op) => self.op(op),
            Err(e) => self.report(Op::id_hint(&raw), e),
        }
        self.dirty = true;
    }

    fn op(&mut self, op: Op) {
        match op {
            Op::SetMode { mode } => self.set_mode(mode),
            Op::Bind { chord, action } => match Chord::parse(&chord) {
                Some(c) => {
                    self.vs.bindings.retain(|(b, _)| *b != c);
                    self.vs.bindings.push((c, action));
                }
                None => self.report(None, format!("unknown chord `{chord}`")),
            },
            Op::Unbind { chord } => {
                if let Some(c) = Chord::parse(&chord) {
                    self.vs.bindings.retain(|(b, _)| *b != c);
                }
            }
            Op::Notify { text, level, ttl_ms, key } => self.vs.notify(Toast {
                text,
                level,
                until: Instant::now() + Duration::from_millis(ttl_ms.into()),
                copied: false,
                key,
            }),
            Op::Bell => {
                let _ = self.term.bell();
            }
            Op::Title { text } => {
                let _ = self.term.title(&text);
            }
            Op::Alert { title, body } => {
                let _ = self.term.alert(&title, &body);
            }
            Op::Scroll { top, area } => {
                let shown = self.model.shown_in(area.unwrap_or(TRANSCRIPT));
                self.vs.view(shown).to(top);
            }
            Op::Layout { layouts } => match Layouts::parse(&layouts) {
                Ok(layouts) => {
                    if layouts.is_none() {
                        self.vs.told.clear();
                    }
                    self.vs.layout = layouts;
                }
                Err(e) => self.report(None, e),
            },
            Op::Fold { area, closed } => self.vs.fold(area, closed),
            Op::Reveal { id } => self.vs.bring(&mut self.model, id),
            Op::Commands { rows } => match Command::parse_all(&rows) {
                Ok(list) => self.set_commands(list),
                Err(e) => self.report(None, e),
            },
            Op::Flags { flags } => self.vs.commands.set_flags(flags),
            Op::TakeKey => self.vs.commands.taking = true,
            Op::TakeCommand { name } => {
                let mut events = Vec::new();
                let target = view::input_target(&self.model, &self.vs);
                let (m, vs) = (&mut self.model, &mut self.vs);
                let outcome = view::run(m, vs, &name, target, &mut events);
                self.raise(events);
                self.after(outcome.unwrap_or(Outcome::Nothing));
            }
            Op::Suspend if self.suspended.is_none() => {
                self.hear_out();
                self.paused.store(true, Ordering::SeqCst);
                match self.term.suspend() {
                    Ok(was_full) => self.suspended = Some(was_full),
                    Err(e) => {
                        self.paused.store(false, Ordering::SeqCst);
                        self.report(None, e);
                        return;
                    }
                }
                self.emit(Event::Suspended);
            }
            Op::Suspend => self.emit(Event::Suspended),
            Op::Resume => {
                if let Some(was_full) = self.suspended.take() {
                    if let Err(e) = self.term.resume(was_full) {
                        self.report(None, e);
                    }
                    self.paused.store(false, Ordering::SeqCst);
                    self.vs.restyle();
                }
            }
            Op::ShowDoc { id, note, top, area } => {
                let area = area.unwrap_or(TRANSCRIPT);
                let before = (self.model.shown_in(area), self.model.doc());
                let seen = self.vs.views.get(&id).is_some_and(|v| v.seen);
                if let Err(e) = self.model.show_doc(area, id) {
                    self.report(Some(id), e);
                } else if before.0 != id {
                    if self.model.doc() != before.1 {
                        let inline = self.vs.mode == Mode::Inline;
                        self.notes.extend(note.filter(|_| inline));
                        self.catching_up = true;
                    }
                    self.vs.follow_docs(&self.model);
                    if top && !seen {
                        self.vs.view(id).to(true);
                    }
                }
            }
            Op::SetLinks { osc8 } => {
                crate::text::link::set_osc8(osc8 && !self.term.is_plain());
                self.vs.restyle();
            }
            Op::Settle { id, ms } => self.vs.settle(id, Duration::from_millis(ms)),
            Op::Copy { text } => {
                self.copy(text, false);
            }
            Op::SetTheme { scheme, overrides, truecolor } => {
                let (again, by) = (scheme.clone(), overrides.clone());
                self.follows = (scheme == "auto").then_some(Op::SetTheme {
                    scheme: again,
                    overrides: by,
                    truecolor,
                });
                let scheme = match scheme.as_str() {
                    "auto" if self.term.terminal().light() => "kohaku-light".to_owned(),
                    "auto" => "kohaku-dark".to_owned(),
                    _ => scheme,
                };
                let truecolor = truecolor.unwrap_or_else(crate::text::theme::detect_truecolor);
                match crate::text::theme::Theme::scheme(&scheme, truecolor) {
                    Some(t) => {
                        crate::text::theme::set_current(t.with_overrides(&overrides));
                        // cached full-screen lines still carry the old colours
                        self.vs.restyle();
                    }
                    None => self.report(None, format!("unknown theme `{scheme}`")),
                }
            }
            Op::SetWords { words } => {
                crate::text::words::set_current(words.into_iter().collect());
                self.vs.restyle();
            }
            Op::Focus { id } if self.is_area(id) => self.vs.enter(id),
            Op::Focus { id } => match self.model.node(id) {
                Some(n) if n.comp.focusable() && !n.sealed => self.vs.focus_on(id),
                Some(_) => self.report(Some(id), format!("node {id} cannot take focus")),
                None => self.report(Some(id), format!("no node {id}")),
            },
            tree => {
                let creates_overlay = matches!(tree, Op::Create { parent: OVERLAYS, .. });
                match self.model.apply(tree) {
                    Ok(id) => {
                        // with no terminal, nobody can answer a dialog: close it at once
                        if creates_overlay && self.term.is_plain() {
                            self.emit(Event::Close { id, reason: "no_tty".into() });
                        }
                    }
                    Err(e) => self.report(None, e),
                }
            }
        }
    }

    /// Whether `id` is an area that can have the keys itself.
    fn is_area(&self, id: u64) -> bool {
        self.model.is_area(id) || (id == TRANSCRIPT && self.vs.layout.is_some())
    }

    /// Takes over the table of commands, and what it says of the engine's own keys.
    fn set_commands(&mut self, list: Vec<Command>) {
        self.vs.commands.set(list);
        let own = Chord::parse(&self.cfg.answer_key).map(|c| (c, self.cfg.answer_key.clone()));
        self.vs.answer_key = own;
        let mut keys = Vec::new();
        for (own, shown, chord) in self.vs.commands.changed_keys() {
            if own == Own::Answer {
                self.vs.answer_key = chord.map(|c| (c, shown.to_owned()));
            } else if own.key() != shown {
                keys.push((own.key().to_owned(), shown.to_owned()));
            }
        }
        crate::text::words::set_keys(keys);
        self.vs.restyle();
    }

    fn set_mode(&mut self, mode: Mode) {
        if mode == self.vs.mode || self.term.is_plain() {
            return;
        }
        let res = match mode {
            Mode::Fullscreen => self.term.enter_fullscreen(),
            Mode::Inline => self.term.leave_fullscreen(),
        };
        if let Err(e) = res {
            self.report(None, e);
            return;
        }
        self.vs.mode = mode;
        self.vs.deselect();
        self.vs.view(self.model.doc()).scroll = 0;
        self.expand_return = false;
        if mode == Mode::Inline {
            self.catching_up = true;
            self.vs.expand_all = false;
        }
        self.dirty = true;
        self.emit(Event::ModeChanged { mode });
    }

    fn input(&mut self, at: Instant, ev: InputEv) {
        let input = match ev {
            InputEv::Resize(cols, rows) => {
                if let Backend::Test(screen) = &self.cfg.backend {
                    screen.set_size(cols, rows);
                }
                if let Err(e) = self.term.resize(cols, rows) {
                    self.report(None, e);
                }
                self.dirty = true;
                self.emit(Event::Resize { cols, rows });
                return;
            }
            InputEv::Focus(gained) => {
                self.emit(Event::Focus { gained });
                return;
            }
            InputEv::Answers(said) => {
                self.answered(*said);
                return;
            }
            InputEv::Typed { code, mods, .. } => Input::Key { code, mods, pasted: false },
            InputEv::Input(i) => self.as_before(i),
            InputEv::Mouse { kind, col, row } => {
                let mut events = Vec::new();
                let (m, vs) = (&mut self.model, &mut self.vs);
                self.dirty |= view::take(m, vs, at, &mut events, |m, vs, events| {
                    view::handle_mouse(m, vs, kind, col, row, events)
                });
                self.raise(events);
                self.report_keys();
                return;
            }
        };

        let mut events = Vec::new();
        // what ops moved since the last frame comes before what this key does
        self.report_keys();
        let (m, vs) = (&mut self.model, &mut self.vs);
        let outcome = view::take(m, vs, at, &mut events, |m, vs, events| {
            view::handle_input(m, vs, input, events)
        });
        self.raise(events);
        self.report_keys();
        // the keys that can follow are shown
        self.dirty |= self.vs.commands.waiting();
        self.after(outcome);
    }

    /// Takes what the terminal answered after the app was shown, and shows it by that.
    fn answered(&mut self, said: Answers) {
        let was_light = self.term.terminal().light();
        match self.term.answered(said, self.suspended.is_some()) {
            Ok(true) => self.vs.restyle(),
            Ok(false) => {}
            Err(e) => self.report(None, e),
        }
        let terminal = self.term.terminal().clone();
        let light = terminal.light();
        *self.terminal.lock().unwrap_or_else(|e| e.into_inner()) = terminal;
        if let Some(theme) = self.follows.clone().filter(|_| light != was_light) {
            self.op(theme);
        }
        self.dirty = true;
        self.emit(Event::Terminal);
    }

    /// Waits for the answers of a terminal that was asked just now: they would come as keys to
    /// whoever has it next.
    fn hear_out(&mut self) {
        while let Some(begun) = self.term.asking() {
            let input_rx = self.input_rx.clone();
            match input_rx.recv_deadline(begun + ANSWER_GRACE) {
                Ok((_, InputEv::Answers(said))) => self.answered(*said),
                // what was typed before the end is the app's
                Ok((at, ev)) if self.suspended.is_none() => self.input(at, ev),
                Ok(_) => {}
                Err(_) => return,
            }
        }
    }

    /// Does what a key or a command asks of the engine.
    fn after(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Nothing => {}
            Outcome::Redraw => self.dirty = true,
            Outcome::ToggleMode => {
                let next = match self.vs.mode {
                    Mode::Inline => Mode::Fullscreen,
                    Mode::Fullscreen => Mode::Inline,
                };
                self.set_mode(next);
            }
            Outcome::ExpandAll => {
                self.model.clear_open();
                // from inline, ctrl+o is a round trip: an expanded full-screen view, then back
                match self.vs.mode {
                    Mode::Inline => {
                        self.set_mode(Mode::Fullscreen);
                        if self.vs.mode == Mode::Fullscreen {
                            self.vs.expand_all = true;
                            self.expand_return = true;
                        }
                    }
                    Mode::Fullscreen if self.expand_return => self.set_mode(Mode::Inline),
                    Mode::Fullscreen => self.vs.expand_all = !self.vs.expand_all,
                }
                self.dirty = true;
            }
            Outcome::Repaint => {
                if let Err(e) = self.term.repaint() {
                    self.report(None, e);
                }
                self.dirty = true;
            }
            Outcome::Stop => self.stop(),
            Outcome::Interrupt => self.interrupt(),
        }
    }

    /// A terminal that tells keys apart also tells ctrl+[, ctrl+i and ctrl+m from the keys they
    /// always were: they stay those, unless the app has a use for them.
    fn as_before(&self, input: Input) -> Input {
        let Input::Key { code: KeyCode::Char(c), mods: KeyModifiers::CONTROL, pasted } = input
        else {
            return input;
        };
        let code = match c {
            '[' => KeyCode::Esc,
            'i' => KeyCode::Tab,
            'm' => KeyCode::Enter,
            _ => return input,
        };
        let told = self.term.terminal().keyboard == Some(Keyboard::Kitty);
        let bound = |(b, _): &(Chord, String)| b.matches(KeyCode::Char(c), KeyModifiers::CONTROL);
        let commands = &self.vs.commands;
        let used = commands.uses(KeyCode::Char(c), KeyModifiers::CONTROL);
        if !told || used || commands.taking || self.vs.bindings.iter().any(bound) {
            return input;
        }
        Input::Key { code, mods: KeyModifiers::NONE, pasted }
    }

    /// Gives the terminal back and stops the job; goes on where it was once the shell continues it.
    fn stop(&mut self) {
        if self.suspended.is_some() || !self.term.is_tty() {
            return;
        }
        self.hear_out();
        self.paused.store(true, Ordering::SeqCst);
        let resumed = self.term.suspend().and_then(|was_full| {
            stop_job();
            self.term.resume(was_full)
        });
        if let Err(e) = resumed {
            self.report(None, e);
        }
        self.paused.store(false, Ordering::SeqCst);
        self.vs.restyle();
        self.dirty = true;
    }

    fn interrupt(&mut self) {
        let now = Instant::now();
        let recent = self
            .last_interrupt
            .is_some_and(|t| now.duration_since(t) < INTERRUPT_WINDOW);
        self.interrupts = if recent {
            self.interrupts.saturating_add(1)
        } else {
            1
        };
        self.last_interrupt = Some(now);

        match self.cfg.interrupt {
            Interrupt::Exit => {
                let _ = self.term.close();
                std::process::exit(130);
            }
            Interrupt::Signal => send_sigint(),
            Interrupt::Event => {}
        }
        self.emit(Event::Interrupt { count: self.interrupts });
        if self.interrupts >= 3 && self.hard_exit_at.is_none() {
            self.hard_exit_at = Some(now + HARD_EXIT_GRACE);
        }
    }

    fn draw(&mut self) {
        if self.suspended.is_some() {
            // another program has the terminal: nothing is drawn; `Resume` redraws everything
            self.dirty = false;
            for done in self.syncs.drain(..) {
                let _ = done.send(());
            }
            return;
        }
        // the shown document was removed (the model fell back to the transcript)
        self.vs.follow_docs(&self.model);
        // cleared first: whatever this frame queues for the next one (a copy's toast) stays
        self.dirty = false;
        if let Err(e) = self.try_draw() {
            self.report(None, format!("draw failed: {e}"));
        }
        self.raise_cursor();
        self.report_keys();
        if self.vs.mode == Mode::Fullscreen {
            for ev in self.vs.area_events(&self.model) {
                self.emit(ev);
            }
        }
        self.next_draw = Instant::now() + self.frame;
        for done in self.syncs.drain(..) {
            let _ = done.send(());
        }
    }

    fn try_draw(&mut self) -> std::io::Result<()> {
        self.vs.track_overlay(self.model.top_overlay());
        self.vs.seen.drawn(self.model.top_overlay(), Instant::now());
        self.vs.track_held(&self.model, Instant::now());
        self.vs.track_settling(Instant::now());
        (self.vs.screen_width, self.vs.screen_height) = self.term.size();
        self.vs.show_hints(&mut self.model);
        let focus = view::input_target(&self.model, &self.vs);
        let ctx = Ctx::new(Instant::now(), self.epoch).with_focus(focus);
        self.term.begin_frame()?;
        let (cols, rows) = self.term.size();

        // scrollback first, inline only: in full screen flush state waits for the return
        if self.vs.mode == Mode::Inline {
            let notes = std::mem::take(&mut self.notes);
            let mut lines: Vec<_> = notes
                .into_iter()
                .map(|n| ratatui::text::Line::styled(n, crate::text::theme::muted()))
                .collect();
            let backlog = self.backlog().filter(|_| self.catching_up);
            self.catching_up = false;
            lines.extend(view::take_flushable(&mut self.model, cols, &ctx, backlog.as_ref()));
            let lines: Vec<_> = lines.into_iter().map(|l| clip(l, cols as usize)).collect();
            self.term.insert_history(&lines)?;
        }
        if self.term.is_plain() {
            return self.term.end_frame();
        }

        match self.vs.mode {
            Mode::Inline => {
                let screen = view::inline(&self.model, &self.vs, cols, rows, &ctx);
                self.term.set_viewport(screen.lines.len() as u16)?;
                let area = self.term.area();
                let mut buf = Buffer::empty(area);
                for (i, line) in screen.lines.iter().take(area.height as usize).enumerate() {
                    buf.set_line(area.x, area.y + i as u16, line, area.width);
                }
                let cursor = screen
                    .cursor
                    .filter(|(r, c)| *r < area.height && *c < area.width)
                    .map(|(r, c)| (area.x + c, area.y + r));
                self.vs.overlay_hit = screen
                    .overlay
                    .map(|(id, r, c, w, h)| (id, i32::from(area.y) + r, area.x + c, w, h));
                self.term.draw(&buf, cursor)?;
            }
            Mode::Fullscreen => {
                self.term.set_viewport(rows)?;
                let mut buf = Buffer::empty(self.term.area());
                // who waits for the frame gets it with everything in its place
                self.vs.whole = !self.syncs.is_empty();
                let cursor = view::fullscreen(&self.model, &mut self.vs, &mut buf, &ctx);
                self.dirty |= self.vs.unfinished;
                self.vs.link_hits = view::link_hits(&buf);
                match self.vs.link_hover {
                    // the link moved away under a still pointer: no highlight left behind
                    Some(id) if self.vs.link_hits.iter().any(|h| h.3 == id) => {
                        view::hover_link(&mut buf, &self.vs.link_hits, id);
                    }
                    Some(_) => self.vs.link_hover = None,
                    None => {}
                }
                self.term.draw(&buf, cursor)?;
                if let Some(text) = self.vs.copied.take() {
                    self.copy(text, true);
                }
            }
        }

        // the mouse is ours only in full screen: inline, the terminal keeps its own wheel
        // scrolling and text selection at all times, dialog or not
        self.term.set_mouse(self.vs.mode == Mode::Fullscreen)?;
        self.term.end_frame()
    }

    /// Copies `text` away from this thread: another program may hold the clipboard for a while.
    fn copy(&mut self, text: String, selected: bool) {
        self.copying += 1;
        if !self.term.is_tty() {
            // the emulated terminal: there is no clipboard, and nothing that could go wrong
            self.copied(Copied { text, to: Some(CopyTo::Clipboard), selected });
            return;
        }
        let (clipboard, tx) = (self.clipboard.clone(), self.copied_tx.clone());
        std::thread::spawn(move || {
            let to = clipboard.put(&text, selected);
            let _ = tx.send(Copied { text, to, selected });
        });
    }

    /// Says where copied text went; text nothing here could take is sent to the terminal.
    fn copied(&mut self, Copied { text, to, selected }: Copied) {
        self.copying -= 1;
        let to = to.unwrap_or(CopyTo::Terminal);
        if to == CopyTo::Terminal {
            if let Err(e) = self.term.ask_copy(&self.clipboard, &text) {
                self.report(None, e);
                return;
            }
        }
        let n = text.chars().count();
        let note = match to {
            CopyTo::Clipboard => fill("copied {n} characters", &[("n", &n)]),
            CopyTo::Tmux => {
                fill("copied {n} characters to tmux and sent them to the terminal", &[("n", &n)])
            }
            CopyTo::Terminal => {
                fill("sent {n} characters to the terminal's clipboard", &[("n", &n)])
            }
        };
        self.vs.toasts.retain(|t| !t.copied);
        self.vs.toasts.push(Toast {
            text: note,
            level: crate::proto::Level::Info,
            until: Instant::now() + Duration::from_millis(2500),
            copied: true,
            key: None,
        });
        if selected {
            self.emit(Event::Copy { text, to });
        }
        self.dirty = true;
    }

    fn backlog(&self) -> Option<Backlog> {
        let lines = self.cfg.backlog.filter(|_| !self.term.is_plain())?;
        Some(Backlog { lines, note: self.cfg.backlog_note.clone() })
    }

    /// Writes the remaining transcript lines to scrollback and restores the terminal.
    fn shutdown(&mut self) {
        self.hear_out();
        let ctx = Ctx::new(Instant::now(), self.epoch);
        let (cols, _) = self.term.size();
        let _ = self.term.leave_fullscreen();
        let backlog = self.backlog();
        let lines = view::flush_all(&mut self.model, cols, &ctx, backlog.as_ref());
        let lines: Vec<_> = lines.into_iter().map(|l| clip(l, cols as usize)).collect();
        let _ = self.term.begin_frame();
        let _ = self.term.insert_history(&lines);
        let _ = self.term.end_frame();
        while self.copying > 0 {
            match self.copied_rx.recv_timeout(COPY_GRACE) {
                Ok(done) => self.copied(done),
                Err(_) => break,
            }
        }
        let _ = self.term.close();
        for done in self.syncs.drain(..) {
            let _ = done.send(());
        }
    }
}

#[cfg(unix)]
fn send_sigint() {
    // SAFETY: kill(0, SIGINT) only sends a signal to our own process group
    unsafe {
        libc::kill(0, libc::SIGINT);
    }
}

#[cfg(not(unix))]
fn send_sigint() {}

/// Stops the whole job, as ctrl+z does in a shell; returns when it goes on.
#[cfg(unix)]
fn stop_job() {
    // the others of the job first, then this process by a signal to this thread, which does not
    // run on before the stop; a signal to the process may reach another thread
    // SAFETY: signals to our own process group, and the handler that was there is put back
    unsafe {
        let before = libc::signal(libc::SIGTSTP, libc::SIG_IGN);
        libc::kill(0, libc::SIGTSTP);
        libc::signal(libc::SIGTSTP, libc::SIG_DFL);
        libc::raise(libc::SIGTSTP);
        libc::signal(libc::SIGTSTP, before);
    }
}

#[cfg(not(unix))]
fn stop_job() {}

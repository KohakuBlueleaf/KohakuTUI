//! Wire protocol: Ops (Python to engine), Events (engine to Python) and the dynamic value type
//! they carry (design §4). Decoding is per op, so one bad op never rejects its batch.

mod decode;
mod encode;
#[cfg(feature = "python")]
pub(crate) mod python;
#[cfg(test)]
mod tests;
pub mod value;

pub use rmpv::Value;
use thiserror::Error;

/// Protocol version as (major, minor). Peers must agree on major; minor only adds.
pub const PROTOCOL: (u16, u16) = (1, 0);

/// Node identity, allocated by the producer (design §4.1).
pub type NodeId = u64;

/// How the engine presents the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Finished output goes to the terminal's scrollback; a small live viewport at the bottom.
    Inline,
    /// Alternate screen with a scrollable transcript and panels.
    Fullscreen,
}

/// Severity of a notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Success,
    Warn,
    Error,
}

/// One instruction from Python to the engine.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Create {
        id: NodeId,
        kind: String,
        props: Value,
        parent: NodeId,
        index: Option<usize>,
    },
    Update {
        id: NodeId,
        props: Value,
    },
    Append {
        id: NodeId,
        data: Value,
    },
    Remove {
        id: NodeId,
    },
    Move {
        id: NodeId,
        parent: NodeId,
        index: Option<usize>,
    },
    Seal {
        id: NodeId,
    },
    Focus {
        id: NodeId,
    },
    SetMode {
        mode: Mode,
    },
    Bind {
        chord: String,
        action: String,
    },
    Unbind {
        chord: String,
    },
    Notify {
        text: String,
        level: Level,
        ttl_ms: u32,
        /// A shown notice with the same key gives this one its place.
        key: Option<String>,
    },
    Bell,
    /// Sets the terminal window's title (OSC 0); an empty text gives it back to the shell.
    Title {
        text: String,
    },
    /// A desktop notification through the terminal (OSC 9 and OSC 777); ignored where unsupported.
    Alert {
        title: String,
        body: String,
    },
    /// Gives the terminal back (raw mode, mouse, alternate screen off) for another program, such
    /// as an editor, and stops drawing and reading keys; `Resume` takes it again and redraws.
    Suspend,
    Resume,
    /// Full screen: scrolls what `area` shows (None: the transcript) to its top (true) or its
    /// end (false).
    Scroll {
        top: bool,
        area: Option<NodeId>,
    },
    /// Puts text on the system clipboard (OSC 52) with a "copied" notice.
    Copy {
        text: String,
    },
    /// Shows document `id` (the transcript, or a `document` node under the docs region) where
    /// the transcript is: drawn, flushed to scrollback inline, taking input.
    ShowDoc {
        id: NodeId,
        /// Inline: a line written to scrollback before the document's own (a "── name ──"
        /// divider), so it belongs to the switch and to no document.
        note: Option<String>,
        /// Full screen: the first time it is shown, start at its top (a page) rather than
        /// following its end (a conversation).
        top: bool,
        /// A named area that shows it instead of the transcript; the area itself as `id` gives
        /// it back to its own children.
        area: Option<NodeId>,
    },
    /// Full screen: where every area is, by the least columns of the window; nil is the layout
    /// of a chat.
    Layout {
        layouts: Value,
    },
    /// Closes the part of the layout that folds with `area`, or opens it.
    Fold {
        area: NodeId,
        closed: bool,
    },
    /// Full screen: brings node `id` into view, of a list the row its cursor is on.
    Reveal {
        id: NodeId,
    },
    /// The whole table of commands.
    Commands {
        rows: Value,
    },
    /// Flags for the conditions of commands; the others stay.
    Flags {
        flags: Vec<(String, bool)>,
    },
    /// The next key goes to the application as `KeyTaken` and does nothing else.
    TakeKey,
    /// Does what the engine's own command `name` does.
    TakeCommand {
        name: String,
    },
    /// Overlay `id` arrived unasked: it is announced and takes no key until the answer key.
    Hold {
        id: NodeId,
    },
    /// Overlay `id` is over with the first of these events of its own (`select`, `submit`,
    /// `close`): from then on it is not shown and takes nothing, so what comes next goes to
    /// what is under it. The application removes it, or sends this again to go on with it.
    Once {
        id: NodeId,
        on: Vec<String>,
    },
    /// Overlay `id` takes no key and no click until it has been on screen for `ms`
    /// milliseconds; what is pressed before that is lost.
    Settle {
        id: NodeId,
        ms: u64,
    },
    /// Links as OSC 8 hyperlinks (true, the default on a terminal) or written as "text (url)".
    /// Send it before drawing: text already laid out keeps its form.
    SetLinks {
        osc8: bool,
    },
    /// Switches the theme: a built-in scheme, entries overriding it (role or palette name →
    /// `#rrggbb` or another name), and forced truecolor on/off (detected when unset).
    SetTheme {
        scheme: String,
        overrides: Vec<(String, String)>,
        truecolor: Option<bool>,
    },
    /// The engine's own words in another language: English sentence → translation.
    SetWords {
        words: Vec<(String, String)>,
    },
}

/// Where copied text went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyTo {
    /// The system clipboard: it is there.
    Clipboard,
    /// A tmux buffer, passed on to the terminal.
    Tmux,
    /// The terminal was asked to take it; whether it did cannot be known.
    Terminal,
}

impl CopyTo {
    pub fn as_str(self) -> &'static str {
        match self {
            CopyTo::Clipboard => "clipboard",
            CopyTo::Tmux => "tmux",
            CopyTo::Terminal => "terminal",
        }
    }
}

/// One semantic event from the engine to Python. Raw keys never cross unless bound.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Ready {
        cols: u16,
        rows: u16,
        tty: bool,
    },
    Resize {
        cols: u16,
        rows: u16,
    },
    Submit {
        id: NodeId,
        value: Value,
    },
    Change {
        id: NodeId,
        value: Value,
    },
    Select {
        id: NodeId,
        index: u32,
        value: Value,
    },
    Close {
        id: NodeId,
        reason: String,
    },
    Action {
        name: String,
        focus: Option<NodeId>,
    },
    /// A command of the table; `valid` names all that would have done something at that moment.
    Command {
        name: String,
        focus: Option<NodeId>,
        valid: Vec<String>,
    },
    /// The key pressed after `TakeKey`, as it is written; None for one no command can have.
    KeyTaken {
        key: Option<String>,
    },
    /// A named area or the transcript has another size, or came, went or was folded: what there
    /// is for its content, and its `width` and `height` as a layout gives them.
    Area {
        id: NodeId,
        columns: u16,
        rows: u16,
        width: u16,
        height: u16,
        shown: bool,
        folded: bool,
        by_user: bool,
    },
    Interrupt {
        count: u8,
    },
    ModeChanged {
        mode: Mode,
    },
    /// Text the user selected in full screen, and where it went.
    Copy {
        text: String,
        to: CopyTo,
    },
    /// The terminal window gained or lost focus (where the terminal reports it).
    Focus {
        gained: bool,
    },
    /// The terminal said more of what it can do, after the app was shown.
    Terminal,
    /// Opt-in (`report_keys`): keys go to another node now (None: to none).
    Keys {
        id: Option<NodeId>,
    },
    /// The terminal was given back after `Suspend`: another program may use it now.
    Suspended,
    /// A link clicked in full screen (inline, the terminal handles links itself).
    Link {
        url: String,
    },
    /// The user resized or collapsed a pane (its new width and state, for the app to keep).
    Pane {
        id: NodeId,
        width: u64,
        collapsed: bool,
    },
    Error {
        id: Option<NodeId>,
        message: String,
    },
    Stopped,
}

/// A value that is not a well-formed op.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProtoError {
    #[error("op is not a map")]
    NotMap,
    #[error("missing field `{0}`")]
    Missing(&'static str),
    #[error("field `{0}` has the wrong type")]
    Type(&'static str),
    #[error("unknown op `{0}`")]
    UnknownOp(String),
    #[error("invalid {field}: `{value}`")]
    Invalid { field: &'static str, value: String },
}

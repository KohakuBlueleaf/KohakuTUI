//! Dialog components: `confirm` (yes/no), `prompt` (text answer) and `card` (body + actions).

use std::any::Any;

use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use super::editor::TextEditor;
use super::props::{upd_bool, upd_opt_str, upd_str};
use super::{Component, Ctx, Emit, Input, Mouse, MouseAct, WidgetError};
use crate::proto::value::{display, get, str_of};
use crate::proto::Value;
use crate::text::words::{fill, word};
use crate::text::{clip, display_width, render_markdown, theme, wrap_text};

fn button(label: &str, selected: bool) -> Span<'static> {
    if selected {
        Span::styled(format!(" {label} "), theme::selection().add_modifier(Modifier::BOLD))
    } else {
        Span::styled(format!(" {label} "), theme::muted())
    }
}

/// A yes/no question; submits a bool.
#[derive(Debug, Default)]
pub struct Confirm {
    question: String,
    yes: Option<String>,
    no: Option<String>,
    choice: bool,
    dock: bool,
}

impl Confirm {
    fn yes(&self) -> String {
        self.yes.clone().unwrap_or_else(|| word("Yes"))
    }

    fn no(&self) -> String {
        self.no.clone().unwrap_or_else(|| word("No"))
    }
}

impl Component for Confirm {
    fn kind(&self) -> &'static str {
        "confirm"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        upd_str(p, "question", &mut self.question);
        super::upd_dock(p, &mut self.dock);
        upd_bool(p, "default", &mut self.choice, false);
        if let Some(y) = str_of(p, "yes") {
            self.yes = Some(y.to_owned());
        }
        if let Some(n) = str_of(p, "no") {
            self.no = Some(n.to_owned());
        }
        Ok(())
    }

    fn lines(&self, width: u16, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut out = wrap_text(&self.question, theme::bold(), width as usize);
        let buttons = Line::from(vec![
            button(&self.yes(), self.choice),
            Span::raw("  "),
            button(&self.no(), !self.choice),
            Span::styled(format!("   {}", word("y/n · ←→ · enter")), theme::muted()),
        ]);
        out.push(clip(buttons, width as usize));
        out
    }

    fn focusable(&self) -> bool {
        true
    }

    fn on_input(&mut self, input: &Input, out: &mut Vec<Emit>) -> bool {
        let Input::Key { code, .. } = input else {
            return false;
        };
        match code {
            KeyCode::Char('y' | 'Y') => out.push(Emit::Submit(Value::Boolean(true))),
            KeyCode::Char('n' | 'N') => out.push(Emit::Submit(Value::Boolean(false))),
            KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::BackTab => {
                self.choice = !self.choice
            }
            KeyCode::Enter => out.push(Emit::Submit(Value::Boolean(self.choice))),
            _ => return false,
        }
        true
    }

    fn on_mouse(&mut self, m: &Mouse, out: &mut Vec<Emit>) -> bool {
        let row = wrap_text(&self.question, theme::bold(), m.width as usize).len();
        if m.act != MouseAct::Click || m.row as usize != row {
            return false;
        }
        let yes_end = display_width(&self.yes()) + 2;
        let no_start = yes_end + 2;
        let col = m.col as usize;
        let answer = match col {
            c if c < yes_end => true,
            c if (no_start..no_start + display_width(&self.no()) + 2).contains(&c) => false,
            _ => return false,
        };
        self.choice = answer;
        out.push(Emit::Submit(Value::Boolean(answer)));
        true
    }

    fn docked(&self) -> bool {
        self.dock
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A question with a text answer; submits the text. With `report_draft` every change of the
/// text emits `change` `{"draft": text}`, as the composer does. A `value` that is `marked`
/// stands selected: typing, pasting or deleting takes its place, any other key edits it.
#[derive(Debug, Default)]
pub struct Prompt {
    question: String,
    placeholder: Option<String>,
    multiline: bool,
    editor: TextEditor,
    dock: bool,
    /// Drawn as one • per character (API keys); the answer is the real text.
    secret: bool,
    /// What the hint says esc does, instead of "cancel".
    esc: Option<String>,
    report_draft: bool,
    /// The text that was reported last, or set by the app.
    reported: String,
    marked: bool,
    /// Whether the text is selected as a whole now.
    selected: bool,
}

impl Prompt {
    /// Gives way to `input` when the text is selected; whether that was all it asked for.
    fn replace_selected(&mut self, input: &Input) -> bool {
        if !std::mem::take(&mut self.selected) {
            return false;
        }
        let deletes = match input {
            Input::Paste(_) => false,
            Input::Key { code: KeyCode::Char(_), mods, .. }
                if !mods.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                false
            }
            Input::Key { code: KeyCode::Backspace | KeyCode::Delete, .. } => true,
            _ => return false,
        };
        self.editor.set("");
        deletes
    }

    fn body(&self, width: u16) -> (Vec<Line<'static>>, (u16, u16)) {
        let avail = (width as usize).saturating_sub(2).max(1);
        if self.secret {
            let text = self.editor.text();
            let before = text[..self.editor.cursor()].chars().count();
            let shown = text.chars().count().min(avail.saturating_sub(1));
            let mut spans = vec![Span::styled("› ", theme::accent())];
            if text.is_empty() {
                let ph = self.placeholder.clone().unwrap_or_default();
                spans.push(Span::styled(ph, theme::muted()));
            } else {
                spans.push(Span::raw("•".repeat(shown)));
            }
            return (vec![Line::from(spans)], (0, 2 + before.min(shown) as u16));
        }
        let (lines, caret) = self.editor.render(avail, Default::default());
        let mut out = Vec::new();
        for (i, line) in lines.into_iter().enumerate() {
            let lead = if i == 0 { "› " } else { "  " };
            let mut spans = vec![Span::styled(lead, theme::accent())];
            if self.editor.is_empty() {
                let ph = self.placeholder.clone().unwrap_or_default();
                spans.push(Span::styled(ph, theme::muted()));
            } else if self.selected {
                let text = line
                    .spans
                    .into_iter()
                    .map(|s| s.patch_style(theme::selection()));
                spans.extend(text);
            } else {
                spans.extend(line.spans);
            }
            out.push(Line::from(spans));
        }
        (out, (caret.0, caret.1 + 2))
    }

    fn question_lines(&self, width: u16) -> Vec<Line<'static>> {
        if self.question.is_empty() {
            return Vec::new();
        }
        wrap_text(&self.question, theme::bold(), width as usize)
    }
}

impl Component for Prompt {
    fn kind(&self) -> &'static str {
        "prompt"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        upd_str(p, "question", &mut self.question);
        super::upd_dock(p, &mut self.dock);
        upd_opt_str(p, "placeholder", &mut self.placeholder);
        upd_bool(p, "multiline", &mut self.multiline, false);
        upd_bool(p, "secret", &mut self.secret, false);
        upd_opt_str(p, "esc", &mut self.esc);
        upd_bool(p, "report_draft", &mut self.report_draft, false);
        upd_bool(p, "marked", &mut self.marked, false);
        if let Some(v) = get(p, "value") {
            self.editor.set(&display(v));
            self.reported = self.editor.text().to_owned();
            self.selected = self.marked && !self.editor.is_empty();
        }
        Ok(())
    }

    fn lines(&self, width: u16, _ctx: &Ctx) -> Vec<Line<'static>> {
        let mut out = self.question_lines(width);
        out.extend(self.body(width).0);
        let hint = match (&self.esc, self.multiline) {
            (Some(esc), true) => {
                fill("enter submit · alt+enter newline · esc {esc}", &[("esc", esc)])
            }
            (Some(esc), false) => fill("enter submit · esc {esc}", &[("esc", esc)]),
            (None, true) => word("enter submit · alt+enter newline · esc cancel"),
            (None, false) => word("enter submit · esc cancel"),
        };
        out.push(clip(
            Line::from(Span::styled(format!("  {hint}"), theme::muted())),
            width as usize,
        ));
        out
    }

    fn written(&self) -> Option<bool> {
        Some(!self.editor.is_empty())
    }

    fn focusable(&self) -> bool {
        true
    }

    fn on_input(&mut self, input: &Input, out: &mut Vec<Emit>) -> bool {
        let consumed =
            self.replace_selected(input) || edit(&mut self.editor, input, self.multiline, out);
        if self.report_draft && self.editor.text() != self.reported {
            self.reported = self.editor.text().to_owned();
            let draft = vec![("draft".into(), self.reported.clone().into())];
            out.push(Emit::Change(Value::Map(draft)));
        }
        consumed
    }

    fn cursor(&self, width: u16) -> Option<(u16, u16)> {
        let q = self.question_lines(width).len() as u16;
        let (_, (row, col)) = self.body(width);
        Some((q + row, col))
    }

    fn docked(&self) -> bool {
        self.dock
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Shared editing keys for single answers; Enter submits the text.
fn edit(ed: &mut TextEditor, input: &Input, multiline: bool, out: &mut Vec<Emit>) -> bool {
    match input {
        Input::Paste(s) => {
            match multiline {
                true => ed.insert(s),
                false => ed.insert_in_line(s),
            }
            true
        }
        Input::Key { code, mods, pasted } => {
            let newline = *pasted || mods.intersects(KeyModifiers::ALT | KeyModifiers::SHIFT);
            match code {
                KeyCode::Enter if multiline && newline => ed.insert("\n"),
                KeyCode::Enter if *pasted => ed.insert(" "),
                KeyCode::Enter => out.push(Emit::Submit(Value::from(ed.text()))),
                KeyCode::Up => {
                    ed.up();
                }
                KeyCode::Down => {
                    ed.down();
                }
                _ => return ed.edit_key(*code, *mods),
            }
            true
        }
    }
}

/// A titled Markdown body with action buttons; selecting an action (enter, its digit or a
/// click) emits its id. ←/→, ↑↓ and tab move between them; with `back`, ← closes it with
/// reason `back`. The keys that choose stand after the buttons. With `words` it also takes an
/// answer in words: a letter or a paste opens a line in place of the buttons, as in `prompt`
/// with `report_draft`; with nothing left in it the buttons are back.
#[derive(Debug, Default)]
pub struct Card {
    title: Option<String>,
    body: String,
    actions: Vec<(String, String)>,
    selected: usize,
    back: bool,
    dock: bool,
    words: bool,
    /// What the hint of the line for words says esc does.
    esc: Option<String>,
    written: Option<Prompt>,
}

impl Card {
    /// Gives `input` to the line for words; false when it is for the buttons.
    fn write(&mut self, input: &Input, out: &mut Vec<Emit>) -> bool {
        if self.written.is_none() {
            let begins = match input {
                Input::Paste(text) => !text.trim().is_empty(),
                Input::Key { code: KeyCode::Char(c), mods, .. } => {
                    let typed =
                        mods.contains(KeyModifiers::CONTROL) == mods.contains(KeyModifiers::ALT);
                    typed && !c.is_ascii_digit() && *c != ' '
                }
                Input::Key { .. } => false,
            };
            if !(self.words && begins) {
                return false;
            }
            let esc = self.esc.clone();
            self.written =
                Some(Prompt { multiline: true, report_draft: true, esc, ..Prompt::default() });
        }
        let Some(line) = &mut self.written else {
            return false;
        };
        let taken = line.on_input(input, out);
        if line.editor.is_empty() {
            self.written = None;
        }
        taken
    }

    /// Lines above the buttons at `width`.
    fn text_lines(&self, width: u16) -> Vec<Line<'static>> {
        let mut out = Vec::new();
        if let Some(t) = &self.title {
            out.extend(wrap_text(t, theme::bold(), width as usize));
        }
        if !self.body.trim().is_empty() {
            out.extend(
                render_markdown(&self.body, width as usize)
                    .into_iter()
                    .map(|l| l.line),
            );
        }
        out
    }

    /// Each button's (row, first col, end col) below the text, wrapping like `lines`.
    fn button_spots(&self, width: u16) -> Vec<(usize, usize, usize)> {
        let (mut row, mut used) = (0, 0);
        let mut out = Vec::new();
        for (_, label) in &self.actions {
            let w = display_width(label) + 4;
            if used + w > width as usize && used > 0 {
                row += 1;
                used = 0;
            }
            out.push((row, used, used + w - 2));
            used += w;
        }
        out
    }

    fn choose(&self, i: usize, out: &mut Vec<Emit>) {
        let value = Value::from(self.actions[i].0.as_str());
        out.push(Emit::Select { index: i as u32, value });
    }
}

impl Component for Card {
    fn kind(&self) -> &'static str {
        "card"
    }

    fn update(&mut self, p: &Value) -> Result<(), WidgetError> {
        upd_opt_str(p, "title", &mut self.title);
        upd_str(p, "body", &mut self.body);
        upd_bool(p, "back", &mut self.back, false);
        upd_bool(p, "words", &mut self.words, false);
        upd_opt_str(p, "esc", &mut self.esc);
        super::upd_dock(p, &mut self.dock);
        if let Some(actions) = get(p, "actions") {
            self.actions = actions
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .map(|a| match a {
                            Value::Map(_) => {
                                let id = get(a, "id").map(display).unwrap_or_default();
                                let label = str_of(a, "label").map_or(id.clone(), str::to_owned);
                                (id, label)
                            }
                            other => (display(other), display(other)),
                        })
                        .collect()
                })
                .unwrap_or_default();
            self.selected = 0;
        }
        // the button highlighted at first, so enter gives that answer
        if let Some(default) = get(p, "default").map(display) {
            self.selected = self
                .actions
                .iter()
                .position(|(id, _)| *id == default)
                .unwrap_or(0);
        }
        Ok(())
    }

    fn append(&mut self, data: &Value) -> Result<(), WidgetError> {
        self.body.push_str(&display(data));
        Ok(())
    }

    fn lines(&self, width: u16, ctx: &Ctx) -> Vec<Line<'static>> {
        let mut out = self.text_lines(width);
        if let Some(line) = &self.written {
            out.extend(line.lines(width, ctx));
            return out;
        }
        if !self.actions.is_empty() {
            let mut spans = Vec::new();
            let mut used = 0;
            for (i, (_, label)) in self.actions.iter().enumerate() {
                let w = display_width(label) + 4;
                if used + w > width as usize && !spans.is_empty() {
                    out.push(Line::from(std::mem::take(&mut spans)));
                    used = 0;
                }
                spans.push(button(label, i == self.selected));
                spans.push(Span::raw("  "));
                used += w;
            }

            // the keys stand after the buttons, below them where the row has no room
            let hint = match self.actions.len() {
                1 => word("enter"),
                _ => word("←→ · enter"),
            };
            let hint = Span::styled(format!(" {hint}"), theme::muted());
            if used + hint.width() > width as usize {
                out.push(Line::from(std::mem::take(&mut spans)));
            }
            spans.push(hint);
            out.push(clip(Line::from(spans), width as usize));
        }
        out
    }

    fn focusable(&self) -> bool {
        !self.actions.is_empty()
    }

    fn cursor(&self, width: u16) -> Option<(u16, u16)> {
        let (row, col) = self.written.as_ref()?.cursor(width)?;
        Some((self.text_lines(width).len() as u16 + row, col))
    }

    fn on_input(&mut self, input: &Input, out: &mut Vec<Emit>) -> bool {
        if self.write(input, out) {
            return true;
        }
        let Input::Key { code, .. } = input else {
            return false;
        };
        let n = self.actions.len();
        if n == 0 {
            return false;
        }
        match code {
            KeyCode::Left if self.back => out.push(Emit::Close("back".into())),
            KeyCode::Left | KeyCode::BackTab => self.selected = (self.selected + n - 1) % n,
            KeyCode::Right | KeyCode::Tab => self.selected = (self.selected + 1) % n,
            // past the first and the last button the keys leave the card
            KeyCode::Up if self.selected > 0 => self.selected -= 1,
            KeyCode::Down if self.selected + 1 < n => self.selected += 1,
            KeyCode::Enter => self.choose(self.selected, out),
            KeyCode::Char(c @ '1'..='9') if ((*c as u8 - b'1') as usize) < n => {
                self.choose((*c as u8 - b'1') as usize, out)
            }
            _ => return false,
        }
        true
    }

    fn on_mouse(&mut self, m: &Mouse, out: &mut Vec<Emit>) -> bool {
        if m.act != MouseAct::Click || self.written.is_some() {
            return false;
        }
        let Some(row) = (m.row as usize).checked_sub(self.text_lines(m.width).len()) else {
            return false;
        };
        let col = m.col as usize;
        let spots = self.button_spots(m.width);
        let hit = spots
            .iter()
            .position(|(r, a, b)| *r == row && (*a..*b).contains(&col));
        let Some(i) = hit else {
            return false;
        };
        self.selected = i;
        self.choose(i, out);
        true
    }

    fn docked(&self) -> bool {
        self.dock
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

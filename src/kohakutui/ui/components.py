"""Component specs: plain dataclasses that describe one node and become ``create`` ops.

A spec holds only props. ``Node.add(spec)`` turns it into ops (containers also emit their
children) and returns a handle to the created node.
"""

import dataclasses
from collections.abc import Callable
import io
import os
from dataclasses import dataclass, field
from typing import Any, ClassVar

from kohakutui import _rs

try:  # optional: only Image.from_file needs it
    from PIL import Image as PILImage
except ImportError:  # pragma: no cover - depends on the environment
    PILImage = None


@dataclass
class Component:
    """Base of every spec: a kind name plus the props the engine reads.

    ``background`` puts the node on a layer: a colour role (``"surface"``, ``"raised"``), a
    palette name or ``#rrggbb`` behind its whole width, under anything with its own background.
    ``about`` is for a dialog with ``dock="input"``: what it is about in a few words, such as the
    command it asks to run. It stands in the upper line of the box whenever the node that says
    so, ``about_node`` (its id), does not begin in sight; without that node always.
    ``key`` names the node in what ``Node.draw`` draws, and is the ``key`` of its events.
    ``feed`` is data appended to it piece by piece (the points of a ``Chart``, the lines of a
    ``Log``): drawn again with more of it, only the new pieces are sent.
    """

    kind: ClassVar[str] = ""
    background: str | None = field(default=None, kw_only=True)
    about: str | None = field(default=None, kw_only=True)
    about_node: int | None = field(default=None, kw_only=True)
    key: Any = field(default=None, kw_only=True)
    feed: list[Any] | None = field(default=None, kw_only=True)

    def props(self) -> dict[str, Any]:
        """The props dict sent to the engine; unset (None) props are left out."""
        out = {}
        for f in dataclasses.fields(self):
            if f.name in ("children", "key", "feed"):
                continue
            value = getattr(self, f.name)
            if value is not None:
                out[f.name] = value
        return out

    def to_ops(
        self,
        new_id: Callable[[], int],
        parent: int,
        index: int | None = None,
        node_id: int | None = None,
    ) -> list[dict[str, Any]]:
        """``create`` ops for this spec and its children, the spec's own op first."""
        own = node_id if node_id is not None else new_id()
        ops = [
            {
                "op": "create",
                "id": own,
                "kind": self.kind,
                "parent": parent,
                "index": index,
                "props": self.props(),
            }
        ]
        ops.extend({"op": "append", "id": own, "data": d} for d in self.feed or [])
        for child in getattr(self, "children", None) or []:
            ops.extend(child.to_ops(new_id, own))
        return ops


@dataclass
class Text(Component):
    """Wrapped text in one style; ``append`` adds text. With ``link`` the whole text is a
    hyperlink to that URL (http, https, mailto or file).

    ``spans`` are drawn instead of ``value``: strings, or ``{"text", "tone", "bold", "italic",
    "dim", "link", "background"}``. ``hang`` indents every row after the first; ``code=True``
    wraps every line as one of code or of a diff, its later rows further in than the line.
    """

    kind: ClassVar[str] = "text"
    value: str = ""
    tone: str | None = None
    bold: bool | None = None
    dim: bool | None = None
    italic: bool | None = None
    link: str | None = None
    spans: list[Any] | None = None
    hang: int | None = None
    code: bool | None = None


@dataclass
class Markdown(Component):
    """Markdown; with ``streaming=True``, ``append`` streams source in line by line."""

    kind: ClassVar[str] = "markdown"
    source: str = ""
    streaming: bool = False


@dataclass
class Code(Component):
    """Monospace text behind a gutter; ``lang`` sets keywords and comments apart, ``max_lines``
    keeps only the tail."""

    kind: ClassVar[str] = "code"
    value: str = ""
    lang: str | None = None
    max_lines: int | None = None


@dataclass
class Log(Component):
    """A scrolling log: ``\\n`` ends a line, ``\\r`` rewrites the current one."""

    kind: ClassVar[str] = "log"
    title: str | None = None
    max_lines: int | None = None
    height: int | None = None


@dataclass
class Status(Component):
    """A spinner with a label and elapsed time."""

    kind: ClassVar[str] = "status"
    label: str = ""
    spinner: bool = True
    tone: str | None = None


@dataclass
class Progress(Component):
    """A bar with value/total, rate and ETA; ``append(n)`` sets the value.

    ``still=True``: a share rather than work under way, so no rate or ETA, and a line of at
    most 40 columns. ``tone`` colours the filled part.
    """

    kind: ClassVar[str] = "progress"
    value: float = 0
    total: float | None = None
    label: str = ""
    unit: str | None = None
    tone: str | None = None
    still: bool | None = None


@dataclass
class Sparkline(Component):
    """A one-line chart of recent values; ``append`` takes a number or a list. NaN is a gap."""

    kind: ClassVar[str] = "sparkline"
    label: str = ""
    values: list[float] | None = None
    max_points: int | None = None
    digits: int | None = None


@dataclass
class Chart(Component):
    """A multi-row line chart over the whole run, downsampled to the width.

    ``append`` takes a number or a list (one series named after ``label``), or a dict
    ``{"loss": 0.41, "ema": 0.43}`` to feed several series at once. NaN leaves a gap.

    ``mode="area"`` fills what is under each line, read from zero unless ``y_min`` says else.
    ``mode="scatter"`` draws points instead: ``append`` takes ``[x, y]``, a list of them, or
    ``{"series": points}``. ``labels`` are written along the x axis; ``end_labels`` puts each
    series' name and last value at the end of its line instead of in the legend; ``colors`` is
    ``"theme"`` or a list of tones (default: the terminal's own colours).
    """

    kind: ClassVar[str] = "chart"
    label: str = ""
    height: int | None = None
    unit: str | None = None
    digits: int | None = None
    y_min: float | None = None
    y_max: float | None = None
    max_points: int | None = None
    mode: str | None = None
    labels: list[str] | None = None
    end_labels: bool | None = None
    colors: str | list[str] | None = None


@dataclass
class KV(Component):
    """Aligned label/value rows, from ``[{"label", "value"}]`` or a dict."""

    kind: ClassVar[str] = "kv"
    fields: list[dict[str, Any]] | dict[str, Any] = field(default_factory=list)


@dataclass
class Table(Component):
    """Rows under a header; rows are lists or dicts keyed by column key.

    A column is a key or ``{"key", "label", "align"}`` (``"right"`` for numbers).
    ``borders=False`` leaves blanks between columns. ``sortable`` makes the header focusable:
    ``select`` carries the chosen column's key, and ``sorted`` (``{"key", "desc"}``) marks the
    column the rows are sorted by.
    """

    kind: ClassVar[str] = "table"
    columns: list[Any] = field(default_factory=list)
    rows: list[Any] = field(default_factory=list)
    max_rows: int | None = None
    borders: bool | None = None
    sortable: bool | None = None
    sorted: dict[str, Any] | None = None


@dataclass
class Divider(Component):
    """A horizontal rule with an optional label: written into it, or with ``heading`` before
    it in bold."""

    kind: ClassVar[str] = "divider"
    label: str | None = None
    heading: bool | None = None


@dataclass
class Footer(Component):
    """One status line: ``left`` text and ``right`` text aligned to the edge."""

    kind: ClassVar[str] = "footer"
    left: str = ""
    right: str = ""


@dataclass
class Hints(Component):
    """One line of the keys that work now, each with its word: the commands of
    ``App.commands`` that have a ``hint`` and are valid where the keys are, as many as fit.

    ``right`` names the commands that stand at the right end (``True``: all of them), ``keep``
    those that stay longest when there is too little room. ``look="plain"`` writes the keys as
    their words, not bold.
    """

    kind: ClassVar[str] = "hints"
    right: bool | list[str] | tuple[str, ...] | None = None
    keep: list[str] | tuple[str, ...] | None = None
    look: str | None = None


@dataclass
class Stack(Component):
    """A vertical container with an optional title and blank-line ``gap``.

    ``tab_order="newest"`` makes tab enter the last child first, then the ones before it; a
    ``Document`` and the regions (``app.transcript.update(tab_order=…)``) take it too.
    ``align_labels=True`` gives every ``Field`` directly in it one label column.
    """

    kind: ClassVar[str] = "stack"
    children: list[Component] = field(default_factory=list)
    title: str | None = None
    gap: int | None = None
    tab_order: str | None = None
    align_labels: bool | None = None


@dataclass
class Frame(Component):
    """Children behind a left edge, under a rule with ``title`` and at its right end ``note``
    (left out where both do not fit); the right side stays open.

    ``tone`` colours the edge, ``note_tone`` the note, so a form can show that it takes keys
    and what gives it them. ``align_labels=True`` gives every ``Field`` directly in it one
    label column. ``bar=True`` draws only a bar at the left in ``tone``, the title above the
    children (a note, a quote).
    """

    kind: ClassVar[str] = "frame"
    children: list[Component] = field(default_factory=list)
    title: str | None = None
    note: str | None = None
    tone: str | None = None
    note_tone: str | None = None
    align_labels: bool | None = None
    bar: bool | None = None


@dataclass
class Cell(Component):
    """A transcript entry: role icon, optional title, status, indented children.

    ``stream_flush=True`` lets a streaming ``Markdown`` last child reach scrollback line by line
    before the cell seals. ``trailer`` is printed under the cell when it seals. A titled cell
    with ``collapsed=True`` folds to its header and a ``summary`` line; ctrl+o, a click or
    keyboard navigation (ctrl+↑) in full screen opens it. ``summary=""`` leaves the line out, and
    ``icon=""`` the icon.

    ``batch=n`` makes the cell a group of child cells: invisible below n children, from n on one
    folded header with the count, member names and status counts, opening to the members. The
    title is the noun: ``Cell(batch=3, title="tool calls")`` reads "5 tool calls", an untitled
    group "5 items". Its ``summary`` stands in place of the member names.

    ``actions=[{"key": "c", "label": "copy", "value": "copy"}]`` lets full-screen navigation
    (ctrl+↑, or a click on the cell) stop on it; its keys send an ``action`` event with that
    name and the cell's id as ``focus``.
    """

    kind: ClassVar[str] = "cell"
    role: str = "system"
    children: list[Component] = field(default_factory=list)
    title: str | None = None
    status: str | None = None
    trailer: str | None = None
    stream_flush: bool | None = None
    icon: str | None = None
    collapsed: bool | None = None
    summary: str | None = None
    tone: str | None = None
    detail: str | None = None
    batch: int | None = None
    actions: list[dict] | None = None


@dataclass
class Scroll(Component):
    """Children seen through a window of ``height`` rows (0: all); ↑↓, pgup/pgdn, home/end and the
    wheel scroll it, and at the bottom it follows new lines. ``keys`` maps characters to actions
    (``{"k": "stop"}``): pressing one emits ``select`` with the action. ``top=True`` opens it at
    the first line, for a text to read. Takes ``dock="input"`` as a dialog; esc closes it then.
    """

    kind: ClassVar[str] = "scroll"
    children: list[Component] = field(default_factory=list)
    title: str | None = None
    height: int | None = None
    keys: dict[str, str] | None = None
    top: bool | None = None
    dock: str | None = None


@dataclass
class Composer(Component):
    """The chat input: history, multi-line editing, a slash-command popup. Emits ``submit``.

    ``boxed=True`` draws it inside a rounded border, with ``title`` at the left of its top edge
    and ``title_right`` at the right (left out where both do not fit). ``rich_submit=True`` makes ``submit`` carry
    ``{"text": ..., "now": bool}``, ``now`` set by ctrl+enter. ctrl+r searches the history.

    Opt-in, each emitting ``change`` with one key:

    * ``triggers`` (``["@"]``): a word starting with one emits ``{"complete": {"trigger",
      "query"}}``; answer by updating ``suggestions`` (``[{"label", "value", "detail"}]``).
      Tab / enter puts the value in place; a value ending in ``/`` keeps completing. Esc
      closes the popup and emits ``{"dismissed": "suggestions"}`` (``"commands"`` for theirs).
    * ``fold_paste``: a paste over this many lines shows as ``[Pasted text #n +L lines]``;
      ``submit`` carries the whole text.
    * ``modes`` (``[{"prefix": "!", "label": "shell"}]``): text starting with a prefix colours
      the prompt and names the mode on the box.
    * ``attachments`` (labels): chips above the text; backspace in an empty input emits
      ``{"detach": index}`` for the last one.
    * ``report_draft``: ``{"draft": text}`` whenever the text changes (not for a ``value``
      set by the app), to keep a draft per conversation.
    * ``report_enter``: ``{"enter": "empty"}`` for enter with nothing written.
    * ``gives_way``, set together with ``value``: a message you suggest, which stands
      selected. Enter sends it, the first letter or paste takes its place, backspace empties
      it, any other key makes it the user's own text.
    * ctrl+g emits ``{"edit": text}``: open it in an editor (``App.edit_text``) and set
      ``value`` to the result.
    """

    kind: ClassVar[str] = "composer"
    placeholder: str | None = None
    boxed: bool | None = None
    rich_submit: bool | None = None
    history: list[str] | None = None
    commands: list[Any] | None = None
    value: str | None = None
    gives_way: bool | None = None
    triggers: list[str] | None = None
    suggestions: list[Any] | None = None
    fold_paste: int | None = None
    report_draft: bool | None = None
    report_enter: bool | None = None
    modes: list[dict] | None = None
    attachments: list[str] | None = None
    title: str | None = None
    title_right: str | None = None


@dataclass
class Picker(Component):
    """A fuzzy-filtered list; items are strings or ``{"label", "value", "detail"}``.

    Enter or a click selects; the wheel moves. With ``back=True``, ← closes it with reason
    ``"back"`` (one level up in a stack of dialogs). An item may also carry ``group`` (a section
    header; the filter matches ``group/label``), ``current`` (✓, the list opens on it),
    ``available=False`` (dimmed) and ``choices``: ``[[name, [options]], …]`` with an initial
    ``chosen`` ``{name: option}``; selecting such a row gives
    ``{"value": ..., "choices": {...}}``. The highlighted row shows a ``detail`` that is too
    long for it in full, wrapped below. ``words`` find an item without being shown (each typed
    word anywhere in them); ``more="rename, delete"`` offers that on →, which gives
    ``{"value": ..., "more": True}``.

    ``multi=True`` puts ☐/☑ on the rows (an item may start ``checked``): space ticks, and the
    answer is the list of ticked values in item order (the highlighted one when none is).

    Keys act on one focused area: the sections (``sidebar=True`` turns groups into a category
    column, a tab row when narrow), the list, or the highlighted row's options. ←/→ (or tab /
    shift+tab) move the focus across them, ↑↓ act on the focused one (section, item, option
    value; past the end they go round), enter selects, typing filters. ``dock="input"`` (every dialog kind) draws the
    dialog where the input box is, in both modes, instead of over the content.
    ``report_filter=True`` sends ``change`` with ``{"filter": text}`` as it is typed. ``esc``
    is what the hint says esc does, instead of "cancel". ``compare=True`` is for choices to
    weigh against each other: as many as can be are in sight at once, whole where there are
    rows to spare and side by side (←/→ move too) where there are not.
    """

    kind: ClassVar[str] = "picker"
    items: list[Any] = field(default_factory=list)
    title: str | None = None
    placeholder: str | None = None
    max_visible: int | None = None
    back: bool | None = None
    sidebar: bool | None = None
    dock: str | None = None
    multi: bool | None = None
    section: str | None = None
    report_filter: bool | None = None
    esc: str | None = None
    compare: bool | None = None


@dataclass
class Confirm(Component):
    """A yes/no question; submits a bool."""

    kind: ClassVar[str] = "confirm"
    question: str = ""
    default: bool | None = None
    yes: str | None = None
    no: str | None = None
    dock: str | None = None


@dataclass
class Prompt(Component):
    """A question with a text answer; submits the text. ``esc`` is what the hint says esc does,
    instead of "cancel". ``report_draft=True`` sends ``change`` with ``{"draft": text}``
    whenever the text changes, so that what was typed outlives a dialog that is closed.
    With ``marked=True`` the ``value`` stands selected: what is typed or pasted takes its
    place, and an arrow key goes into it to change it.
    """

    kind: ClassVar[str] = "prompt"
    question: str = ""
    placeholder: str | None = None
    multiline: bool | None = None
    value: str | None = None
    dock: str | None = None
    secret: bool | None = None
    esc: str | None = None
    report_draft: bool | None = None
    marked: bool | None = None


@dataclass
class Card(Component):
    """A titled Markdown body with action buttons; choosing one (enter, its digit or a click)
    selects its id; ←/→, ↑↓ and tab move between them. ``default`` is the id highlighted at
    first (else the first action). With ``back=True``, ← closes it with reason ``"back"``.
    With ``words=True`` it also takes an answer in words: typing or pasting opens a line in
    place of the buttons, enter submits its text, ``change`` carries it as
    ``{"draft": text}``, and ``esc`` is what its hint says esc does."""

    kind: ClassVar[str] = "card"
    title: str | None = None
    body: str = ""
    actions: list[Any] | None = None
    default: str | None = None
    back: bool | None = None
    words: bool | None = None
    esc: str | None = None
    dock: str | None = None


@dataclass
class Button(Component):
    """One focusable line (↓ from the input reaches it); enter, space or a click selects it.

    ``select`` carries ``value`` (the label when unset). ``hint`` follows the label while not
    focused, ``focused_hint`` while focused. With ``segments`` (``[{"label", "value"}]``) it is
    several buttons in one row: ←/→ choose one while focused, and ``select`` carries that
    segment's value and index. ``tone`` colours what is not focused; ``separator`` stands
    between segments (default: a dot) and keeps the row's widths while it is focused.
    """

    kind: ClassVar[str] = "button"
    label: str = ""
    value: Any = None
    hint: str | None = None
    focused_hint: str | None = None
    segments: list[Any] | None = None
    tone: str | None = None
    separator: str | None = None


@dataclass
class Field(Component):
    """One form control on one line; focusable wherever it is, also in an open transcript cell.

    ``control``: ``slider`` / ``number`` (←/→ step by ``step`` within ``min``/``max``,
    pgup/pgdn ten steps; a number also takes typed digits), ``select`` / ``radio`` (←/→ choose
    one of ``options``: strings or ``{"label", "value"}``), ``toggle`` / ``checkbox`` (space
    flips), ``rating`` (←/→, 0 to ``max``, default 5), ``text`` / ``date`` (an editable line,
    ``placeholder`` while empty). Every change emits ``change`` with the new value; enter in a
    text field also emits ``submit``. Echoing the value back with ``update(value=…)`` is safe:
    an echo of a value the field sent itself is ignored. Esc gives the keys back to the input.
    """

    kind: ClassVar[str] = "field"
    control: str = "text"
    label: str = ""
    value: Any = None
    options: list[Any] | None = None
    min: float | None = None
    max: float | None = None
    step: float | None = None
    placeholder: str | None = None
    disabled: bool | None = None


@dataclass
class Columns(Component):
    """Children side by side, ``count`` per row (0: all in one row), ``gap`` columns apart.

    Where a column would be narrower than ``min_width`` the children stack instead. With
    ``pack`` every child keeps its own width (a row of badges) and the row wraps when full.
    ``rule`` draws a thin line between the columns.
    """

    kind: ClassVar[str] = "columns"
    children: list[Component] = field(default_factory=list)
    count: int | None = None
    gap: int | None = None
    min_width: int | None = None
    pack: bool | None = None
    rule: bool | None = None


@dataclass
class Tabs(Component):
    """A row of ``labels`` over its children (one pane each); only pane ``active`` is drawn.

    Focusable: ←/→ or a click on a label switch, emitting ``change`` with the new index.
    """

    kind: ClassVar[str] = "tabs"
    children: list[Component] = field(default_factory=list)
    labels: list[str] = field(default_factory=list)
    active: int = 0


@dataclass
class Bars(Component):
    """Horizontal bars, one row per label (one per label and series when several series).

    ``series`` is ``[{"name", "data"}]``. ``stacked`` draws the series as segments of one bar;
    ``max`` fixes the full length (a gauge, shown as "value / max"); ``percent`` writes each
    value as its share of the total (a pie as bars). ``digits`` defaults to none for whole
    numbers, else two. ``gap`` leaves blank rows between one label and the next; ``colors`` is
    ``"theme"`` or a list of tones, one per series (default: the terminal's own colours).
    """

    kind: ClassVar[str] = "bars"
    labels: list[str] = field(default_factory=list)
    series: list[Any] = field(default_factory=list)
    stacked: bool | None = None
    percent: bool | None = None
    max: float | None = None
    digits: int | None = None
    gap: int | None = None
    colors: str | list[str] | None = None


@dataclass
class Heatmap(Component):
    """A grid of numbers, each cell shaded by where its value lies between the lowest and the
    highest (or ``min`` and ``max``).

    ``values`` is one list per row (``None`` leaves a cell empty). Values are written into the
    cells while they fit; ``show_values=False`` leaves them out. ``tone`` is the full shade.
    """

    kind: ClassVar[str] = "heatmap"
    columns: list[str] = field(default_factory=list)
    rows: list[str] = field(default_factory=list)
    values: list[list[float | None]] = field(default_factory=list)
    min: float | None = None
    max: float | None = None
    digits: int | None = None
    show_values: bool | None = None
    tone: str | None = None


@dataclass
class Document(Component):
    """A transcript of its own; create it with ``app.add_document()``."""

    kind: ClassVar[str] = "document"
    children: list[Component] = field(default_factory=list)
    tab_order: str | None = None


@dataclass
class Pane(Component):
    """A full-screen side column under ``app.panels``: ``side`` ``"left"`` or ``"right"``,
    ``width`` columns (at least ``min``), ``collapsed`` to a one-column strip, ``title`` on top,
    ``hidden`` not laid out at all.

    The user drags its divider, double-clicks it to collapse, clicks the strip to open, and
    with the keys inside it moves the divider with alt+←/→; each change is a ``pane`` event
    with ``width`` and ``collapsed``. Its direct children receive clicks; the wheel scrolls it.
    """

    kind: ClassVar[str] = "pane"
    children: list[Component] = field(default_factory=list)
    side: str | None = None
    width: int | None = None
    min: int | None = None
    collapsed: bool | None = None
    hidden: bool | None = None
    title: str | None = None


@dataclass
class TabStrip(Component):
    """A row of tabs: ``tabs`` as ``[{"label", "value", "dot", "badge", "closable"}]``
    (``dot`` a tone for a status dot, ``badge`` a count), ``active`` the open one.

    Click or ←/→ selects (``select`` with the value); ctrl+w or a middle click closes a
    closable tab (``close`` with its value as the reason). ``look="page"`` gives the active tab
    the page's own background and keeps the selection colours for a strip that has the keys.
    """

    kind: ClassVar[str] = "tabstrip"
    tabs: list[Any] = field(default_factory=list)
    active: int | None = None
    look: str | None = None


@dataclass
class Tree(Component):
    """An outline: ``items`` as ``[{"label", "value", "detail", "note", "icon", "tone", "open",
    "children"}]``. ``note`` is a word at the right end of the row. ↑↓ move, → opens, ← closes
    or steps out, enter or a click selects (``select`` with the value), a click on ▸ toggles.
    ``children: True`` (no list) can open and sends ``change`` with ``{"expand": value}`` so the
    app can fill it in. ``height`` keeps that many rows: they scroll with the cursor, and with
    the wheel without it; ``selected`` moves the cursor to a value. When ``items`` change, the
    cursor stays on its item. An item's ``icon_tone`` colours the icon alone.

    Opt-in: ``report_cursor`` sends ``change`` with ``{"cursor": value}`` when the user moves to
    another item (at most once per frame); ``keys`` (``{"s": "stop"}``) sends ``{"key": "stop",
    "value": value}``; ``detail_align="right"`` puts the details at the right edge;
    ``cursor_mark`` (``"›"``) marks the item the cursor is on, focused or not; ``label_min``
    cuts rows to fit with "…": that many cells of a label stay, the detail is cut first.
    """

    kind: ClassVar[str] = "tree"
    items: list[Any] = field(default_factory=list)
    height: int | None = None
    selected: str | None = None
    report_cursor: bool | None = None
    keys: dict[str, str] | None = None
    detail_align: str | None = None
    cursor_mark: str | None = None
    label_min: int | None = None


@dataclass
class Matrix(Component):
    """Who belongs to what: ``columns`` crossed by ``rows``, each row's cells joined by a line.

    Both are lists of strings or ``{"label", "value", "detail", "icon", "tone", "icon_tone"}``;
    a row also has ``cells`` (``{column value: glyph}``) and ``line`` (default ``"━"``). The
    arrows move over the cells, the rows' names and the columns' names. Enter, or a click where
    the cursor is, sends ``select`` with ``{"row": value, "column": value}``, ``None`` for the
    one the cursor is not on. Columns that do not fit scroll sideways with the cursor.

    ``report_cursor`` and ``keys`` work as in ``Tree``, with ``row`` and ``column`` in place of
    the value; ``selected`` (``{"row", "column"}``) moves the cursor; ``gap`` is the number of
    lines between rows (default 1).
    """

    kind: ClassVar[str] = "matrix"
    columns: list[Any] = field(default_factory=list)
    rows: list[Any] = field(default_factory=list)
    selected: dict[str, str | None] | None = None
    gap: int | None = None
    report_cursor: bool | None = None
    keys: dict[str, str] | None = None


@dataclass
class Diff(Component):
    """A file change as coloured lines with line numbers.

    ``text``: a unified diff; or ``old`` and ``new``, compared here with ``context`` unchanged
    lines around each change (default 3), numbered from ``start`` (a snippet's first line in
    its file). ``path`` titles it with the +added -removed counts;
    ``max_lines`` cuts a long diff with a "… N more lines" row.
    """

    kind: ClassVar[str] = "diff"
    text: str | None = None
    old: str | None = None
    new: str | None = None
    path: str | None = None
    context: int | None = None
    max_lines: int | None = None
    start: int | None = None


@dataclass
class Image(Component):
    """A picture: a real one where the terminal shows those (``app.terminal.pictures``), else in
    half blocks (two pixels per cell), on any colour terminal.

    ``png``: the bytes of a PNG file; ``pixels``: rows of ``"#rrggbb"`` (``""`` transparent) for
    the blocks, made of the PNG when left out. ``Image.from_file`` builds both. It takes at most
    ``width`` columns (without: one per pixel of ``pixels``, or 64) and scales down where there is
    less room. ``alt`` stands in where there is nothing to draw and is the caption with
    ``caption=True``.
    """

    kind: ClassVar[str] = "image"
    pixels: list[list[str]] | None = None
    alt: str | None = None
    caption: bool | None = None
    png: bytes | None = None
    width: int | None = None

    @classmethod
    def from_file(
        cls, source: Any, width: int = 64, alt: str | None = None, caption: bool = False
    ) -> "Image":
        """From a picture file (a path, bytes or a file object), ``width`` columns wide at most
        and never more than the picture has pixels. Every format but PNG needs Pillow; without
        it, or for a file it cannot read, the image is just its ``alt``."""
        name = alt if alt is not None else _source_name(source)
        made: dict[str, Any] = {}
        try:
            made = _drawn(_bytes(source), width)
        except Exception:
            pass
        return cls(alt=name, caption=caption or None, **made)


def _source_name(source: Any) -> str:
    if isinstance(source, (str, os.PathLike)):
        return os.path.basename(os.fspath(source))
    return "image"


PNG = b"\x89PNG\r\n\x1a\n"
# pixels a real picture has for each column it takes: the cells of a sharp screen have more
PIXELS_A_COLUMN = 12


def _bytes(source: Any) -> bytes:
    if isinstance(source, (bytes, bytearray)):
        return bytes(source)
    if isinstance(source, (str, os.PathLike)):
        with open(source, "rb") as file:
            return file.read()
    return source.read()


def _drawn(data: bytes, width: int) -> dict[str, Any]:
    """The props a picture is drawn from: the PNG only for a terminal that may show it."""
    if PILImage is None:
        return {"png": data, "width": width} if data.startswith(PNG) else {}
    with PILImage.open(io.BytesIO(data)) as opened:
        img = opened.convert("RGBA")
    made: dict[str, Any] = {"pixels": _pixels(img, width)}
    if _rs.shows_pictures() is not False:
        made["png"] = _png(img, width * PIXELS_A_COLUMN)
    return made


def _png(img: Any, width: int) -> bytes:
    w, h = img.size
    if w > width:
        img = img.resize((width, max(1, round(h * width / w))))
    out = io.BytesIO()
    img.save(out, "PNG", compress_level=1)
    return out.getvalue()


def _pixels(img: Any, width: int) -> list[list[str]]:
    w, h = img.size
    if w > width:
        # cells are about twice as tall as wide, and a cell holds two pixel rows: keep ratio
        img = img.resize((width, max(1, round(h * width / w))))
    out = []
    for y in range(img.size[1]):
        row = []
        for x in range(img.size[0]):
            r, g, b, a = img.getpixel((x, y))
            row.append("" if a < 128 else f"#{r:02x}{g:02x}{b:02x}")
        out.append(row)
    return out

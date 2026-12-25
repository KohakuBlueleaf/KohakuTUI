"""``App``: one terminal UI session, assembled from one mixin per concern."""

import os
from dataclasses import fields

from kohakutui import _rs
from kohakutui.app.areas import AreasMixin
from kohakutui.app.capture import CaptureMixin
from kohakutui.app.commands import CommandsMixin
from kohakutui.app.control import ControlMixin
from kohakutui.app.core import CoreMixin
from kohakutui.app.dialogs import DialogsMixin
from kohakutui.app.drawing import DrawingMixin
from kohakutui.app.terminal import Terminal
from kohakutui.ui.components import Document
from kohakutui.ui.node import Node

PANELS, OVERLAYS, DOCS = 4, 5, 6

THEMES = (
    "kohaku-dark",
    "kohaku-light",
    "terminal",
    "colorblind-dark",
    "colorblind-light",
    "solarized-dark",
    "solarized-light",
    "tokyo-night",
)


def _said(told: Terminal) -> dict[str, object]:
    """``told`` as the engine takes it: what follows from the rest is left out."""
    said = {f.name: getattr(told, f.name) for f in fields(told) if f.name != "light"}
    if told.background is None and told.light:
        said["background"] = "#ffffff"
    return {name: value for name, value in said.items() if value is not None}


class App(
    CoreMixin,
    ControlMixin,
    DrawingMixin,
    AreasMixin,
    CommandsMixin,
    DialogsMixin,
    CaptureMixin,
):
    """A terminal UI: describe the screen with nodes, react to events.

    ``mode`` is ``"inline"`` (finished output goes to scrollback) or ``"fullscreen"``; ctrl+t
    switches. ``backend`` is ``"auto"`` (the terminal, else plain stdout), ``"tty"``,
    ``"plain"`` or ``"test"`` (an emulated ``size`` screen). ``interrupt`` decides ctrl+c:
    ``"raise"`` (KeyboardInterrupt in the main thread), ``"signal"`` (SIGINT, Unix),
    ``"event"`` (only an ``interrupt`` event) or ``"exit"``; ``"auto"`` is signal on Unix and
    raise elsewhere. ``theme`` is a scheme from ``THEMES``, or ``"auto"`` for the Kohaku one that
    fits the terminal's background, and ``words`` a translation of ``WORDS`` (see ``set_words``),
    both applied at start. ``links`` is
    ``"auto"`` (OSC 8 hyperlinks on a terminal, ``text (url)`` on plain output), ``"osc8"`` or
    ``"text"`` (for terminals that drop OSC 8). With ``open_links``, a link clicked in full
    screen (a ``link`` event) opens in the browser: http, https and mailto only.

    ``answer_key`` opens the oldest dialog that arrived unasked (``run_dialog(grab=False)``).
    ``report_keys`` sends a ``keys`` event (its ``id``) each time keys go to another node.
    ``backlog`` bounds what is written at once when the transcript is shown inline again (from
    full screen, or another document) and at the stop: the newest cells, about that many lines,
    under ``backlog_note`` (``{n}``: how many were left out). None writes everything.

    ``pictures`` is how an ``Image`` is shown: ``"auto"`` (as the terminal can), ``"kitty"``,
    ``"iterm2"``, ``"sixel"`` or ``"blocks"``. ``told`` (test backend) is what the emulated
    terminal says of itself.
    """

    def __init__(
        self,
        *,
        mode: str = "inline",
        backend: str = "auto",
        size: tuple[int, int] | None = None,
        interrupt: str = "auto",
        max_fps: int = 60,
        theme: str | None = None,
        links: str = "auto",
        open_links: bool = True,
        answer_key: str = "f2",
        report_keys: bool = False,
        backlog: int | None = None,
        backlog_note: str | None = None,
        words: dict[str, str] | None = None,
        pictures: str = "auto",
        told: Terminal | None = None,
    ):
        if interrupt == "auto":
            interrupt = "signal" if os.name == "posix" else "raise"
        session = _rs._Session(
            backend=backend,
            mode=mode,
            size=size,
            interrupt=interrupt,
            max_fps=max_fps,
            links=links,
            answer_key=answer_key,
            report_keys=report_keys,
            backlog=backlog,
            backlog_note=backlog_note,
            pictures=pictures,
            terminal=_said(told) if told is not None else None,
        )
        self._init_core_state(
            session, raise_on_interrupt=interrupt == "raise", open_links=open_links
        )
        self._init_control_state()
        self._init_capture_state()
        self._init_drawing_state()
        self._init_areas_state()
        self._init_commands_state(answer_key)

        self.transcript = self.area("transcript")
        self.live = self.area("live")
        self.bottom = self.area("bottom")
        self.panels = Node(self, PANELS, "region")
        self.overlays = Node(self, OVERLAYS, "region")
        # full screen only: a row over the transcript, for a tab strip
        self.head = self.area("head")
        self._docs = Node(self, DOCS, "region")
        self._theme = theme
        self._words_at_start = words
        self._terminal: Terminal | None = None

    @property
    def terminal(self) -> Terminal | None:
        """What the terminal says it can do; None before the start."""
        return self._terminal

    def add_document(self) -> Node:
        """A further transcript (one per conversation): add cells to it like to
        ``app.transcript``; it is drawn, and inline reaches scrollback, while it is shown.
        """
        return self._docs.add(Document())

    def show_document(
        self, document: Node, note: str | None = None, top: bool = False
    ) -> None:
        """Shows ``document`` (or ``app.transcript``) where the transcript is. Full screen keeps
        each document's scroll; inline, its lines not yet in scrollback are written now, after
        ``note`` (a divider line that belongs to the switch, not to either document). With
        ``top`` (a page rather than a conversation) full screen first shows its top.
        """
        op: dict = {"op": "show_doc", "id": document.id}
        if note:
            op["note"] = note
        if top:
            op["top"] = True
        self.send([op])

    def start(self) -> "App":
        """Takes the terminal, starts the engine and the pump, and applies the theme and the words."""
        started = self.running
        super().start()
        if not started and self._terminal is None and self.running:
            self._terminal = Terminal(**self._session.terminal())
        if not started and self._theme:
            self.set_theme(self._theme)
        if not started and self._words_at_start is not None:
            self.set_words(self._words_at_start)
        return self

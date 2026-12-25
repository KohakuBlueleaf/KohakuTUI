"""Journey: every file of ``examples/`` runs as written, on the emulated terminal."""

import runpy
import sys
import threading
import time
from collections.abc import Iterator
from pathlib import Path

import pytest

import kohakutui
from kohakutui import App
from tests.conftest import until

EXAMPLES = Path(__file__).resolve().parents[2] / "examples"


class Played:
    """An example that runs on a thread, and what the user sees of it."""

    def __init__(self, monkeypatch: pytest.MonkeyPatch):
        self.patch = monkeypatch
        self.app: App | None = None
        self.thread: threading.Thread | None = None

    def start(self, name: str, size: tuple[int, int]) -> App:
        def headless(**kwargs) -> App:
            self.app = App(backend="test", size=size, interrupt="event", **kwargs)
            return self.app

        self.patch.setattr(kohakutui, "App", headless)
        self.patch.setattr(sys, "argv", [name])
        run = {"target": runpy.run_path, "args": (str(EXAMPLES / name),)}
        self.thread = threading.Thread(
            **run, kwargs={"run_name": "__main__"}, daemon=True
        )
        self.thread.start()
        while self.app is None or not self.app.running:
            assert self.thread.is_alive(), f"{name} ended before it began"
            time.sleep(0.01)
        return self.app

    def shows(self, *texts: str) -> bool:
        screen = "\n".join(self.app.screen())
        return all(text in screen for text in texts)

    def sees(self, *texts: str) -> None:
        until(self.app, lambda: self.shows(*texts), timeout=10)

    def misses(self, text: str) -> None:
        until(self.app, lambda: not self.shows(text), timeout=10)

    def leaves(self) -> None:
        self.app.inject({"key": "ctrl+q"})
        self.thread.join(timeout=10)
        assert not self.thread.is_alive(), "ctrl+q ends it"


@pytest.fixture
def play(monkeypatch: pytest.MonkeyPatch) -> Iterator[Played]:
    played = Played(monkeypatch)
    try:
        yield played
    finally:
        if played.app is not None:
            played.app.stop()


def test_the_chat_has_as_many_columns_as_fit_and_esc_stops_an_answer(play: Played):
    app = play.start("chat.py", (120, 30))
    play.sees("Chats", "Sourdough", "say something", "ctrl+q leave")
    assert not play.shows("esc stop"), "nothing to stop yet"
    app.inject({"resize": (90, 30)})
    play.misses("Sourdough")
    app.inject({"resize": (170, 30)})
    play.sees("Sourdough", "Running", "nothing")

    app.inject({"text": "hello"}, {"key": "enter"})
    play.sees("answering: hello", "esc stop")
    app.inject({"key": "esc"})
    play.sees("… stopped", "nothing")
    play.misses("esc stop")

    app.inject({"key": "f6"}, {"key": "down"})
    play.sees("r rename")
    app.inject({"key": "r"})
    play.sees("Sourdough (")
    app.inject({"key": "f1"})
    play.sees("Give the chat another name", "Find in the text")
    app.inject({"key": "esc"})
    play.misses("Find in the text")
    play.leaves()


def test_the_dashboard_draws_its_machine_anew(play: Played):
    app = play.start("dashboard.py", (120, 40))
    play.sees("step", "loss", "learning rate", "grad norm", "Machine", "gpu3", "img/s")
    play.sees("Events", "step 100: loss")
    app.inject({"resize": (90, 40)})
    play.misses("Machine")
    app.inject({"key": "q"})
    play.thread.join(timeout=10)
    assert not play.thread.is_alive(), "q ends it"


def test_the_list_and_its_detail_share_a_wide_window_and_take_turns_in_a_narrow_one(
    play: Played,
):
    app = play.start("files.py", (130, 30))
    play.sees("README.md", "dashboard.py", "A chat whose window", "Tags", "enter read")

    # what is written in a file's field is that file's
    app.inject({"key": "enter"})
    play.sees("esc back")
    app.inject({"text": "first"})
    play.sees("first")
    app.inject({"key": "esc"})
    play.sees("enter read")
    app.inject({"key": "down"})
    play.sees("A training monitor of areas")
    play.misses("first")
    app.inject({"key": "up"})
    play.sees("A chat whose window", "first")

    app.inject({"resize": (80, 30)})
    play.misses("A chat whose window")
    app.inject({"key": "enter"})
    play.sees("A chat whose window")
    assert not play.shows("README.md"), "the file is in place of the list"
    app.inject({"key": "esc"})
    play.misses("A chat whose window")

    app.inject({"key": "/"})
    play.sees("Find a file")
    app.inject({"text": "dash"}, {"key": "enter"})
    play.misses("Find a file")
    app.inject({"key": "enter"})
    play.sees("A training monitor of areas")
    play.leaves()

"""The help page and the list of commands, made from the table of ``App.commands``.

Both are dialogs on a thread of their own: the pump goes on meanwhile.
"""

import queue
import threading
from typing import TYPE_CHECKING, Any

from kohakutui.app.events import Event
from kohakutui.app.words import TITLES
from kohakutui.ui.components import Card, Picker

if TYPE_CHECKING:
    from kohakutui.app.app import App
    from kohakutui.app.commands import Commands


class HelpPages:
    """Opens them, one at a time, and asks for new keys."""

    titles = TITLES

    def __init__(self, app: "App", commands: "Commands"):
        self._app = app
        self._commands = commands
        self._open = threading.Lock()
        self._taken: queue.Queue[str | None] = queue.Queue()

    def open(self, help_page: bool, valid: list[str]) -> None:
        """Opens the help page, or else the list of the commands that are ``valid``."""
        page = self._help if help_page else lambda: self._list(valid)
        threading.Thread(target=self._one, args=(page,), daemon=True).start()

    def _one(self, page: Any) -> None:
        if self._open.acquire(blocking=False):
            try:
                page()
            finally:
                self._open.release()

    def _keys(self, name: str) -> str:
        commands = self._commands
        label = commands[name].label if name in commands else ""
        return ", ".join(commands.keys_of(name)) or label

    def _group(self, name: str) -> str:
        """The part of the help page a command is in: the places it is valid at."""
        app, commands = self._app, self._commands
        if name not in commands:
            return app.word("The screen")
        place = sorted(commands[name].place)
        return ", ".join(map(app.title_of_area, place)) or app.word("Everywhere")

    def _row(self, name: str) -> dict[str, Any]:
        """A command on the help page, with who else has its key."""
        word, commands = self._app.word, self._commands
        detail = self._keys(name) or word("no key")
        others = commands.taken(name)
        if others:
            wins = name in commands.changed
            note = "takes it from {title}" if wins else "taken by {title}"
            title = ", ".join(map(commands.title_of, others))
            detail = f"{detail} · {word(note).replace('{title}', title)}"
        row = {"label": commands.title_of(name), "value": name, "detail": detail}
        return {**row, "group": self._group(name)}

    def _help(self) -> None:
        app, commands = self._app, self._commands
        at = None
        while app.running:
            names = [c.name for c in commands] + commands.own()
            rows = [
                self._row(name) for name in sorted(names, key=self._group_first(names))
            ]
            for row in rows:
                if row["value"] == at:
                    row["current"] = True
            title = app.word("Keys")
            if commands.changeable:
                title = f"{title} · {app.word('enter: another key')}"
            at = app.run_dialog(Picker(items=rows, title=title, max_visible=20))
            if at is None or not commands.changeable:
                return
            if commands.keys_of(at) or not self._keys(at):
                self._change(at)

    def _group_first(self, names: list[str]) -> Any:
        groups = list(dict.fromkeys(map(self._group, names)))
        return lambda name: groups.index(self._group(name))

    def _change(self, name: str) -> None:
        """Takes the next key for ``name``."""
        app, commands = self._app, self._commands
        ask = app.word("{title}: press the new key")
        card = Card(
            title=ask.replace("{title}", commands.title_of(name)),
            body=app.word("esc leaves it as it is · backspace gives it its own again"),
            actions=[],
        )
        while not self._taken.empty():
            self._taken.get_nowait()
        node = app.overlays.add(card)
        app.send([{"op": "take_key"}])
        key = self._wait()
        node.remove()
        if key == "esc" or not app.running:
            return
        if key is None:
            app.notify(app.word("This key cannot be used"), level="warn")
            return
        commands.rebind({name: None if key == "backspace" else key})
        app.dispatcher.dispatch(Event("keys_changed", {"keys": commands.changed}))

    def _wait(self) -> str | None:
        while self._app.running:
            try:
                return self._taken.get(timeout=0.2)
            except queue.Empty:
                continue
        return None

    def key_taken(self, key: str | None) -> None:
        self._taken.put(key)

    def _list(self, valid: list[str]) -> None:
        app, commands = self._app, self._commands
        names = [n for n in valid if n != "ui.commands" and commands.can_run(n)]
        rows = [
            {"label": commands.title_of(n), "value": n, "detail": self._keys(n)}
            for n in names
        ]
        name = app.run_dialog(Picker(items=rows, title=app.word("Commands")))
        if name is not None:
            commands.run(name)

"""What an application can do, in one table: ``App.commands`` and ``App.flags``.

The engine gets the table and decides at each key which command it means; the last line
(``Hints``), the help page and the list of commands are made from the same table.
"""

import threading
from collections.abc import Callable, Iterator, Mapping
from dataclasses import dataclass
from typing import TYPE_CHECKING, Any

from kohakutui import _rs
from kohakutui.app.events import Event
from kohakutui.app.help import HelpPages

if TYPE_CHECKING:
    from kohakutui.app.app import App

OWN = {name: (key,) for name, key, _ in _rs.engine_commands()}
ENGINE_FLAGS = frozenset(_rs.engine_flags())
HELP, PALETTE, ANSWER = "ui.help", "ui.commands", "ui.answer"

Keys = str | tuple[str, ...] | list[str] | None


def _all(value: Any) -> tuple[str, ...]:
    if value is None:
        return ()
    return (value,) if isinstance(value, str) else tuple(value)


@dataclass(frozen=True)
class Command:
    """One thing the user can do: its name, a title for people, and its key.

    ``keys`` is one or several; ``"esc esc"`` is one key after another. ``where`` is the area
    (or areas) that must have the keys, ``when`` a condition over ``App.flags`` with ``and``,
    ``or``, ``not``: ``"busy and empty"``. The engine's own flags are ``writing``, ``empty``
    (nothing is written there), ``dialog``, ``selection`` and ``fullscreen``. With ``hint`` it
    is in ``Hints`` while it is valid; a dict gives the word by condition, the first that holds.
    ``label`` is how its key is written there; with a label and no ``keys`` it stands for what
    a control does by itself. ``run`` is called without arguments, on the pump thread as every
    callback; the event ``action`` with the name comes in any case.
    """

    name: str
    title: str = ""
    keys: Keys = None
    where: str | tuple[str, ...] | list[str] | None = None
    when: str = ""
    hint: str | Mapping[str, str] | None = None
    run: Callable[[], Any] | None = None
    label: str = ""

    @property
    def place(self) -> frozenset[str]:
        return frozenset(_all(self.where))

    @property
    def condition(self) -> str:
        return " ".join(self.when.replace("(", " ( ").replace(")", " ) ").split())

    @property
    def words(self) -> list[tuple[str, str]]:
        """The hint as (condition, word)."""
        if self.hint is None:
            return []
        if isinstance(self.hint, str):
            return [("", self.hint)]
        return list(self.hint.items())


class Flags(Mapping[str, bool]):
    """What is so at the moment, for the ``when`` of commands: ``app.flags["busy"] = True``."""

    def __init__(self, app: "App"):
        self._app = app
        self._set: dict[str, bool] = {}

    def __getitem__(self, name: str) -> bool:
        return self._set[name]

    def __iter__(self) -> Iterator[str]:
        return iter(self._set)

    def __len__(self) -> int:
        return len(self._set)

    def __setitem__(self, name: str, on: Any) -> None:
        self.update({name: on})

    def update(self, flags: Mapping[str, Any] | None = None, **more: Any) -> None:
        """Sets several at once."""
        new = {}
        for name, on in {**(flags or {}), **more}.items():
            if name in ENGINE_FLAGS:
                raise ValueError(f"the engine sets the flag {name!r} itself")
            if not name.isidentifier() or name in ("and", "or", "not"):
                raise ValueError(f"{name!r} cannot be the name of a flag")
            if self._set.get(name) is not bool(on):
                new[name] = bool(on)
        if new:
            self._set.update(new)
            self._app.send([{"op": "flags", "flags": new}])


class Commands:
    """The table. ``help`` (F1) and ``palette`` (ctrl+k) say whether those two are there, which
    they are once the application has a command; ``changeable`` whether the user can give a
    command another key on the help page.
    """

    def __init__(self, app: "App", answer_key: str):
        self._app = app
        self._lock = threading.RLock()
        self._list: dict[str, Command] = {}
        self._own = {**OWN, ANSWER: (answer_key,)}
        self._changed: dict[str, tuple[str, ...]] = {}
        self._help = True
        self._palette = True
        self.changeable = True
        self._pages = HelpPages(app, self)

    def __iter__(self) -> Iterator[Command]:
        return iter(list(self._list.values()))

    def __len__(self) -> int:
        return len(self._list)

    def __contains__(self, name: object) -> bool:
        return name in self._list

    def __getitem__(self, name: str) -> Command:
        return self._list[name]

    @property
    def help(self) -> bool:
        return self._help

    @help.setter
    def help(self, on: bool) -> None:
        self._help = bool(on)
        self._send()

    @property
    def palette(self) -> bool:
        return self._palette

    @palette.setter
    def palette(self, on: bool) -> None:
        self._palette = bool(on)
        self._send()

    def add(self, *commands: Command) -> None:
        """Adds commands. A ValueError says what is wrong with one, and then none is added: a
        key or condition that cannot be read, a flag ``App.flags`` does not have, the same key
        at the same place under the same condition as another."""
        with self._lock:
            table = dict(self._list)
            for c in commands:
                self._check(c, table)
                table[c.name] = c
            self._list = table
            self._send()

    def set(self, *commands: Command) -> None:
        """Makes these the whole table, in this order; what the user chose stays. The same
        table again costs nothing, and a ValueError changes nothing, as with ``add``."""
        with self._lock:
            if list(commands) == list(self._list.values()):
                return
            table: dict[str, Command] = {}
            for c in commands:
                self._check(c, table)
                table[c.name] = c
            self._list = table
            self._send()

    def remove(self, *names: str) -> None:
        """Takes commands out; names that are not there are left out."""
        with self._lock:
            for name in names:
                self._list.pop(name, None)
            self._send()

    def _check(self, c: Command, table: dict[str, Command]) -> None:
        if c.name in table or c.name in OWN:
            raise ValueError(f"there is a command {c.name!r} already")
        if not c.name:
            raise ValueError("a command has a name")
        conditions = [c.when, *(when for when, _ in c.words)]
        for flag in (f for when in conditions for f in _rs.check_when(when)):
            if flag not in ENGINE_FLAGS and flag not in self._app.flags:
                known = ", ".join(sorted({*self._app.flags, *ENGINE_FLAGS}))
                raise ValueError(
                    f"command {c.name!r}: there is no flag {flag!r} (there are {known}); "
                    f"say app.flags[{flag!r}] = False before"
                )
        for key in _all(c.keys):
            _rs.check_keys(key)
            for other in table.values():
                same = (other.place, other.condition) == (c.place, c.condition)
                if same and key.lower() in map(str.lower, _all(other.keys)):
                    raise ValueError(
                        f"{c.name!r} and {other.name!r} have the key {key} at the same place "
                        "and under the same condition"
                    )

    def rebind(self, keys: Mapping[str, Keys]) -> None:
        """Gives commands the keys the user chose, by name: also the engine's (``"ui.find"``).
        None gives one its own key back, ``()`` takes the key away. A name that is not in the
        table is kept for when it comes."""
        with self._lock:
            new = dict(self._changed)
            for name, chosen in keys.items():
                if chosen is None:
                    new.pop(name, None)
                    continue
                for key in _all(chosen):
                    _rs.check_keys(key)
                new[name] = _all(chosen)
            self._changed = new
            self._send()

    @property
    def changed(self) -> dict[str, list[str]]:
        """What the user chose, as ``rebind`` takes it: for a file."""
        return {name: list(keys) for name, keys in self._changed.items()}

    def keys_of(self, name: str) -> tuple[str, ...]:
        """The keys a command has now."""
        if name in self._changed:
            return self._changed[name]
        if name in self._own:
            return self._own[name]
        return _all(self._list[name].keys)

    def title_of(self, name: str) -> str:
        """What the help page calls a command."""
        if name in self._list:
            return self._list[name].title or name
        return self._app.word(self._pages.titles[name])

    def own(self) -> list[str]:
        """The engine's commands that are there."""
        hidden = {HELP: not self._help, PALETTE: not self._palette}
        return [name for name in self._own if not hidden.get(name)]

    def taken(self, name: str) -> list[str]:
        """The commands of the same place and condition that have one of its keys as well."""

        def at(other: str) -> tuple:
            c = self._list.get(other)
            return (c.place, c.condition) if c else (frozenset(), "")

        keys = {k.lower() for k in self.keys_of(name)}
        names = [
            n for n in [*self._list, *self.own()] if n != name and at(n) == at(name)
        ]
        return [n for n in names if keys & {k.lower() for k in self.keys_of(n)}]

    def can_run(self, name: str) -> bool:
        """Whether it is more than a label for what a control does."""
        c = self._list.get(name)
        return c is None or bool(c.run or not c.label or self.keys_of(name))

    def run(self, name: str) -> None:
        """Does what a command does, as if its key were pressed."""
        if name in self._own:
            self._app.send([{"op": "take_command", "name": name}])
            return
        self._call(name)
        self._app.dispatcher.dispatch(Event("action", {"name": name, "focus": None}))

    def _send(self) -> None:
        rows = []
        for c in self._list.values():
            row = {
                "name": c.name,
                "keys": list(self.keys_of(c.name)),
                "where": [self._app.area(name).id for name in sorted(c.place)],
                "when": c.when,
                "changed": c.name in self._changed,
            }
            if c.words:
                row["hint"] = c.words
            if c.label:
                row["label"] = c.label
            rows.append(row)
        for name in self.own():
            there = name in (HELP, PALETTE) and self._list
            if there or name in self._changed:
                keys = list(self.keys_of(name))
                rows.append(
                    {"name": name, "keys": keys, "changed": name in self._changed}
                )
        self._app.send([{"op": "commands", "rows": rows}])

    def handle(self, ev: Event) -> bool:
        """Does what an event of the engine asks for; True when nobody else is to see it."""
        if ev.kind == "key_taken":
            self._pages.key_taken(ev.data.get("key"))
            return True
        valid = ev.data.pop("valid", None)
        ev.data.pop("command", None)
        if ev.data["name"] in (HELP, PALETTE):
            self._pages.open(ev.data["name"] == HELP, valid or [])
            return True
        self._call(ev.data["name"])
        return False

    def _call(self, name: str) -> None:
        c = self._list.get(name)
        if c is not None and c.run is not None:
            self._app.dispatcher.guard(c.run)


class CommandsMixin:
    """``commands`` and ``flags``."""

    def _init_commands_state(self, answer_key: str) -> None:
        self.flags = Flags(self)
        self.commands = Commands(self, answer_key)

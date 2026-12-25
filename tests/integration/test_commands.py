"""Integration: ``App.commands`` and ``App.flags``, by the keys a user presses."""

from collections.abc import Iterator

import pytest

from kohakutui import WORDS, App, Area, Command, Composer, Hints, Row, Text, Tree
from tests.conftest import until


@pytest.fixture
def app() -> Iterator[App]:
    a = App(backend="test", size=(90, 40), mode="fullscreen", interrupt="event")
    a.layout = Row(Area("list", title="List", width=20), Area("main"))
    a.area("list").add(Tree(items=[{"label": "row", "value": "row"}]))
    a.area("main").add(Composer(placeholder="write"))
    a.area("main").add(Hints())
    with a:
        yield a


def shows(app: App, *texts: str) -> bool:
    screen = "\n".join(app.screen())
    return all(text in screen for text in texts)


def sees(app: App, *texts: str) -> None:
    until(app, lambda: shows(app, *texts))


def misses(app: App, text: str) -> None:
    until(app, lambda: not shows(app, text))


class Done:
    """The commands that ran, by the event ``action``."""

    def __init__(self, app: App):
        self.app = app
        self.names: list[str] = []
        app.on("action")(lambda ev: self.names.append(ev.name))

    def after(self, *keys: str) -> list[str]:
        """What the keys did."""
        self.names.clear()
        self.app.inject(*({"key": key} for key in keys), {"key": "f24"})
        until(self.app, lambda: "end" in self.names)
        return self.names[: self.names.index("end")]


def test_a_key_does_what_is_valid_where_the_keys_are(app: App):
    ran = []
    app.flags["busy"] = False
    app.commands.add(
        Command("end", keys="f24"),
        Command("send", keys="ctrl+s", when="not busy", hint="send"),
        Command("queue", keys="ctrl+s", when="busy", hint="queue"),
        Command("stop", keys="esc", when="busy and empty", hint="stop"),
        Command("back", keys="esc esc", hint="go back"),
        Command("drop", keys="d", where="list", hint="drop", run=lambda: ran.append(1)),
        Command("wipe", keys=("ctrl+d", "x"), hint="wipe"),
    )
    done = Done(app)
    app.area("main").focus()
    sees(app, "ctrl+s send", "esc esc go back")
    assert not shows(app, "stop") and not shows(app, "drop")
    assert done.after("ctrl+s") == ["send"]

    app.flags["busy"] = True
    sees(app, "ctrl+s queue", "esc stop")
    assert done.after("ctrl+s") == ["queue"]
    # a letter belongs to the text; with something written esc is not "stop"
    assert done.after("d", "x") == []
    sees(app, "dx")
    misses(app, "esc stop")
    assert "stop" not in done.after("esc", "ctrl+d")

    app.area("list").focus()
    sees(app, "d drop")
    assert done.after("d", "x") == ["drop", "wipe"]
    assert ran == [1]
    assert done.after("esc", "esc")[-1] == "back"


def test_the_table_refuses_what_cannot_be_meant(app: App):
    app.flags["busy"] = False
    app.commands.add(Command("stop", keys="esc", when="busy"))
    table = {
        "there is no flag 'bussy'": Command("a", keys="f2", when="bussy and empty"),
        "'b' and 'stop' have the key esc": Command("b", keys="esc", when="busy"),
        "there is a command 'stop'": Command("stop", keys="f3"),
        "ctrl\\+nope": Command("c", keys="ctrl+nope"),
        "and": Command("d", keys="f4", when="busy and"),
    }
    for words, command in table.items():
        with pytest.raises(ValueError, match=words):
            app.commands.add(Command("fine", keys="f5"), command)
    assert [c.name for c in app.commands] == ["stop"], "none of a wrong lot is added"
    app.commands.add(Command("b", keys="esc", when="not busy"))
    with pytest.raises(ValueError, match="'empty'"):
        app.flags["empty"] = True
    with pytest.raises(ValueError, match="'two words'"):
        app.flags["two words"] = True


def test_the_help_page_changes_a_key_and_marks_who_had_it(app: App):
    saved = []
    app.on("keys_changed")(lambda ev: saved.append(ev.keys))
    app.commands.add(
        Command("end", keys="f24"),
        Command("save", "Save the file", "ctrl+s", hint="save"),
        Command("open", "Open a file", "ctrl+p", hint="open"),
    )
    done = Done(app)
    app.inject({"key": "f1"})
    sees(app, "Save the file", "Open a file", "Find in the text")
    app.inject({"text": "save"}, {"key": "enter"})
    sees(app, "Save the file: press the new key")
    app.inject({"key": "ctrl+p"})
    sees(app, "takes it from Open a file", "taken by Save the file")
    assert saved == [{"save": ["ctrl+p"]}]
    app.inject({"key": "esc"})
    sees(app, "ctrl+p save")
    assert not shows(app, "ctrl+p open"), "a key that does nothing is not shown"
    assert done.after("ctrl+p", "ctrl+s") == ["save"]

    # its own again
    app.inject({"key": "f1"})
    sees(app, "Open a file")
    app.inject({"text": "save"}, {"key": "enter"})
    sees(app, "press the new key")
    app.inject({"key": "backspace"})
    sees(app, "Save the file  ctrl+s")
    assert not shows(app, "taken by")
    assert saved[-1] == {}
    app.inject({"key": "esc"})
    sees(app, "ctrl+s save", "ctrl+p open")


def test_what_the_user_chose_holds_for_the_engine_too(app: App):
    app.commands.rebind({"ui.find": "ctrl+g", "late": "ctrl+y"})
    app.commands.add(Command("end", keys="f24"), Command("late", keys="ctrl+l"))
    done = Done(app)
    assert done.after("ctrl+y") == ["late"]
    app.inject({"key": "ctrl+f"})
    app.sync()
    assert not shows(app, "find:")
    app.inject({"key": "ctrl+g"})
    sees(app, "find:")
    app.inject({"key": "esc"})
    assert app.commands.changed == {"ui.find": ["ctrl+g"], "late": ["ctrl+y"]}
    app.commands.rebind({"ui.find": None})
    app.inject({"key": "ctrl+f"})
    sees(app, "find:")


def test_the_list_of_commands_holds_the_valid_ones_and_runs_one(app: App):
    app.flags["busy"] = False
    app.commands.add(
        Command("end", keys="f24"),
        Command("stop", "Stop the answer", "esc", when="busy"),
        Command("save", "Save the file", "ctrl+s"),
    )
    done = Done(app)
    app.inject({"key": "ctrl+k"})
    sees(app, "Commands", "Save the file", "Find in the text")
    assert not shows(app, "Stop the answer")
    app.inject({"text": "save"}, {"key": "enter"})
    until(app, lambda: done.names == ["save"])
    misses(app, "Commands")
    app.inject({"key": "ctrl+k"})
    sees(app, "Commands")
    app.inject({"text": "all keys"}, {"key": "enter"})
    sees(app, "Keys", "Stop the answer")


def test_the_application_decides_on_both_pages_and_their_words(app: App):
    app.commands.help = False
    app.commands.palette = False
    app.commands.add(
        Command("end", keys="f24"),
        Command("mine", "Mine", "f1"),
        Command("list", "List", "ctrl+k"),
    )
    done = Done(app)
    assert done.after("f1", "ctrl+k") == ["mine", "list"], "its own pages take the keys"
    assert not shows(app, "Find in the text")

    app.commands.remove("mine", "list")
    app.commands.help = True
    app.commands.changeable = False
    words = {w: w.upper() for w in WORDS if "{" not in w}
    app.set_words(words)
    app.inject({"key": "f1"})
    sees(app, "KEYS", "FIND IN THE TEXT", "THE SCREEN")
    assert not shows(app, "ENTER: ANOTHER KEY")
    app.inject({"key": "enter"})
    misses(app, "FIND IN THE TEXT")
    app.area("main").add(Text("still here"))
    sees(app, "still here")

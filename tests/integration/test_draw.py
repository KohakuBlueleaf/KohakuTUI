"""Integration: ``Node.draw`` against a program that draws everything for the first time."""

import random

import pytest

from kohakutui import (
    App,
    Chart,
    Code,
    Field,
    KV,
    Log,
    Markdown,
    Progress,
    Stack,
    Text,
    Tree,
)
from tests.conftest import until

SIZE = (70, 60)


def headless() -> App:
    return App(backend="test", size=SIZE, mode="fullscreen", interrupt="event")


def some(rng: random.Random, depth: int, prefix: str = "") -> list:
    """A tree of a few kinds; about half of its nodes have a key."""
    out = []
    for n in rng.sample(range(8), rng.randint(0, 5)):
        # a key is always of one kind
        key = f"{prefix}{n}" if n % 2 else None
        match n % 8:
            case 0 | 1:
                words = "one two three four".split()[: rng.randint(1, 4)]
                tone = rng.choice([None, "danger"])
                out.append(Text(f"{n} {' '.join(words)}", tone=tone, key=key))
            case 2 | 3:
                # still: its speed would be another one each time
                done, still = rng.randint(0, 9), True
                out.append(
                    Progress(value=done, total=9, label=f"p{n}", still=still, key=key)
                )
            case 4 | 5:
                source = "a list:\n\n- first\n- second"[: rng.randint(4, 25)]
                out.append(Markdown(source, key=key))
            case _ if depth:
                inside = some(rng, depth - 1, f"{prefix}{n}." if key else prefix)
                out.append(Stack(children=inside, title=f"s{n}", key=key))
    if rng.random() < 0.3:
        out.insert(rng.randint(0, len(out)), None)
    return out


@pytest.mark.parametrize("seed", range(6))
def test_what_is_drawn_again_looks_as_if_drawn_for_the_first_time(seed: int):
    rng = random.Random(seed)
    errors = []
    with headless() as app:
        app.on("error")(errors.append)
        for step in range(25):
            tree = some(rng, 2)
            app.live.draw(tree)
            app.sync()
            with headless() as fresh:
                fresh.live.draw(tree)
                fresh.sync()
                assert app.screen_cells() == fresh.screen_cells(), (seed, step, tree)
    assert not errors


def test_the_same_key_keeps_what_the_user_did_wherever_it_goes():
    typed = []
    with headless() as app:
        app.on("change", key="name")(lambda ev: typed.append((ev.key, ev.value)))
        name = Field(key="name", label="Name", control="text", value="")
        rows = [{"label": f"row {n}", "value": f"{n}"} for n in range(5)]
        app.live.draw([name, Tree(key="rows", items=rows, cursor_mark="›")])
        app.inject({"key": "tab"}, {"text": "kohaku"})
        until(app, lambda: any("kohaku" in line for line in app.screen()))
        assert typed[-1] == ("name", "kohaku")

        # into a box, behind the list: still the same field, with the caret in it
        app.live.draw(
            [Tree(key="rows", items=rows[1:]), Stack(title="box", children=[name])]
        )
        app.inject({"text": "!"})
        until(app, lambda: any("kohaku!" in line for line in app.screen()))
        assert not any("row 0" in line for line in app.screen())

        # the program says another value: that is shown
        app.live.draw([Field(key="name", label="Name", control="text", value="new")])
        until(app, lambda: any("new" in line for line in app.screen()))
        assert not any("kohaku" in line for line in app.screen())

        # a key inside another key is another node
        form = [Field(key="name", label="Name", control="text", value="new")]
        app.live.draw(Stack(key="first", children=form))
        app.inject({"key": "tab"}, {"text": "er"})
        until(app, lambda: any("newer" in line for line in app.screen()))
        app.live.draw(Stack(key="second", children=form))
        until(app, lambda: not any("newer" in line for line in app.screen()))


def test_what_only_grew_is_appended_and_a_feed_may_begin_anew():
    with headless() as app:
        lines = ["one\n"]
        app.live.draw([Log(feed=lines, height=5), Code("a", key="code")])
        lines.append("two\n")
        app.live.draw([Log(feed=lines, height=5), Code("a = 1", key="code")])
        app.sync()
        shown = [line.strip() for line in app.screen() if line.strip()]
        assert shown == ["one", "two", "│ a = 1"]

        app.live.draw([Log(feed=["three\n"], height=5)])
        app.sync()
        assert [line.strip() for line in app.screen() if line.strip()] == ["three"]

        app.live.draw(
            Chart(label="loss", feed=[{"loss": 1.0}, {"loss": 9.0}], height=5)
        )
        app.live.draw(
            Chart(label="loss", feed=[{"loss": 1.0}, {"loss": 2.0}], height=5)
        )
        app.sync()
        assert not any("9" in line for line in app.screen())


def test_a_wrong_tree_names_the_key_and_draws_nothing():
    with headless() as app:
        app.live.draw([Text("first", key="a")])
        with pytest.raises(ValueError, match="'b' is there twice"):
            app.live.draw([Text("x", key="b"), Text("y", key="b")])
        with pytest.raises(ValueError, match="'a' was a text and cannot become a kv"):
            app.live.draw([Text("x", key="b"), KV(fields={}, key="a")])
        with pytest.raises(ValueError, match="components"):
            app.live.draw("first")
        app.sync()
        assert [line.strip() for line in app.screen() if line.strip()] == ["first"]
        app.live.draw(None or [])
        app.sync()
        assert not any(line.strip() for line in app.screen())


def test_the_node_with_a_key_is_found_as_long_as_it_is_there():
    with headless() as app:
        fields = [
            Field(key=n, label=n, control="text", value="") for n in ("one", "two")
        ]
        app.live.draw(Stack(children=fields))
        app.node("two").focus()
        app.inject({"text": "typed"})
        until(app, lambda: any("two" in r and "typed" in r for r in app.screen()))
        app.live.draw(Stack(children=fields[:1]))
        assert app.node("two") is None and app.node("one") is not None

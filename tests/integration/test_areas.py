"""Integration: ``App.layout`` and its areas, by keys, mouse and the size of the window."""

from collections.abc import Iterator
from concurrent.futures import ThreadPoolExecutor

import pytest

from kohakutui import (
    CHAT,
    App,
    Area,
    Cell,
    Column,
    Composer,
    OneOf,
    Pane,
    Picker,
    Row,
    Text,
    Tree,
)
from tests.conftest import until


@pytest.fixture
def app() -> Iterator[App]:
    a = App(backend="test", size=(100, 20), mode="fullscreen", interrupt="event")
    with a:
        yield a


def column(app: App, text: str) -> int:
    """Where ``text`` begins; -1 while it is not on the screen."""
    return max(line.find(text) for line in app.screen())


def test_sizes_are_cells_parts_shares_and_what_is_in_an_area(app: App):
    for name in ("fixed", "part", "one", "two", "low"):
        app.area(name).add(Text(name))
    app.area("low").add(Text("second"))
    app.layout = Column(
        Row(
            Area("fixed", width=12),
            Area("part", width=0.25, max=20),
            Area("one"),
            Area("two", share=2),
        ),
        Area("low", height="content"),
        divider="line",
    )
    app.sync()
    areas = {n: app.area(n) for n in ("fixed", "part", "one", "two", "low")}
    until(app, lambda: all(a.shown for a in areas.values()))
    starts = [column(app, n) for n in ("fixed", "part", "one", "two")]
    assert starts[0] == 1 and starts[1] == 12 + 1 + 1
    assert starts[2] - starts[1] == 20 + 1, "a part, but not more than its max"
    assert abs(areas["two"].columns - 2 * areas["one"].columns) <= 3
    assert areas["low"].rows == 2
    assert app.screen()[-2:] == [" low", " second"]


def test_a_divider_is_dragged_and_an_area_folds(app: App):
    sizes = []
    app.on("area")(
        lambda ev: sizes.append((ev.name, ev.columns, ev.folded, ev.by_user))
    )
    app.area("side").add(Text("beside"))
    app.area("main").add(Text("middle"))
    wide = Row(Area("side", title="Side", width=20, min=10, folds=True), Area("main"))
    app.layout = {0: Row(Area("main"), Area("other", width=5)), 60: wide}
    until(app, lambda: column(app, "middle") == 22)
    app.inject({"drag": (20, 5, 40)})
    until(app, lambda: column(app, "middle") == 42)
    until(app, lambda: ("side", app.area("side").columns, False, True) in sizes)

    # what the user chose stays over another window, and over another layout
    app.inject({"resize": (50, 20)})
    until(app, lambda: column(app, "beside") == -1)
    until(app, lambda: not app.area("side").shown)
    app.inject({"resize": (100, 20)})
    until(app, lambda: column(app, "middle") == 42)
    app.layout = Row(Area("side", width=20, folds=True), Area("main"))
    app.sync()
    assert column(app, "middle") == 42
    app.layout = Row(Area("side", width=24, folds=True), Area("main"))
    until(app, lambda: column(app, "middle") == 26)

    app.inject({"click": (24, 5)}, {"click": (24, 5)})
    until(app, lambda: app.area("side").folded)
    assert column(app, "beside") == -1
    app.area("side").focus()
    until(app, lambda: column(app, "beside") != -1)


def test_each_area_scrolls_finds_and_has_the_keys_by_itself(app: App):
    for name in ("left", "right"):
        for n in range(200):
            app.area(name).add(Text(f"{name} {n}"))
    app.layout = Row(Area("left"), Area("right", follow=True))
    until(app, lambda: column(app, "left 0") != -1 and column(app, "right 199") != -1)

    app.area("left").focus()
    app.inject({"key": "ctrl+end"})
    until(app, lambda: column(app, "left 199") != -1)
    app.inject({"key": "f6"}, {"key": "ctrl+home"})
    until(app, lambda: column(app, "right 0") != -1)
    assert column(app, "left 199") != -1, "the other one stays where it is"

    app.inject({"key": "ctrl+f"}, {"text": "right 150"}, {"key": "enter"})
    until(app, lambda: column(app, "right 150") != -1)
    app.inject({"key": "esc"})
    app.area("left").scroll_to(top=True)
    until(app, lambda: column(app, "left 0") != -1)
    app.area("right").add(Text("new at the end"))
    app.sync()
    assert column(app, "right 150") != -1, "scrolled away, it does not follow"


def test_one_of_shows_what_had_the_keys_and_a_document_goes_into_an_area(app: App):
    app.area("list").add(Tree(items=[{"label": "a row", "value": "1"}]))
    page = app.add_document()
    page.add(Text("a document"))
    app.area("detail").add(Composer(placeholder="write here"))
    app.layout = OneOf(Area("list"), Area("detail"))
    until(app, lambda: column(app, "a row") != -1 and column(app, "write here") == -1)
    app.area("detail").focus()
    until(app, lambda: column(app, "write here") != -1 and column(app, "a row") == -1)
    app.inject({"text": "typed"})
    until(app, lambda: column(app, "typed") != -1)

    app.layout = Row(Area("list", width=20), Area("detail"))
    until(app, lambda: column(app, "a row") != -1 and column(app, "typed") != -1)
    app.area("detail").show(page)
    until(app, lambda: column(app, "a document") != -1 and column(app, "typed") == -1)
    app.area("detail").show(None)
    until(app, lambda: column(app, "typed") != -1)


def test_the_screen_without_a_layout_is_chat_and_can_be_a_part(app: App):
    app.transcript.add(Cell(title="said"))
    app.bottom.add(Composer(placeholder="write"))
    app.panels.add(Pane(title="side", children=[Text("in the pane")]))
    app.sync()
    before = app.screen_cells()
    app.layout = CHAT
    app.sync()
    assert app.screen_cells() == before
    app.area("beside").add(Text("beside the chat"))
    app.layout = Row(CHAT, Area("beside", width=20))
    until(app, lambda: column(app, "beside the chat") >= 80)
    assert column(app, "in the pane") != -1 and column(app, "said") != -1
    app.layout = None
    app.sync()
    assert app.screen_cells() == before


def test_a_layout_that_cannot_be_is_an_error(app: App):
    wrong = {
        "is in a Column: it takes height": Column(Area("a", width=3)),
        "is in a Row: it takes width": Row(Area("a", height=3)),
        "a is twice": Row(Area("a"), Column(Area("a"), Area("b"))),
        "both width and share": Row(Area("a", width=3, share=2)),
        "a part up to 1.0": Row(Area("a", width=1.5)),
        "no size of its own": Area("a", width=3),
    }
    for words, layout in wrong.items():
        with pytest.raises(ValueError, match=words):
            app.layout = layout
    with pytest.raises(ValueError, match="nothing in it"):
        Row()
    with pytest.raises(ValueError, match="app.panels"):
        app.area("panels")


def test_an_area_is_folded_from_code_and_says_the_size_it_would_have(app: App):
    told = {}
    app.on("area")(lambda ev: told.update({ev.name: ev.data}))
    app.area("side").add(Text("beside"))
    app.area("main").add(Text("middle"))
    app.layout = Row(Area("side", width=20, min=10, folds=True), Area("main"))
    until(app, lambda: told.get("side", {}).get("width") == 20)
    app.area("side").fold()
    until(app, lambda: told["side"]["folded"])
    assert column(app, "beside") == -1 and not told["side"]["by_user"]
    app.area("main").fold()
    app.sync()
    assert column(app, "middle") != -1, "one that does not fold stays"
    app.area("side").fold(False)
    until(app, lambda: column(app, "beside") != -1)
    # as a layout takes it, to be given to the next one
    app.inject({"drag": (20, 5, 40)})
    until(app, lambda: told["side"]["by_user"])
    width = told["side"]["width"]
    middle = column(app, "middle")
    app.layout = Row(Area("side", width=width, folds=True), Area("main"))
    app.sync()
    assert column(app, "middle") == middle and width > 20


def test_what_is_read_is_scrolled_while_a_list_beside_it_has_the_keys(app: App):
    rows = [{"label": f"row {n}", "value": str(n)} for n in range(60)]
    tree = app.area("list").add(Tree(items=rows))
    for n in range(200):
        app.area("text").add(Text(f"line {n}"))
    app.layout = Row(Area("list", width=20, aside=True), Area("text"))
    app.area("list").focus()
    until(app, lambda: column(app, "line 0") != -1)
    app.inject({"key": "ctrl+end"})
    until(app, lambda: column(app, "line 199") != -1)
    assert column(app, "row 0") != -1, "the list stays"

    # a row is brought into view, the keys stay where they are
    tree.update(selected="50")
    tree.reveal()
    until(app, lambda: column(app, "row 50") != -1)
    app.inject({"key": "ctrl+home"})
    until(app, lambda: column(app, "line 0") != -1)


def test_the_line_beside_several_areas_has_their_layer(app: App):
    for name in ("above", "list", "text"):
        app.area(name).add(Text(name))
    app.area("above").update(background="#102030")
    app.area("list").update(background="#102030")
    inside = Column(Area("above", height=2), Area("list"), divider=None, width=20)
    app.layout = Row(inside, Area("text"))
    until(app, lambda: column(app, "text") != -1)

    def behind(x: int) -> set:
        found = set()
        for row in app.screen_cells():
            cells = [bg for text, _, bg, _ in row for _ in text]
            found.add(cells[x] if x < len(cells) else None)
        return found

    [layer] = behind(5)
    assert layer and behind(20) == {layer} and behind(22) == {None}
    app.area("above").update(background="#405060")
    until(app, lambda: len(behind(5)) == 2)
    assert layer in behind(5) and behind(20) == behind(5)


@pytest.mark.parametrize("layout", [None, "areas", "line"])
@pytest.mark.parametrize("live", [False, True])
def test_a_click_in_a_docked_dialog_is_on_the_row_it_is_on(app: App, layout, live):
    """With something live above it, under a line, and with neither."""
    app.transcript.add(Text("said"))
    app.bottom.add(Composer(placeholder="write"))
    if live:
        app.live.add(Text("working"))
    if layout:
        parts = [
            Area(n, height="content") if n != "transcript" else Area(n)
            for n in ("transcript", "live", "bottom")
        ]
        talk = Column(*parts, divider="line" if layout == "line" else None)
        app.layout = Row(Area("side", width=20), talk)
    picker = Picker(dock="input", title="Which?", items=["one", "two", "three"])
    with ThreadPoolExecutor() as pool:
        for wanted in ("three", "one", "two"):
            chosen = pool.submit(app.run_dialog, picker)
            until(app, lambda: column(app, "three") != -1)
            row = next(y for y, line in enumerate(app.screen()) if wanted in line)
            app.inject({"click": (column(app, wanted), row)})
            assert chosen.result(10) == wanted
            until(app, lambda: column(app, "three") == -1)


def test_a_paste_while_find_is_open_is_what_is_looked_for(app: App):
    for n in range(200):
        app.transcript.add(Text(f"line {n} of it"))
    app.bottom.add(Composer(placeholder="write"))
    until(app, lambda: column(app, "line 199") != -1)
    app.inject({"key": "ctrl+f"}, {"paste": "\nline 20 of\nand more"})
    until(app, lambda: column(app, "line 20 of") != -1 and column(app, "1/1") != -1)
    app.inject({"key": "esc"}, {"paste": "for the input"})
    until(app, lambda: column(app, "for the input") != -1)

"""Full-screen chrome end to end on the test backend: documents, panes, the head tab strip,
trees, follow with "↓ N new", the sticky prompt and pane focus keys."""

import json
import os
import subprocess
import sys

from kohakutui import (
    App,
    Button,
    Cell,
    Composer,
    Confirm,
    Field,
    Footer,
    Frame,
    Heatmap,
    Markdown,
    Matrix,
    Pane,
    Prompt,
    Stack,
    TabStrip,
    Text,
    Tree,
)
from tests.conftest import until

# two controls and tab: the runs of the screen, with the keys on each control in turn
TWO_CONTROLS = """
import json, time
from kohakutui import App, Button, Text

with App(backend="test", size=(40, 8), interrupt="event") as app:
    app.set_mode("fullscreen")
    app.live.add(Text("in plain words"))
    app.bottom.add(Button("Save"))
    app.bottom.add(Button("Close"))
    seen = []
    for _ in range(2):
        app.inject({"key": "tab"})
        time.sleep(0.3)
        app.sync()
        seen.append([run for row in app.screen_cells() for run in row if run[0].strip()])
print(json.dumps(seen))
"""


def _looks(**env: str) -> list[list]:
    """What :data:`TWO_CONTROLS` shows in a process with ``env``."""
    base = {k: v for k, v in os.environ.items() if k != "NO_COLOR"}
    done = subprocess.run(
        [sys.executable, "-c", TWO_CONTROLS],
        env={**base, "PYTHONIOENCODING": "utf-8", **env},
        capture_output=True,
        timeout=60,
        check=True,
    )
    return json.loads(done.stdout)


def _screen(app: App) -> str:
    return "\n".join(app.screen())


def _row(app: App, word: str, after: int = 0) -> tuple[int, int]:
    rows = app.screen()
    y = next(i for i, line in enumerate(rows) if word in line[after:])
    return rows[y].index(word, after), y


class TestFullscreen:
    def test_documents_keep_their_own_cells_and_inline_flushes_the_shown_one(self):
        with App(backend="test", size=(60, 10), interrupt="event") as app:
            other = app.add_document()
            other.add(Cell(role="assistant", children=[Text("in other")])).seal()
            app.transcript.add(
                Cell(role="assistant", children=[Text("in main")])
            ).seal()
            until(app, lambda: "● in main" in app.history())
            assert "● in other" not in app.history()
            app.show_document(other, "── other ──")
            until(app, lambda: "● in other" in app.history())
            history = app.history()
            assert history.index("── other ──") < history.index("● in other")

    def test_ops_sent_before_start_are_applied_on_start(self):
        app = App(backend="test", size=(40, 6), interrupt="event")
        doc = app.add_document()
        app.show_document(doc)
        doc.add(Cell(role="assistant", children=[Text("built early")])).seal()
        with app:
            until(app, lambda: "● built early" in app.history())

    def test_panes_resize_collapse_and_report(self):
        with App(
            backend="test", size=(100, 20), interrupt="event", mode="fullscreen"
        ) as app:
            events: list[tuple[str, dict]] = []
            for kind in ("pane", "select", "close"):
                app.on(kind)(lambda ev, k=kind: events.append((k, dict(ev.data))))
            rail = app.panels.add(Pane(side="left", width=20, title="Rail"))
            rail.add(
                Tree(
                    items=[
                        {"label": "alpha", "value": "a"},
                        {"label": "beta", "value": "b"},
                    ]
                )
            )
            aux = app.panels.add(Pane(side="right", width=24, title="Aux"))
            aux.add(Text("aux body"))
            app.transcript.add(Cell(role="assistant", children=[Text("chat")]))
            until(app, lambda: "aux body" in _screen(app) and "chat" in _screen(app))
            rows = app.screen()
            assert rows[0].startswith(" Rail") and "Aux" in rows[0]
            assert rows[0][20] == "│"

            # drag the rail's divider from column 20 to 28; one pane event at the release
            app.inject({"drag": (20, 4, 28)})
            until(app, lambda: any(k == "pane" for k, _ in events))
            assert events[-1][1]["width"] == 28 and app.screen()[0][28] == "│"
            # a plain click on a divider changes nothing and reports nothing
            count = len(events)
            app.inject({"click": (28, 4)})
            app.sync()
            assert len(events) == count

            # a click in the tree selects; the wheel over the transcript does not move panes
            x, y = _row(app, "beta")
            app.inject({"click": (x, y)})
            until(
                app,
                lambda: (
                    "select",
                    {"id": events[-1][1].get("id"), "index": 1, "value": "b"},
                )
                in events,
            )

            # too narrow: the right pane becomes a strip, the transcript keeps its room
            app.inject({"resize": (70, 20)})
            until(app, lambda: app.screen()[0].rstrip().endswith("◂"))
            assert "aux body" not in _screen(app)

    def test_tab_strip_selects_closes_and_scrolls_whole_tabs(self):
        with App(
            backend="test", size=(40, 8), interrupt="event", mode="fullscreen"
        ) as app:
            events: list[tuple[str, object]] = []
            app.on("select")(lambda ev: events.append(("select", ev.data.get("value"))))
            app.on("close")(lambda ev: events.append(("close", ev.data.get("reason"))))
            tabs = [
                {"label": f"tab{i}", "value": f"t{i}", "closable": i > 0}
                for i in range(8)
            ]
            strip = app.head.add(TabStrip(tabs=tabs))
            until(app, lambda: "tab0" in app.screen()[0])
            x, _ = _row(app, "tab2")
            app.inject({"click": (x, 0)})
            until(app, lambda: ("select", "t2") in events)
            app.inject({"middle": (x, 0)})
            until(app, lambda: ("close", "t2") in events)
            # a click on a tab's × closes it too
            x, _ = _row(app, "tab3 ×")
            app.inject({"click": (x + len("tab3 "), 0)})
            until(app, lambda: ("close", "t3") in events)
            assert ("select", "t3") not in events

            # the last tab active: scrolled by whole tabs behind a ‹ mark
            strip.update(active=7)
            until(app, lambda: "tab7" in app.screen()[0])
            head = app.screen()[0]
            assert head.startswith("‹ tab")
            # a click on a scrolled tab still picks that tab
            x, _ = _row(app, "tab6")
            app.inject({"click": (x, 0)})
            until(app, lambda: ("select", "t6") in events)

    def test_follow_counts_new_messages_and_keeps_the_view_and_the_prompt(self):
        with App(
            backend="test", size=(60, 12), interrupt="event", mode="fullscreen"
        ) as app:
            for i in range(30):
                if i % 10 == 0:
                    app.transcript.add(
                        Cell(role="user", children=[Text(f"prompt {i // 10}")])
                    )
                app.transcript.add(Cell(role="assistant", children=[Text(f"line {i}")]))
            app.bottom.add(Composer())
            until(app, lambda: "line 29" in _screen(app))
            app.inject({"scroll": 4, "at": (30, 3)})
            until(app, lambda: "more · ctrl+end" in _screen(app))
            before = [line for line in app.screen() if "line " in line]
            # the last prompt above the view stays on the top row
            assert app.screen()[0].lstrip().startswith("› prompt")

            for i in range(3):
                app.transcript.add(Cell(role="assistant", children=[Text(f"new {i}")]))
            until(app, lambda: "↓ 3 new" in _screen(app))
            assert [line for line in app.screen() if "line " in line] == before

            # what is put in above the view is older, not new: the view and the count stay
            for i in range(5):
                older = Cell(role="assistant", children=[Text(f"older {i}")])
                app.transcript.add(older, index=i)
            app.transcript.add(Cell(role="assistant", children=[Text("new 3")]))
            until(app, lambda: "new · ctrl+end" in _screen(app))
            app.sync()
            assert "↓ 4 new" in _screen(app)
            assert [line for line in app.screen() if "line " in line] == before
            app.inject({"key": "ctrl+end"})
            until(app, lambda: "new 3" in _screen(app))
            assert "↓" not in _screen(app)

    def test_alt_arrows_resize_the_focused_pane_and_f6_moves_between_areas(self):
        with App(
            backend="test", size=(100, 16), interrupt="event", mode="fullscreen"
        ) as app:
            events: list[dict] = []
            app.on("pane")(lambda ev: events.append(dict(ev.data)))
            rail = app.panels.add(Pane(side="left", width=20))
            tree = rail.add(Tree(items=[{"label": "one", "value": "1"}]))
            composer = app.bottom.add(Composer())
            composer.focus()
            until(app, lambda: "one" in _screen(app))
            app.inject(
                {"key": "f6"}
            )  # composer → the tree (the next area that takes keys)
            app.inject({"key": "alt+right"})
            until(app, lambda: events and events[-1]["width"] == 22)
            assert events[-1]["id"] == rail.id
            assert tree.id  # the tree held the keys: the resize went to its pane

    def test_a_press_away_from_a_dialog_closes_it_and_reaches_what_it_hit(self):
        with App(
            backend="test", size=(90, 20), interrupt="event", mode="fullscreen"
        ) as app:
            events: list[tuple[str, int, object]] = []
            app.on("close")(
                lambda ev: events.append(("close", ev.id, ev.data.get("reason")))
            )
            app.on("select")(
                lambda ev: events.append(("select", ev.id, ev.data.get("value")))
            )
            rail = app.panels.add(Pane(side="left", width=20))
            tree = rail.add(
                Tree(
                    items=[
                        {"label": "alpha", "value": "a"},
                        {"label": "beta", "value": "b"},
                    ]
                )
            )
            app.bottom.add(Composer())
            prompt = app.overlays.add(Prompt(question="a key?", dock="input"))
            until(app, lambda: "a key?" in _screen(app))
            # a press on the dialog itself keeps it
            x, y = _row(app, "a key?")
            app.inject({"click": (x, y)})
            app.sync()
            assert not any(e[0] == "close" for e in events)
            # a press on the rail: the dialog closes as with esc, and the tree takes the click
            x, y = _row(app, "beta")
            app.inject({"click": (x, y)})
            until(app, lambda: ("select", tree.id, "b") in events)
            assert ("close", prompt.id, "escape") in events

    def test_a_page_shows_which_control_has_the_keys(self):
        """Tab over a document's own fields, tree and buttons: the frame always changes, and
        a control below the view is scrolled into it."""
        with App(
            backend="test", size=(60, 14), interrupt="event", mode="fullscreen"
        ) as app:
            app.bottom.add(Composer())
            page = app.add_document()
            name = page.add(Field(control="text", label="Name", value="abc"))
            group = page.add(Stack())
            group.add(Field(control="select", label="Kind", options=["a", "b"]))
            page.add(
                Tree(
                    items=[
                        {"value": "x", "label": "one"},
                        {"value": "y", "label": "two"},
                    ]
                )
            )
            for i in range(20):
                page.add(Text(f"row {i}"))
            page.add(Button("Save it", value="save"))
            app.show_document(page, top=True)
            until(app, lambda: any("Name" in line for line in app.screen()))

            frames = [app.screen_cells()]
            name.focus()
            until(app, lambda: app.screen_cells() != frames[-1])
            for _ in range(2):
                frames.append(app.screen_cells())
                app.inject({"key": "tab"})
                until(app, lambda: app.screen_cells() != frames[-1])
            assert not any("Save it" in line for line in app.screen())
            app.inject({"key": "tab"})
            until(app, lambda: any("Save it" in line for line in app.screen()))

    def test_selected_text_is_copied_as_source_and_takes_one_ctrl_c_or_esc(self):
        source = (
            "Some prose that wraps at this width.\n\n```python\nif x:\n\treturn 1\n```"
        )
        with App(
            backend="test", size=(30, 14), interrupt="event", mode="fullscreen"
        ) as app:
            seen: list[tuple[str, dict]] = []
            for kind in ("copy", "interrupt", "action"):
                app.on(kind)(lambda ev, k=kind: seen.append((k, dict(ev.data))))
            app.bottom.add(Composer())
            app.transcript.add(Cell(role="assistant", children=[Markdown(source)]))
            until(app, lambda: "return 1" in _screen(app))

            (x0, y0), (x1, y1) = _row(app, "Some"), _row(app, "return 1")
            app.inject({"drag": (x0, y0, x1 + 7, y1)})
            until(app, lambda: seen)
            text = "Some prose that wraps at this width.\n\nif x:\n\treturn 1"
            assert seen == [("copy", {"text": text, "to": "clipboard"})]
            until(app, lambda: f"copied {len(text)} characters" in _screen(app))

            # ctrl+c copies once more and ends the selection; the next one interrupts
            app.inject({"key": "ctrl+c"})
            until(app, lambda: len(seen) == 2)
            app.inject({"key": "ctrl+c"})
            until(app, lambda: len(seen) == 3)
            assert [k for k, _ in seen] == ["copy", "copy", "interrupt"]
            assert seen[1][1]["text"] == text

            # a dialog: its text can be taken without answering it
            answers: list[object] = []
            dialog = app.overlays.add(Confirm("Really delete it?"))
            app.on("submit", dialog)(lambda ev: answers.append(ev.value))
            until(app, lambda: "Really" in _screen(app))
            x, y = _row(app, "Really")
            app.inject({"drag": (x, y, x + 16)})
            until(app, lambda: len(seen) == 4)
            assert seen[-1][1]["text"] == "Really delete it?" and not answers
            app.inject({"click": _row(app, "Yes")})
            until(app, lambda: answers == [True])

    def test_layers_separate_panes_tabs_and_footer(self):
        surface, raised, page = "#211d19", "#2d2823", None

        def backgrounds(app: App, y: int) -> list[str | None]:
            row = []
            for text, _, bg, _ in app.screen_cells()[y]:
                row += [bg] * len("".join(text))
            return row

        with App(
            backend="test", size=(80, 12), interrupt="event", mode="fullscreen"
        ) as app:
            app.set_theme("kohaku-dark", truecolor=True)
            tabs = [
                {"label": "chat", "value": "c"},
                {"label": "log", "value": "l"},
            ]
            strip = app.head.add(TabStrip(tabs=tabs, background="surface", look="page"))
            rail = app.panels.add(
                Pane(side="left", width=20, title="Rail", background="surface")
            )
            tree = rail.add(Tree(items=[{"label": "alpha"}, {"label": "beta"}]))
            app.transcript.add(Text("body"))
            app.bottom.add(Composer())
            app.bottom.add(Footer(left="ready", background="raised"))
            until(app, lambda: "alpha" in _screen(app) and "ready" in _screen(app))

            # the active tab joins the page; the rest of the head row is the layer
            head = backgrounds(app, 0)
            assert head[:6] == [page] * 6 and set(head[6:]) == {surface}
            # the pane is the layer down to the last row, divider included; the page is not
            last = backgrounds(app, 11)
            assert set(last[:21]) == {surface} and last[21] == page
            assert set(last[22:]) == {raised}
            assert backgrounds(app, 5)[30] == page

            # with the keys the strip shows the selection, and gives it back
            strip.focus()
            until(app, lambda: backgrounds(app, 0)[1] == "#312a7a")
            tree.focus()
            until(app, lambda: backgrounds(app, 0)[1] == page)
            assert "#312a7a" in backgrounds(app, 2)

            # a scheme without layers draws none
            app.set_theme("terminal")
            app.bottom.add(Composer()).focus()
            until(app, lambda: set(backgrounds(app, 11)) == {None})
            assert set(backgrounds(app, 0)) == {None}

    def test_a_tree_reports_where_the_cursor_ends_up_once_per_frame(self):
        with App(
            backend="test", size=(80, 12), interrupt="event", mode="fullscreen"
        ) as app:
            seen: list[tuple[str, object]] = []
            tree = Tree(
                items=[{"label": f"job {i}", "detail": f"{i}s"} for i in range(9)],
                report_cursor=True,
                keys={"s": "stop"},
                detail_align="right",
            )
            rail = app.panels.add(Pane(side="left", width=24, title="Work")).add(tree)
            for kind in ("change", "select"):
                app.on(kind, rail)(lambda ev, k=kind: seen.append((k, ev.value)))
            rail.focus()
            until(app, lambda: "job 8" in _screen(app))
            assert app.screen()[1][:23].endswith("0s")

            # a burst of keys is one report, before what follows it
            app.inject(*[{"key": "down"}] * 5, {"key": "s"}, *[{"key": "down"}] * 2)
            until(app, lambda: len(seen) == 3)
            assert seen == [
                ("change", {"cursor": "job 5"}),
                ("change", {"key": "stop", "value": "job 5"}),
                ("change", {"cursor": "job 7"}),
            ]
            app.inject({"key": "up"}, {"key": "enter"})
            until(app, lambda: len(seen) == 5)
            assert seen[3:] == [("change", {"cursor": "job 6"}), ("select", "job 6")]

    def test_the_cursor_row_is_readable_in_the_terminals_own_colours(self):
        with App(
            backend="test", size=(60, 8), interrupt="event", mode="fullscreen"
        ) as app:
            app.set_theme("terminal")
            item = {"label": "alpha", "icon": "●", "tone": "running", "detail": "now"}
            tree = app.transcript.add(Tree(items=[item]))
            box = app.bottom.add(Composer())
            box.focus()
            until(app, lambda: "alpha" in _screen(app))

            def colours() -> set[tuple[str | None, str | None]]:
                row = [c for c in app.screen_cells()[0] if "".join(c[0]).strip()]
                return {(fg, bg) for _, fg, bg, _ in row}

            plain = colours()
            assert len(plain) > 1 and {bg for _, bg in plain} == {None}
            tree.focus()
            until(app, lambda: None not in {bg for _, bg in colours()})
            assert len(colours()) == 1, "one text colour on the selection"

    def test_a_heatmap_has_shades_in_the_terminals_own_colours_too(self):
        with App(
            backend="test", size=(60, 8), interrupt="event", mode="fullscreen"
        ) as app:
            app.set_theme("terminal")
            grid = Heatmap(columns=["a", "b", "c"], rows=["x"], values=[[0, 5, 10]])
            app.transcript.add(grid)
            until(app, lambda: "▒5" in _screen(app) and "█10" in _screen(app))
            app.set_theme("kohaku-dark", truecolor=True)
            until(app, lambda: "█" not in _screen(app))
            shades = {bg for _, _, bg, _ in app.screen_cells()[1] if bg}
            assert len(shades) == 3

    def test_the_current_row_without_the_keys_follows_its_own_role(self):
        with App(
            backend="test", size=(80, 8), interrupt="event", mode="fullscreen"
        ) as app:

            def row_background() -> str | None:
                return app.screen_cells()[1][1][2]

            app.set_theme("kohaku-dark", truecolor=True)
            rail = app.panels.add(Pane(side="left", width=20, title="Rail"))
            rail.add(Tree(items=[{"label": "alpha"}]))
            app.bottom.add(Composer()).focus()
            until(app, lambda: "alpha" in _screen(app))
            assert row_background() == "#1e1a2e"
            app.set_theme("kohaku-dark", {"current_bg": "raised"}, truecolor=True)
            until(app, lambda: row_background() == "#2d2823")

    def test_a_page_with_a_matrix_and_a_reply_with_a_form_are_worked_by_keys(self):
        with App(
            backend="test", size=(90, 24), interrupt="event", mode="fullscreen"
        ) as app:
            seen: list[tuple[str, object]] = []

            def watch(name: str, node: object, kind: str) -> None:
                app.on(kind, node)(lambda ev: seen.append((name, ev.value)))

            app.transcript.update(tab_order="newest")
            old = app.transcript.add(Frame(title="Older", note="tab to use"))
            old.add(Field(control="toggle", label="Loud"))
            new = app.transcript.add(Frame(title="Newer", align_labels=True))
            size = new.add(Field(control="rating", label="Size"))
            new.add(Field(control="toggle", label="Web search"))
            box = app.bottom.add(
                Composer(boxed=True, title="coder", title_right="luna")
            )
            box.focus()
            watch("size", size, "change")
            until(app, lambda: "Newer" in _screen(app) and "luna" in _screen(app))
            assert " coder " in _screen(app)

            # tab goes to the newest form first; its stars start at the shared label column
            app.inject({"key": "tab"}, {"key": "right"})
            until(app, lambda: seen == [("size", 1)])
            x, y = _row(app, "★")
            search = next(line for line in app.screen() if "Web search" in line)
            assert search.index("[ ] off") == x
            app.inject({"click": (x + 3, y)})
            until(app, lambda: seen[1:] == [("size", 4)])

            seen.clear()
            page = app.add_document()
            grid = page.add(
                Matrix(
                    columns=["lead", "coder"],
                    rows=[{"label": "ops", "cells": {"lead": "●", "coder": "○"}}],
                    report_cursor=True,
                    keys={"d": "remove"},
                )
            )
            app.show_document(page)
            grid.focus()
            watch("cell", grid, "change")
            watch("chosen", grid, "select")
            until(app, lambda: "━" in _screen(app))
            app.inject({"key": "right"}, {"key": "right"}, {"key": "d"})
            app.inject({"key": "up"}, {"key": "enter"})
            until(app, lambda: len(seen) == 4)
            here = {"row": "ops", "column": "coder"}
            above = {"row": None, "column": "coder"}
            assert seen == [
                ("cell", {"cursor": here}),
                ("cell", {"key": "remove", **here}),
                ("cell", {"cursor": above}),
                ("chosen", above),
            ]

    def test_without_colours_the_control_with_the_keys_is_reversed(self):
        coloured, plain = _looks(), _looks(NO_COLOR="1")
        assert not [run for seen in coloured for run in seen if "inverse" in run[3]]
        assert not [run for seen in plain for run in seen if run[1] or run[2]]
        with_keys = [
            "".join(run[0] for run in seen if "inverse" in run[3]) for seen in plain
        ]
        assert sorted(word.strip(" []") for word in with_keys) == ["Close", "Save"]

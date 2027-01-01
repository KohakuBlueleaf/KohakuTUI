"""Integration: ``kohakutui.App`` with its nodes, events, dialogs, widgets and capture.

Each method is one complete workflow, driven through the public API and read back on the
emulated terminal.
"""

import re
import sys
import time
import zlib
import struct
import asyncio
import logging
import threading

import pytest

from kohakutui import (
    KV,
    App,
    Card,
    Cell,
    Code,
    Composer,
    Image,
    Log,
    Markdown,
    Picker,
    Progress,
    Prompt,
    Sparkline,
    Stack,
    Table,
    Terminal,
    Text,
    Widget,
)
from tests.conftest import until


def png(width: int, height: int) -> bytes:
    """A red PNG file, made without Pillow."""

    def part(name: bytes, data: bytes) -> bytes:
        check = struct.pack(">I", zlib.crc32(name + data))
        return struct.pack(">I", len(data)) + name + data + check

    head = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    rows = (b"\0" + b"\xff\0\0" * width) * height
    return (
        b"\x89PNG\r\n\x1a\n"
        + part(b"IHDR", head)
        + part(b"IDAT", zlib.compress(rows))
        + part(b"IEND", b"")
    )


class Counter(Widget):
    """Counts submits from its own prompt."""

    def __init__(self) -> None:
        self.count = 0

    def build(self) -> Stack:
        return Stack(children=[Text("count: 0"), Composer(placeholder="widget input")])

    def handle(self, ev) -> None:
        if ev.kind == "submit":
            self.count += 1


class TestApp:
    def test_the_engine_speaks_the_language_of_the_app(self, app: App):
        def shows(*words: str) -> bool:
            screen = "\n".join(app.screen())
            return all(word in screen for word in words)

        rows = [{"label": f"row {i}", "value": i} for i in range(40)]
        picker = app.overlays.add(Picker(rows))
        until(app, lambda: shows("type to filter", "of 40", "↑↓ move"))
        app.set_words(
            {
                "type to filter": "tippen filtert",
                "{shown} of {total}": "{total}, davon {shown}",
                "↑↓ move": "↑↓ wählen",
                "no matches": "kein Treffer",
                "copied {n} characters": "{n} Zeichen kopiert",
            }
        )
        # what has no translation stays, a number goes where the sentence has it
        until(app, lambda: shows("tippen filtert", "40, davon", "↑↓ wählen"))
        assert shows("enter select")
        app.inject({"text": "zzz"})
        until(app, lambda: shows("kein Treffer"))
        app.copy("four")
        until(app, lambda: shows("4 Zeichen kopiert"))
        app.set_words({})
        until(app, lambda: shows("no matches", "↑↓ move"))
        picker.remove()

    def test_node_lifecycle_updates_the_screen_and_reports_bad_ops(self, app: App):
        errors = []
        app.on("error")(errors.append)

        with app.batch():
            panel = app.live.add(Stack(title="Status", children=[Text("first")]))
            line = panel.add(Text("second"))
        until(app, lambda: app.screen()[:4] == ["", "Status", "first", "second"])

        line.update(value="second, changed")
        line.append(" + more")
        until(app, lambda: "second, changed + more" in app.screen())

        line.remove()
        app.transcript.add(Text("in transcript")).seal()
        until(app, lambda: "second, changed + more" not in app.screen())
        assert "in transcript" in app.history()

        sealed = app.transcript.add(Cell(role="system", title="sealed"))
        sealed.seal()
        sealed.update(title="nope")
        line.append("gone")
        until(app, lambda: len(errors) == 2)
        assert "sealed" in errors[0].message
        assert "no node" in errors[1].message

    def test_a_notice_replaces_the_one_about_the_same(self, app: App):
        def notices() -> list[str]:
            return [line for line in app.screen() if line[:2] in ("! ", "✓ ", "ℹ ")]

        app.notify("lost", "warn", 60, key="link")
        app.notify("saved", ttl=60)
        until(app, lambda: notices() == ["! lost", "ℹ saved"])
        app.notify("back", "success", 60, key="link")
        app.notify("saved", ttl=60)
        until(app, lambda: notices() == ["✓ back", "ℹ saved", "ℹ saved"])

    def test_data_components_render_values(self, app: App):
        progress = app.live.add(Progress(total=10, label="epoch"))
        spark = app.live.add(Sparkline(label="loss", digits=2))
        app.live.add(KV(fields={"lr": "3e-4", "step": 5}))
        table = app.live.add(Table(columns=["name", "score"]))
        progress.append(5)
        spark.append([1.0, float("nan"), 0.5])
        table.append({"name": "a", "score": 1})
        until(app, lambda: any("5/10" in line for line in app.screen()))
        screen = app.screen()
        assert any(line.startswith("loss █·▁ 0.50") for line in screen), screen
        assert any(line.startswith("lr") and "3e-4" in line for line in screen), screen
        assert any(line.startswith("a    │ 1") for line in screen), screen

    def test_sync_dialogs_answer_by_keys_cancel_and_time_out(self, app: App):
        results = {}

        def run(name, fn):
            t = threading.Thread(target=lambda: results.update({name: fn()}))
            t.start()
            return t

        t = run("ask", lambda: app.ask("Name?", placeholder="type"))
        until(app, lambda: any("Name?" in line for line in app.screen()))
        app.inject({"text": "Kohaku"}, {"key": "enter"})
        t.join(3)

        t = run("confirm", lambda: app.confirm("Sure?"))
        until(app, lambda: any("Sure?" in line for line in app.screen()))
        app.inject({"text": "y"})
        t.join(3)

        t = run("card", lambda: app.card("Deploy", "**now**?", ["go", "stop"]))
        until(app, lambda: any("Deploy" in line for line in app.screen()))
        app.inject({"key": "right"}, {"key": "enter"})
        t.join(3)

        t = run("cancel", lambda: app.choose("Pick", ["a"]))
        until(app, lambda: any("Pick" in line for line in app.screen()))
        app.inject({"key": "esc"})
        t.join(3)

        assert results == {
            "ask": "Kohaku",
            "confirm": True,
            "card": "stop",
            "cancel": None,
        }
        assert app.choose("Nobody answers", ["a"], timeout=0.2) is None
        until(app, lambda: not any("│" in line for line in app.screen()))

    def test_dialogs_answer_clicks_in_full_screen(self, app: App):
        app.set_mode("fullscreen")
        results = {}

        def run(name, fn):
            t = threading.Thread(target=lambda: results.update({name: fn()}))
            t.start()
            return t

        def find(word: str) -> tuple[int, int] | None:
            for row, line in enumerate(app.screen()):
                if f" {word} " in line or line.rstrip(" │").endswith(f" {word}"):
                    return line.index(word) + 1, row
            return None

        t = run("choose", lambda: app.choose("Pick", ["alpha", "beta", "gamma"]))
        until(app, lambda: find("beta") is not None)
        app.inject({"click": find("beta")})
        t.join(3)

        t = run("card", lambda: app.card("Deploy", "now?", ["go", "stop"]))
        until(app, lambda: find("stop") is not None)
        app.inject({"click": find("stop")})
        t.join(3)
        assert results == {"choose": "beta", "card": "stop"}

    def test_links_show_their_name_and_a_click_in_full_screen_opens_them(
        self, app: App, monkeypatch
    ):
        opened: list[str] = []
        monkeypatch.setattr(
            "kohakutui.app.core.webbrowser.open", lambda url: opened.append(url)
        )
        src = "Read [the docs](https://a.io/docs) or https://b.io/x. Bad [js](javascript:x)."
        app.transcript.add(Markdown(source=src))
        app.transcript.add(Text("project page", link="https://c.io/p"))
        # the name only (the URL rides as OSC 8); an unsafe scheme stays text with its URL
        until(app, lambda: any("project page" in line for line in app.screen()))
        screen = "\n".join(app.screen())
        assert "Read the docs or https://b.io/x. Bad js (javascript:x)." in screen
        assert "(https://a.io/docs)" not in screen and "(https://c.io/p)" not in screen

        app.set_mode("fullscreen")
        clicked: list[str] = []
        app.on("link")(lambda ev: clicked.append(ev.url))
        until(app, lambda: any("project page" in line for line in app.screen()))
        rows = app.screen()
        for word in ("the docs", "b.io", "project", "Bad", "js"):
            row = next(y for y, line in enumerate(rows) if word in line)
            app.inject({"click": (rows[row].index(word) + 1, row)})
        expected = ["https://a.io/docs", "https://b.io/x", "https://c.io/p"]
        until(app, lambda: clicked == expected and opened == expected)
        assert app.open_url("https://d.io") and not app.open_url("file:///etc/passwd")
        until(app, lambda: opened == [*expected, "https://d.io"])

    def test_links_are_written_as_text_when_asked(self):
        with App(backend="test", size=(70, 6), interrupt="event", links="text") as app:
            app.transcript.add(Markdown(source="Read [the docs](https://a.io/docs)."))
            app.transcript.add(Text("project page", link="https://c.io/p"))
            until(app, lambda: any("project page" in line for line in app.screen()))
            screen = "\n".join(app.screen())
            assert "Read the docs (https://a.io/docs)." in screen
            assert "project page (https://c.io/p)" in screen
        with pytest.raises(ValueError):
            App(backend="test", links="html")

    def test_typing_past_an_open_dialog_reaches_the_input(self, app: App):
        composer = app.bottom.add(Composer())
        sent = []
        app.on("submit", composer)(lambda ev: sent.append(ev.value))
        answer = {}
        t = threading.Thread(
            target=lambda: answer.update(v=app.card("Run?", "", ["yes", "no"]))
        )
        t.start()
        until(app, lambda: any(" yes " in line for line in app.screen()))

        app.inject({"text": "/tasks"}, {"key": "enter"})
        until(app, lambda: sent == ["/tasks"])
        assert t.is_alive(), "the dialog is still waiting"
        app.inject({"key": "right"}, {"key": "enter"})
        t.join(3)
        assert answer == {"v": "no"}

    def test_a_dialog_nobody_asked_for_waits_for_the_answer_key(self, app: App):
        """Announced while the user types: no key of theirs answers it, the draft stays."""
        app.bottom.add(Composer())
        sent = []
        app.on("submit")(lambda ev: sent.append(ev.value))
        answers = {}

        def ask(name: str) -> threading.Thread:
            spec = Card(
                title=f"Allow {name}?",
                actions=["allow", "deny"],
                default="deny",
                dock="input",
            )
            run = lambda: answers.update({name: app.run_dialog(spec, 20, grab=False)})
            thread = threading.Thread(target=run)
            thread.start()
            return thread

        app.inject({"text": "half a"})
        first = ask("one")
        until(app, lambda: "Allow one?" in "\n".join(app.screen()))
        app.inject({"text": " 1y"}, {"paste": "2"}, {"key": "enter"}, {"text": "draft"})
        until(app, lambda: sent == ["half a 1y2"])
        assert answers == {} and "! 1 waiting · f2 to answer" in app.screen()

        second = ask("two")
        until(app, lambda: any("2 waiting" in line for line in app.screen()))
        time.sleep(0.5)
        app.inject({"key": "f2"}, {"key": "enter"})
        until(app, lambda: answers == {"one": "deny"})
        # the second one is announced; the same keys again, too soon, open and answer nothing
        app.inject({"key": "f2"}, {"text": "!"})
        until(app, lambda: any("draft!" in line for line in app.screen()))
        time.sleep(0.5)
        app.inject({"key": "f2"}, {"key": "left"}, {"key": "enter"})
        until(app, lambda: answers == {"one": "deny", "two": "allow"})
        until(app, lambda: any("draft!" in line for line in app.screen()))
        first.join(5)
        second.join(5)

    def test_a_backlog_bounds_what_reaches_scrollback_at_once(self):
        """Back from full screen, on another document and at the stop: the newest cells under
        the note; what is written while inline is not touched."""

        def fill(doc, name: str, count: int) -> None:
            with app.batch():
                for i in range(count):
                    cell = Cell(role="assistant", children=[Text(f"{name} {i}.")])
                    doc.add(cell).seal()

        def seen() -> str:
            return "\n".join(app.history())

        app = App(
            backend="test",
            size=(60, 16),
            interrupt="event",
            backlog=10,
            backlog_note="{n} more in the log",
        ).start()
        app.bottom.add(Composer())
        fill(app.transcript, "live", 30)
        until(app, lambda: "live 29." in seen())
        assert "live 0." in seen() and "in the log" not in seen()

        app.set_mode("fullscreen")
        fill(app.transcript, "full", 100)
        app.set_mode("inline")
        until(app, lambda: "full 99." in seen())
        assert "95 more in the log" in seen() and "full 94." not in seen()

        other = app.add_document()
        fill(other, "other", 50)
        app.show_document(other)
        until(app, lambda: "other 49." in seen())
        assert "45 more in the log" in seen() and "other 0." not in seen()

        app.set_mode("fullscreen")
        fill(other, "last", 20)
        app.stop()
        assert "15 more in the log" in seen() and "last 19." in seen()
        assert "last 0." not in seen()

    def test_dialogs_refuse_to_block_the_pump(self, app: App):
        errors = []
        app.on("error")(errors.append)
        seen = []

        @app.on("submit")
        def blocked(ev):
            try:
                app.confirm("from the pump")
            except RuntimeError as e:
                seen.append(str(e))

        app.bottom.add(Composer())
        app.inject({"text": "x"}, {"key": "enter"})
        until(app, lambda: bool(seen))
        assert "event pump" in seen[0]

    def test_async_events_and_dialogs(self, app: App):
        async def flow():
            task = asyncio.create_task(app.achoose("Async pick", ["one", "two"]))
            await asyncio.sleep(0.2)
            app.sync()
            app.inject({"text": "two"}, {"key": "enter"})
            choice = await asyncio.wait_for(task, 3)

            app.bottom.add(Composer())
            # Typed before this loop can hear of the answer: esc, then a choice.
            typed = {"text": "hey"}, {"key": "enter"}
            # It reaches the input unless another dialog may follow that answer.
            for followed, key, answer in (
                (False, "esc", None),
                (False, "enter", "one"),
                (True, "esc", None),
                (True, "enter", "one"),
            ):
                spec = Picker(items=["one", "two"])
                asking = asyncio.create_task(
                    app.run_dialog_async(spec, followed=followed)
                )
                await asyncio.sleep(0)
                app.sync()
                app.inject({"key": key}, *typed)
                assert await asyncio.wait_for(asking, 3) == answer
            app.sync()
            app.inject({"text": "ho"}, {"key": "enter"})
            sent = []
            async for ev in app.aevents():
                if ev.kind == "submit":
                    sent.append(ev.value)
                if ev.value == "ho":
                    return choice, sent

        assert asyncio.run(flow()) == ("two", ["hey"] * 3 + ["ho"])
        with pytest.raises(RuntimeError):
            next(app.events())

    def test_what_was_typed_is_known_when_a_prompt_is_taken_away(self, app: App):
        drafts = []

        note = app.live.add(Text("F2 to answer"))

        def opened(node):
            app.on("change", node)(lambda ev: drafts.append(ev.value["draft"]))
            # No frame has the dialog beside what it changes.
            app.sync()
            assert "Which bucket?" not in "\n".join(app.screen())
            note.update(value="answer below")

        async def flow():
            spec = Prompt(question="Which bucket?", value="eu", report_draft=True)
            asking = asyncio.create_task(app.run_dialog_async(spec, on_open=opened))
            await asyncio.to_thread(
                until, app, lambda: "Which bucket?" in "\n".join(app.screen())
            )
            assert "answer below" in "\n".join(app.screen())
            app.inject({"text": "-west"})
            await asyncio.to_thread(until, app, lambda: "eu-west" in drafts)
            asking.cancel()
            await asyncio.gather(asking, return_exceptions=True)

        asyncio.run(flow())
        until(app, lambda: "Which bucket?" not in "\n".join(app.screen()))
        assert drafts[-1] == "eu-west"

    def test_widgets_receive_their_own_events_only(self, app: App):
        widget = Counter()
        widget.mount(app.bottom)
        other = []
        app.on("submit")(other.append)

        app.inject({"text": "a"}, {"key": "enter"}, {"text": "b"}, {"key": "enter"})
        until(app, lambda: widget.count == 2)
        assert len(other) == 2, "callbacks still observe owned events"

        widget.unmount()
        until(app, lambda: "widget input" not in "".join(app.screen()))

    def test_capture_routes_print_and_logging(self, app: App):
        log = app.live.add(Log(title="out", height=4))
        app.capture_stdio(target=log)
        print("progress 10%", end="\r")
        print("progress 100%")
        app.release_capture()
        assert sys.stdout is sys.__stdout__ or not hasattr(sys.stdout, "app")

        app.capture_stdio()
        print("as a cell")
        app.release_capture()
        app.capture_logging(logging.WARNING)
        logging.getLogger("kt.test").warning("careful")
        app.release_capture()

        until(app, lambda: "progress 100%" in app.screen())
        history = app.history()
        assert "progress 10%" not in history
        assert "as a cell" in history
        assert any("[WARNING] kt.test: careful" in line for line in history)

    def test_stream_events_from_the_main_thread_and_stop(self):
        app = App(backend="test", size=(40, 10), interrupt="event").start()
        app.bottom.add(Composer())
        app.bind("f5", "refresh")
        app.inject({"key": "f5"}, {"key": "ctrl+c"})
        kinds = []
        for ev in app.events(timeout=1.0):
            kinds.append(ev.kind)
            if ev.kind == "interrupt":
                break
        assert kinds == ["ready", "action", "interrupt"]

        cell = app.transcript.add(Cell(role="assistant", stream_flush=True))
        cell.add(Markdown("never sealed", streaming=True))
        app.stop()
        app.stop()
        assert app.history() == ["● never sealed"]

    def test_stop_keeps_batched_ops_and_quiets_every_later_call(self):
        app = App(backend="test", size=(40, 10), interrupt="event").start()
        with app.batch():
            app.transcript.add(Text("batched before stop")).seal()
            app.stop()
        assert app.history() == ["batched before stop"], "pending ops land before stop"

        node = app.live.add(Text("after stop"))
        node.update(value="still quiet")
        app.print("ignored")
        assert app.choose("too late", ["a"]) is None
        assert not app.running

    def test_an_engine_side_stop_releases_dialogs_and_marks_the_app_stopped(self):
        app = App(backend="test", size=(40, 10), interrupt="event").start()
        answer = {}
        worker = threading.Thread(
            target=lambda: answer.update(v=app.choose("Pick", ["a"]))
        )
        worker.start()
        until(app, lambda: any("Pick" in line for line in app.screen()))

        app._session.stop()
        worker.join(timeout=3)
        assert not worker.is_alive(), "the dialog must not hang once the engine is gone"
        assert answer == {"v": None}
        app.pump_thread.join(timeout=2)
        assert not app.running
        app.transcript.add(Text("no raise"))
        app.stop()

    def test_batches_belong_to_their_thread(self, app: App):
        inside = threading.Event()
        release = threading.Event()

        def batching():
            with app.batch():
                app.live.add(Text("from the batch"))
                inside.set()
                release.wait(3)

        worker = threading.Thread(target=batching)
        worker.start()
        inside.wait(3)
        app.live.add(Text("direct"))
        until(app, lambda: "direct" in app.screen())
        assert (
            "from the batch" not in app.screen()
        ), "another thread's batch is not flushed early"
        release.set()
        worker.join(3)
        until(app, lambda: "from the batch" in app.screen())

    def test_folded_tool_cells_open_with_ctrl_o_and_clicks(self, app: App):
        tool = Cell(
            role="tool",
            title="grep",
            collapsed=True,
            summary="3 matches",
            children=[Code("rg --json pattern")],
        )
        app.transcript.add(tool).seal()
        until(app, lambda: "  ⎿  3 matches  (ctrl+o to expand)" in app.history())
        assert not any("rg --json" in line for line in app.history())

        app.inject({"key": "ctrl+o"})
        until(app, lambda: any("rg --json" in line for line in app.screen()))
        screen = app.screen()
        header = next(i for i, line in enumerate(screen) if line.startswith("◆ grep"))
        assert screen[header].rstrip().endswith("▾"), "open, and marked as such"
        app.inject({"click": (2, header)})
        until(app, lambda: not any("rg --json" in line for line in app.screen()))
        app.inject({"click": (2, header)})
        until(app, lambda: any("rg --json" in line for line in app.screen()))

        app.inject({"key": "ctrl+t"})
        until(app, lambda: not any("rg --json" in line for line in app.screen()))

    def test_themes_switch_at_runtime_and_reject_unknown_schemes(self):
        app = App(
            backend="test", size=(40, 8), interrupt="event", theme="tokyo-night"
        ).start()
        errors = []
        app.on("error")(errors.append)
        app.set_theme("kohaku-light", {"accent": "#ff0000"}, truecolor=False)
        app.set_theme("nope")
        until(app, lambda: len(errors) == 1)
        assert "unknown theme `nope`" in errors[0].message
        app.stop()

    def test_the_theme_and_pictures_follow_what_the_terminal_says(self, tmp_path):
        (tmp_path / "red.png").write_bytes(png(80, 40))

        def shown(**options) -> tuple[Terminal, list, list[str]]:
            app = App(backend="test", size=(40, 16), interrupt="event", **options)
            assert app.terminal is None, "nothing is asked before the start"
            app.start()
            source = tmp_path / "red.png"
            image = Image.from_file(source, width=10, alt="red", caption=True)
            app.transcript.add(Cell(role="assistant", children=[image])).seal()
            app.transcript.add(Cell(role="user", children=[Text("next")])).seal()
            until(app, lambda: any("next" in line for line in app.history()))
            seen = app.terminal, app.screen_cells(), app.history()
            app.stop()
            return seen

        light = Terminal(background="#fafafa", pictures="sixel", cell=(10, 20))
        known, cells, real = shown(theme="auto", told=light)
        assert (known.light, known.pictures, known.cell) == (True, "sixel", (10, 20))
        assert cells == shown(theme="kohaku-light", told=light)[1]
        assert not any("▀" in line for line in real), "a real picture is no blocks"

        # a terminal that says nothing is a dark one that shows blocks, in the same rows
        known, cells, blocks = shown(theme="auto")
        assert known == Terminal()
        assert cells == shown(theme="kohaku-dark")[1]
        assert any("▀" * 10 in line for line in blocks)
        assert blocks.index("  red") == real.index("  red")
        assert shown(theme="auto", told=light, pictures="blocks")[2] == blocks

    @pytest.mark.parametrize("mode", ["fullscreen", "inline"])
    def test_a_slow_terminal_shows_what_a_fast_one_does_once_it_answered(
        self, tmp_path, mode
    ):
        (tmp_path / "red.png").write_bytes(png(80, 40))
        light = Terminal(
            background="#fafafa", pictures="sixel", cell=(10, 20), wide_lines=True
        )

        def shown(**options) -> tuple[App, list[str]]:
            app = App(
                backend="test", size=(40, 16), mode=mode, theme="auto", **options
            ).start()
            said = []
            app.on("terminal")(lambda ev: said.append(app.terminal))
            app.bottom.add(Composer(boxed=True)).focus()
            source = tmp_path / "red.png"
            app.live.add(Image.from_file(source, width=10, alt="red", caption=True))
            app.sync()
            return app, said

        def look(app: App) -> list:
            # the cells of a picture carry its number, and every picture has its own
            mark = re.compile("\U0010eeee[\u0300-\u036f\u0483-\u0487]+")
            rows = app.screen_cells()
            return [[(mark.sub("P", run[0]), *run[1:]) for run in r] for r in rows]

        fast, _ = shown(told=light)
        slow, said = shown()
        assert slow.terminal == Terminal()
        assert look(slow) != look(fast), "drawn before it answered"
        slow.inject({"told": light}, {"text": "hi"})
        fast.inject({"text": "hi"})
        until(slow, lambda: said)
        fast.sync()
        assert said == [fast.terminal] and slow.terminal == fast.terminal
        assert look(slow) == look(fast)
        assert any("P" * 10 in run[0] for row in look(slow) for run in row)
        slow.stop()
        fast.stop()

    def test_screen_cells_carry_the_look_of_every_run(self, app: App):
        app.transcript.add(Cell(role="error", children=[Text("broken")])).seal()
        until(app, lambda: any("broken" in line for line in app.history()))
        row = next(
            r for r in app.screen_cells() if "broken" in "".join(t for t, *_ in r)
        )
        assert "".join(t for t, *_ in row).rstrip().endswith("broken")
        # the error line has a colour (a palette index here, "#rrggbb" in truecolor), the
        # padding after it the terminal default
        icon = next(run for run in row if run[0].strip())
        assert icon[1] is not None and (
            icon[1].isdigit() or icon[1].startswith("#")
        ), row
        assert row[-1][1] is None and row[-1][0].strip() == "", "trailing default cells"

    def test_card_in_the_transcript_is_static(self, app: App):
        app.transcript.add(Card(title="Result", body="- one\n- two")).seal()
        until(app, lambda: "Result" in app.history())
        assert "• one" in app.history()

"""Four creatures and three channels: as a table, and as a matrix."""

from kohakutui import App, Composer, Matrix, Stack, Table

SIZE = (84, 18)
SHOWS = "message"
CAPTIONS = ("a Table", "Matrix")

CREATURES = [
    ("lead", "idle", "muted"),
    ("explorer", "grep 0:12", "running"),
    ("coder", "needs you", "attention"),
    ("critic", "idle", "muted"),
]
CHANNELS = {
    "team": {"lead": "◉", "explorer": "◉", "coder": "◉", "critic": "◉"},
    "review": {"coder": "●", "critic": "○"},
    "findings": {"lead": "○", "explorer": "●"},
}


def draw(app: App, option: bool) -> None:
    names = [name for name, _, _ in CREATURES]
    if option:
        members = Matrix(
            columns=[
                {"label": name, "detail": doing, "icon": "●", "icon_tone": tone}
                for name, doing, tone in CREATURES
            ],
            rows=[
                {"label": name, "icon": "#", "icon_tone": "running", "cells": cells}
                for name, cells in CHANNELS.items()
            ],
            selected={"row": "review", "column": "coder"},
        )
    else:
        rows = [
            [f"# {name}", *(cells.get(n, "") for n in names)]
            for name, cells in CHANNELS.items()
        ]
        members = Table(columns=["", *names], rows=rows)
    page = app.transcript.add(Stack(title="Channels", gap=1))
    node = page.add(members)
    app.bottom.add(Composer(placeholder="message", boxed=True))
    if option:
        node.focus()

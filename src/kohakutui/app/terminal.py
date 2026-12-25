"""What the terminal says it can do, asked once when the app takes it."""

from dataclasses import dataclass, fields


@dataclass(frozen=True)
class Terminal:
    """The answers of the terminal. What it did not answer has the value for "no", what it has not
    answered yet too: a ``terminal`` event tells when that came.

    ``background`` is ``#rrggbb`` (None: it did not say) and ``light`` whether that is a light
    one. ``keyboard``: keys such as shift+enter and enter are told apart. ``pictures`` is how it
    shows real ones: ``"kitty"``, ``"iterm2"``, ``"sixel"`` or None (they are drawn in blocks).
    ``cell`` is the width and height of a cell in pixels. ``wide_lines``: it draws line characters
    two columns wide, so the engine writes narrow ones.
    """

    name: str = ""
    background: str | None = None
    light: bool = False
    keyboard: bool = False
    pictures: str | None = None
    cell: tuple[int, int] | None = None
    wide_lines: bool = False


def said(told: Terminal) -> dict[str, object]:
    """``told`` as the engine takes it: what follows from the rest is left out."""
    known = {f.name: getattr(told, f.name) for f in fields(told) if f.name != "light"}
    if told.background is None and told.light:
        known["background"] = "#ffffff"
    return {name: value for name, value in known.items() if value is not None}

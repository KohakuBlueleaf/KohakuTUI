"""Where everything is in full screen: areas in rows and columns.

A layout is a tree of ``Row``, ``Column`` and ``OneOf`` with an ``Area`` at every end.
``App.layout`` takes one, or a dict of them by the least number of columns of the window.
"""

from collections.abc import Callable
from typing import Any

REGIONS = {"transcript": 1, "live": 2, "bottom": 3, "head": 7}

Amount = int | float | str | None


def _amount(value: Any, what: str, words: tuple[str, ...] = ()) -> Any:
    """``value`` as cells (an int) or a part of the whole (a float up to 1)."""
    if isinstance(value, str) and value in words:
        return value
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise ValueError(f"{what} is cells (24) or a part (0.3), not {value!r}")
    if value < 0 or (isinstance(value, float) and value > 1):
        raise ValueError(f"{what} is cells (24) or a part up to 1.0, not {value!r}")
    return value


class Part:
    """What is in a layout, with its size along the row or column it is in.

    ``width`` (in a row) or ``height`` (in a column) is cells (``24``), a part of the whole
    (``0.3``) or ``"content"``; without one it takes ``share`` of what the others leave.
    ``min`` is in cells, ``max`` in cells or a part (or several of them). It is only there from
    ``from_columns`` and ``from_rows`` of the window on. With ``folds`` the user can close it to
    a strip, and it closes by itself when there is too little room; ``folded`` starts it so.
    """

    def __init__(
        self,
        *,
        width: Amount = None,
        height: Amount = None,
        share: float | None = None,
        min: int | None = None,
        max: int | float | tuple | None = None,
        from_columns: int = 0,
        from_rows: int = 0,
        folds: bool = False,
        folded: bool = False,
    ):
        self.width = width
        self.height = height
        self.share = share
        self.min = min
        self.max = max
        self.from_columns = from_columns
        self.from_rows = from_rows
        self.folds = folds or folded
        self.folded = folded

    def _sizes(self, axis: str) -> dict[str, Any]:
        """The size as the engine takes it, along ``axis`` (``"width"`` or ``"height"``)."""
        other = "height" if axis == "width" else "width"
        if getattr(self, other) is not None:
            place = "Row" if axis == "width" else "Column"
            raise ValueError(f"{self!r} is in a {place}: it takes {axis}, not {other}")
        size = getattr(self, axis)
        if size is not None and self.share is not None:
            raise ValueError(f"{self!r} has both {axis} and share")
        out: dict[str, Any] = {}
        if size is not None:
            out["size"] = _amount(size, f"{axis} of {self!r}", ("content",))
        if self.share is not None:
            out["share"] = float(self.share)
        if self.min is not None:
            if not isinstance(self.min, int) or self.min < 0:
                raise ValueError(f"min of {self!r} is a number of cells")
            out["min"] = self.min
        if self.max is not None:
            limits = self.max if isinstance(self.max, (tuple, list)) else (self.max,)
            out["max"] = [_amount(limit, f"max of {self!r}") for limit in limits]
        for name in ("from_columns", "from_rows"):
            if value := getattr(self, name):
                out[name] = int(value)
        if self.folds:
            out["folds"] = True
        if self.folded:
            out["folded"] = True
        return out

    def _shape(self, area_id: Callable[[str], int]) -> dict[str, Any]:
        raise NotImplementedError

    def names(self) -> list[str]:
        """The areas in it."""
        return []


class Area(Part):
    """One area, by its name: one of the application's (``app.area(name)`` is its node), or
    ``"transcript"``, ``"live"``, ``"bottom"`` or ``"head"``.

    ``title`` stands in the line above it, or on its first row. ``follow`` keeps it at its end
    while content is added; left out, a conversation does so and nothing else. ``gap`` is how
    many blank rows are between its children. ``aside`` is for one that stands beside what is
    read, such as a list: pgup, find and the like go to that, also while this one has the keys.
    """

    def __init__(
        self,
        name: str,
        *,
        title: str | None = None,
        follow: bool | None = None,
        gap: int = 0,
        aside: bool = False,
        **size: Any,
    ):
        super().__init__(**size)
        if not isinstance(name, str) or not name:
            raise ValueError(f"an area has a name, not {name!r}")
        self.name = name
        self.title = title
        self.follow = follow
        self.gap = gap
        self.aside = aside

    def __repr__(self) -> str:
        return f"Area({self.name!r})"

    def _shape(self, area_id: Callable[[str], int]) -> dict[str, Any]:
        out: dict[str, Any] = {"area": area_id(self.name)}
        if self.title is not None:
            out["title"] = self.title
        if self.follow is not None:
            out["follow"] = self.follow
        if self.gap:
            out["gap"] = self.gap
        if self.aside:
            out["aside"] = True
        return out

    def names(self) -> list[str]:
        return [self.name]


class _Group(Part):
    kind = ""
    axis = "width"

    def __init__(self, *parts: "Part", **size: Any):
        super().__init__(**size)
        if not parts:
            raise ValueError(f"{type(self).__name__} has nothing in it")
        for part in parts:
            if not isinstance(part, Part):
                raise ValueError(
                    f"{type(self).__name__} takes areas, rows and columns, not {part!r}"
                )
        self.parts = parts

    def __repr__(self) -> str:
        return f"{type(self).__name__}({', '.join(map(repr, self.parts))})"

    def _shape(self, area_id: Callable[[str], int]) -> dict[str, Any]:
        return {self.kind: [_tree(p, self.axis, area_id) for p in self.parts]}

    def names(self) -> list[str]:
        return [name for part in self.parts for name in part.names()]


class _Divided(_Group):
    def __init__(self, *parts: Part, divider: str | None = "drag", **size: Any):
        super().__init__(*parts, **size)
        if divider not in ("drag", "line", None):
            raise ValueError(f"divider is 'drag', 'line' or None, not {divider!r}")
        self.divider = divider

    def _shape(self, area_id: Callable[[str], int]) -> dict[str, Any]:
        return {**super()._shape(area_id), "divider": self.divider}


class Row(_Divided):
    """Areas side by side. The ``divider`` between them is a line that can be dragged where a
    size beside it is given (``"drag"``), a line that cannot (``"line"``), or None.
    """

    kind = "row"


class Column(_Divided):
    """Areas one above the other; ``divider`` as in a ``Row``."""

    kind = "column"
    axis = "height"


class OneOf(_Group):
    """One of its parts, which fills it: the one that had the keys last, at first the first."""

    kind = "one_of"

    def _shape(self, area_id: Callable[[str], int]) -> dict[str, Any]:
        parts = []
        for part in self.parts:
            if part.width is not None or part.height is not None:
                raise ValueError(f"{part!r} fills its OneOf: give the size to that")
            parts.append(_tree(part, "width", area_id))
        return {"one_of": parts}


class _Chat(Part):
    def __repr__(self) -> str:
        return "CHAT"

    def _shape(self, area_id: Callable[[str], int]) -> dict[str, Any]:
        return {"chat": True}

    def names(self) -> list[str]:
        return list(REGIONS)


#: The layout there is without one: ``head`` on top, the panes of ``app.panels`` at the sides,
#: and between them ``transcript`` over ``live`` and ``bottom``. It may be a part of another.
CHAT = _Chat()


def _tree(part: Part, axis: str, area_id: Callable[[str], int]) -> dict[str, Any]:
    return {**part._shape(area_id), **part._sizes(axis)}


def layouts(layout: Any, area_id: Callable[[str], int]) -> list[Any] | None:
    """``layout`` as the engine takes it, ``area_id`` giving the node of a name. A ValueError
    says what cannot be: an area that is in it twice, a width where rows are divided."""
    if layout is None:
        return None
    by_columns = layout if isinstance(layout, dict) else {0: layout}
    if not by_columns:
        raise ValueError("a layout by columns has at least one entry")
    out = []
    for columns, part in by_columns.items():
        if not isinstance(columns, int) or not isinstance(part, Part):
            raise ValueError(f"a layout is Row, Column, OneOf or Area, not {part!r}")
        if part.width is not None or part.height is not None:
            raise ValueError(f"{part!r} is the whole window: it has no size of its own")
        names = part.names()
        twice = sorted({n for n in names if names.count(n) > 1})
        if twice:
            raise ValueError(f"{', '.join(twice)} is twice in one layout")
        out.append([columns, _tree(part, "width", area_id)])
    return out

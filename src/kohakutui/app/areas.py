"""The areas of the full screen: their nodes, and the layout that says where they are."""

from typing import Any

from kohakutui.app.events import Event
from kohakutui.ui.components import Component
from kohakutui.ui.layout import REGIONS, Area, layouts
from kohakutui.ui.node import Node

AREAS = 8
NAMES = {node_id: name for name, node_id in REGIONS.items()}
OTHERS = ("panels", "overlays")


class AreaSpec(Component):
    kind = "area"


class AreaNode(Node):
    """The node of an area: what is added to it, or drawn into it, is on the screen wherever
    the layout has a place of that name, and kept while it has none.

    ``columns`` and ``rows`` are its size on the last frame, ``shown`` whether it is on the
    screen, ``folded`` whether it is closed to a strip.
    """

    __slots__ = ("name", "columns", "rows", "shown", "folded")

    def __init__(self, app: Any, node_id: int, kind: str, name: str):
        super().__init__(app, node_id, kind)
        self.name = name
        self.columns = 0
        self.rows = 0
        self.shown = False
        self.folded = False

    def __repr__(self) -> str:
        return f"AreaNode({self.name!r})"

    def show(
        self, document: Node | None, *, note: str | None = None, top: bool = False
    ) -> None:
        """Puts a document (``app.add_document()``) in the area; None shows what is in the area
        itself again. A document is in one area at a time and keeps its place in the text;
        ``note`` and ``top`` as in ``App.show_document``."""
        op: dict[str, Any] = {"op": "show_doc", "area": self.id}
        op["id"] = self.id if document is None else document.id
        if note:
            op["note"] = note
        if top:
            op["top"] = True
        self.app.send([op])

    def fold(self, closed: bool = True) -> None:
        """Closes it to a strip, or opens it, where the layout lets it fold."""
        self.app.send([{"op": "fold", "area": self.id, "closed": closed}])

    def scroll_to(self, top: bool = True) -> None:
        """Scrolls it to its beginning (or, ``top=False``, its end)."""
        self.app.send([{"op": "scroll", "top": top, "area": self.id}])


class AreasMixin:
    """``area(name)`` and ``layout``."""

    def _init_areas_state(self) -> None:
        self._areas: dict[str, AreaNode] = {}
        self._layout: Any = None

    def area(self, name: str) -> AreaNode:
        """The area ``name``, made when it is first asked for. ``"transcript"``, ``"live"``,
        ``"bottom"`` and ``"head"`` are ``app.transcript``, ``app.live`` and so on."""
        if name in OTHERS:
            raise ValueError(f"app.{name} is not an area: it has a place of its own")
        with self._draw_lock:
            node = self._areas.get(name)
            if node is None:
                if not isinstance(name, str) or not name:
                    raise ValueError(f"an area has a name, not {name!r}")
                if name in REGIONS:
                    node = AreaNode(self, REGIONS[name], "region", name)
                else:
                    node = AreaNode(self, self.new_id(), "area", name)
                    self.send(AreaSpec().to_ops(self.new_id, AREAS, None, node.id))
                self._areas[name] = node
        return node

    @property
    def layout(self) -> Any:
        """Where everything is in full screen: a ``Row``, ``Column``, ``OneOf`` or ``Area``, or
        a dict of them by the least columns of the window each is for. None is ``CHAT``.

        What an area contains, how far it is scrolled and what has the keys in it stays when
        the layout changes; so does a size the user dragged, until the layout declares another.
        """
        return self._layout

    @layout.setter
    def layout(self, layout: Any) -> None:
        made = layouts(layout, lambda name: self.area(name).id)
        self._layout = layout
        self.send([{"op": "layout", "layouts": made}])

    def title_of_area(self, name: str) -> str:
        """The title an area has in the layout, else its name."""
        layout = self._layout
        parts = list(layout.values()) if isinstance(layout, dict) else [layout]
        while parts:
            part = parts.pop()
            if isinstance(part, Area) and part.name == name and part.title:
                return part.title
            parts.extend(getattr(part, "parts", ()))
        return name

    def _name_area(self, ev: Event) -> None:
        """Notes the size an ``area`` event tells, and gives the event the area's name."""
        node = next((a for a in list(self._areas.values()) if a.id == ev.id), None)
        ev.data["name"] = NAMES.get(ev.id, "") if node is None else node.name
        if node is not None:
            node.columns, node.rows = ev.data["columns"], ev.data["rows"]
            node.shown, node.folded = ev.data["shown"], ev.data["folded"]

"""What ``Node.draw`` drew where, and the keys of nodes."""

import threading
from typing import TYPE_CHECKING, Any

from kohakutui.app.events import Event
from kohakutui.ui.components import Component
from kohakutui.ui.draw import Drawing, Drawn
from kohakutui.ui.node import Node

if TYPE_CHECKING:
    from kohakutui.ui.widget import Widget


def _specs(spec: Component) -> list[Component]:
    """``spec`` and everything in it, in the order it becomes nodes."""
    out = [spec]
    for child in getattr(spec, "children", None) or []:
        out += _specs(child)
    return out


class DrawingMixin:
    """The last drawing of each node, and which key the nodes have."""

    def _init_drawing_state(self) -> None:
        self._draw_lock = threading.RLock()
        self._drawings: dict[int, list[Drawn]] = {}
        self._keys: dict[int, Any] = {}
        # the nodes with a key that were added together, by the first of them
        self._keyed: dict[int, list[int]] = {}

    def draw_into(self, node_id: int, tree: Any, owner: "Widget | None" = None) -> None:
        """Makes ``tree`` what is in a node (see ``Node.draw``)."""
        with self._draw_lock:
            drawing = Drawing(
                node_id, tree, self._drawings.get(node_id, []), self.new_id
            )
            self._drawings[node_id] = drawing.drawn
            for d in drawing.gone:
                self.disown(d.id)
            for d in drawing.made:
                if d.key is not None:
                    self._keys[d.id] = d.key
            if owner is not None:
                self.own([d.id for d in drawing.made], owner)
            self.send(drawing.ops)

    def node(self, key: Any) -> Node | None:
        """The node with this ``key``, None while there is none."""
        found = next((i for i, k in list(self._keys.items()) if k == key), None)
        return None if found is None else Node(self, found, "")

    def know_keys(self, spec: Component, ops: list[dict[str, Any]]) -> None:
        """Notes the keys of what was just made of ``spec``."""
        ids = [op["id"] for op in ops if op["op"] == "create"]
        keyed = [(i, s.key) for i, s in zip(ids, _specs(spec)) if s.key is not None]
        if keyed:
            self._keys.update(keyed)
            self._keyed[ids[0]] = [i for i, _ in keyed]

    def _forget(self, node_id: int) -> None:
        self._keys.pop(node_id, None)
        for i in self._keyed.pop(node_id, []):
            self._keys.pop(i, None)
        with self._draw_lock:
            for top in self._drawings.pop(node_id, []):
                for d in top.walk():
                    self._keys.pop(d.id, None)

    def _know(self, ev: Event) -> None:
        """Gives an event the key of the node it is from."""
        if ev.id in self._keys:
            ev.data["key"] = self._keys[ev.id]

"""Drawing a node anew: what a tree says now against what it said last time, as the ops that
make the one of the other. A node that is still there keeps what the user did with it.
"""

from collections.abc import Callable, Iterable, Iterator
from dataclasses import dataclass, field
from typing import Any

from kohakutui.ui.components import Component

# what a kind shows as text; when it only grew, the rest is appended
GROWS = {"text": "value", "markdown": "source", "code": "value"}
# kinds that can begin their data anew
CLEARS = {"chart"}


@dataclass
class Drawn:
    """A node as it was last drawn."""

    id: int
    kind: str
    key: Any
    props: dict[str, Any]
    feed: list[Any]
    children: list["Drawn"] = field(default_factory=list)

    def walk(self) -> Iterator["Drawn"]:
        yield self
        for child in self.children:
            yield from child.walk()


@dataclass
class Wanted:
    """A node as a tree asks for it, with the one it is already."""

    spec: Component
    children: list["Wanted"]
    was: Drawn | None = None

    def walk(self) -> Iterator["Wanted"]:
        yield self
        for child in self.children:
            yield from child.walk()


def _kept(value: Any) -> Any:
    """A prop as it is now, whatever becomes of the lists and dicts in it."""
    if isinstance(value, (list, tuple)):
        return [_kept(v) for v in value]
    if isinstance(value, dict):
        return {k: _kept(v) for k, v in value.items()}
    return value


def specs(tree: Any) -> list[Component]:
    """A tree as a list: one spec, or any iterable of them; None is left out."""
    if isinstance(tree, Component):
        return [tree]
    if isinstance(tree, (str, bytes)) or not isinstance(tree, Iterable):
        raise ValueError(f"draw takes components, not {tree!r}")
    out = [spec for spec in tree if spec is not None]
    for spec in out:
        if not isinstance(spec, Component):
            raise ValueError(f"draw takes components, not {spec!r}")
    return out


def _want(tree: Any) -> list[Wanted]:
    out = [Wanted(s, _want(getattr(s, "children", None) or [])) for s in specs(tree)]
    kinds: dict[Any, str] = {}
    for want in out:
        key = want.spec.key
        if key is None:
            continue
        if key in kinds:
            raise ValueError(f"key {key!r} is there twice ({want.spec.kind})")
        kinds[key] = want.spec.kind
    return out


def _restarts(want: Component, was: Drawn) -> bool:
    """Whether its data begins anew in a way the kind cannot do in place."""
    grew = want.feed is None or want.feed[: len(was.feed)] == was.feed
    return not grew and want.kind not in CLEARS


def _pair(wanted: list[Wanted], drawn: list[Drawn]) -> None:
    """Finds what is there already among the children of one node: by key, else the next one of
    the kind without a key."""
    keyed = {d.key: d for d in drawn if d.key is not None}
    plain: dict[str, list[Drawn]] = {}
    for d in drawn:
        if d.key is None:
            plain.setdefault(d.kind, []).append(d)
    for want in wanted:
        spec = want.spec
        if spec.key is None:
            rest = plain.get(spec.kind)
            was = rest.pop(0) if rest else None
        else:
            was = keyed.get(spec.key)
            if was is not None and was.kind != spec.kind:
                raise ValueError(
                    f"key {spec.key!r} was a {was.kind} and cannot become a {spec.kind}"
                )
        if was is not None and not _restarts(spec, was):
            want.was = was
            _pair(want.children, was.children)


def _find_moved(wanted: list[Wanted], drawn: list[Drawn]) -> None:
    """Pairs what went to another parent, by its key: a key counts inside the nearest node
    around it that has one too."""
    kept = {w.was.id for want in wanted for w in want.walk() if w.was is not None}
    left: dict[Any, list[Drawn]] = {}

    def note(d: Drawn, inside: tuple) -> None:
        if d.key is not None:
            if d.id not in kept:
                left.setdefault((inside, d.key, d.kind), []).append(d)
            inside = (*inside, d.key)
        for child in d.children:
            note(child, inside)

    for d in drawn:
        note(d, ())

    def visit(want: Wanted, inside: tuple) -> None:
        if want.was is None and want.spec.key is not None:
            found = left.get((inside, want.spec.key, want.spec.kind))
            if found is not None and len(found) == 1:
                if not _restarts(want.spec, found[0]):
                    want.was = found.pop()
                    _pair(want.children, want.was.children)
        if want.spec.key is not None:
            inside = (*inside, want.spec.key)
        for child in want.children:
            visit(child, inside)

    if left:
        for want in wanted:
            visit(want, ())


def _change(want: Component, was: Drawn, props: dict[str, Any]) -> list[dict[str, Any]]:
    """What makes the node say what ``want`` does."""
    changed = {
        k: v for k, v in props.items() if k not in was.props or v != was.props[k]
    }
    changed |= {k: None for k in was.props if k not in props}
    feed = want.feed if want.feed is not None else was.feed
    data = feed[len(was.feed) :]
    if feed[: len(was.feed)] != was.feed:
        changed["clear"] = True
        data = feed

    ops: list[dict[str, Any]] = []
    grows = GROWS.get(want.kind)
    text, before = changed.get(grows), was.props.get(grows)
    if isinstance(text, str) and isinstance(before, str) and before:
        if len(changed) == 1 and text.startswith(before):
            return [{"op": "append", "id": was.id, "data": text[len(before) :]}]
    if changed:
        ops.append({"op": "update", "id": was.id, "props": changed})
    ops += [{"op": "append", "id": was.id, "data": piece} for piece in data]
    return ops


class Drawing:
    """One ``draw``: the ops, and what is drawn after them."""

    def __init__(
        self,
        node_id: int,
        tree: Any,
        drawn: list[Drawn],
        new_id: Callable[[], int],
    ):
        self.ops: list[dict[str, Any]] = []
        self.made: list[Drawn] = []
        self._new_id = new_id
        wanted = _want(tree)
        _pair(wanted, drawn)
        _find_moved(wanted, drawn)

        # the children of every node there is, as the ops so far leave them
        self._there = {node_id: [d.id for d in drawn]}
        self._parent = {d.id: node_id for d in drawn}
        for d in (d for top in drawn for d in top.walk()):
            self._there[d.id] = [c.id for c in d.children]
            self._parent |= {c.id: d.id for c in d.children}
        stay = {w.was.id for want in wanted for w in want.walk() if w.was is not None}
        gone = [d for top in drawn for d in top.walk() if d.id not in stay]
        # one that still holds something that stays goes after that has moved out
        late = [d for d in gone if any(c.id in stay for c in d.walk())]
        held = {d.id for d in late}
        ids = {d.id for d in gone}
        self.gone = gone
        for d in gone:
            if d.id not in held and self._parent[d.id] not in ids - held:
                self._remove(d.id)
        self.drawn = self._children(node_id, wanted)
        for d in late:
            if self._parent[d.id] not in ids:
                self._remove(d.id)

    def _remove(self, node_id: int) -> None:
        self._there[self._parent[node_id]].remove(node_id)
        self.ops.append({"op": "remove", "id": node_id})

    def _children(self, parent: int, wanted: list[Wanted]) -> list[Drawn]:
        out = []
        for index, want in enumerate(wanted):
            props = {k: _kept(v) for k, v in want.spec.props().items()}
            if want.was is None:
                drawn = self._create(parent, index, want, props)
            else:
                drawn = Drawn(want.was.id, want.was.kind, want.spec.key, props, [])
                feed = want.spec.feed
                drawn.feed = list(want.was.feed if feed is None else feed)
                self._place(parent, index, drawn.id, wanted)
                self.ops += _change(want.spec, want.was, props)
            drawn.children = self._children(drawn.id, want.children)
            out.append(drawn)
        return out

    def _create(
        self, parent: int, index: int, want: Wanted, props: dict[str, Any]
    ) -> Drawn:
        spec = want.spec
        drawn = Drawn(self._new_id(), spec.kind, spec.key, props, list(spec.feed or []))
        there = self._there[parent]
        op = {"op": "create", "id": drawn.id, "kind": spec.kind, "parent": parent}
        self.ops.append(
            {**op, "index": index if index < len(there) else None, "props": props}
        )
        self.ops += [{"op": "append", "id": drawn.id, "data": d} for d in drawn.feed]
        there.insert(index, drawn.id)
        self._there[drawn.id] = []
        self.made.append(drawn)
        return drawn

    def _place(
        self, parent: int, index: int, node_id: int, wanted: list[Wanted]
    ) -> None:
        """Brings a node to place ``index`` of ``parent``."""
        there = self._there[parent]
        if index < len(there) and there[index] == node_id:
            return
        # what stands before it and comes later goes to the end, one move instead of many
        if index + 1 < len(there) and there[index + 1] == node_id:
            last = there.pop(index)
            there.append(last)
            self.ops.append(self._move(last, parent, None))
            return
        self._there[self._parent[node_id]].remove(node_id)
        self._parent[node_id] = parent
        there.insert(index, node_id)
        self.ops.append(self._move(node_id, parent, index))

    @staticmethod
    def _move(node_id: int, parent: int, index: int | None) -> dict[str, Any]:
        return {"op": "move", "id": node_id, "parent": parent, "index": index}

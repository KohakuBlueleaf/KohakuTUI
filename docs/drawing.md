# Drawing a node anew

`node.draw(tree)` makes `tree` what is in a node. Write it as if it were drawn for the first time:
the difference to the last `draw` is found and only that is sent.

```python
def machine(gpus):
    yield ktui.KV(fields={"speed": f"{speed:,.0f} img/s"})
    for gpu in gpus:
        yield ktui.Progress(key=gpu.name, label=gpu.name, value=gpu.used, total=gpu.memory)
    if hot := [g.name for g in gpus if g.heat > 85]:
        yield ktui.Text(f"hot: {', '.join(hot)}", tone="danger")

while training:
    app.area("machine").draw(machine(read_gpus()))
```

`tree` is a component, a list of them, or a function that yields them; None in it is left out. It
works on every node that has children: a region, an area, a `Stack`, a document. What is in the
node is only what was drawn there, so do not `add` to it as well.

## Which node is which

- With a **`key`**: the child with the same key and kind as last time, also at another place or in
  another container. A list that is sorted anew moves its rows.
- **Without one**: the next child of the same kind.

A key counts inside the nearest node around it that has a key too, and once there. Two children of
one node with the same key, or a key that changes its kind, are a `ValueError` that names it, and
nothing is drawn.

A node that is still there keeps what the user did: the caret and the typed text of a field, what is
open in a tree, how far a box is scrolled, and the keys. A prop is sent only when the tree says
something else than last time: a `Field(value="")` drawn again does not wipe what was typed into it.

For another thing with the same shape, give the whole of it a key. Another file is then another
field, not the same one:

```python
app.area("file").draw(ktui.Stack(key=path.name, children=[
    ktui.Text(path.name, bold=True),
    ktui.Field(key="tags", label="Tags", value=tags(path)),
    ktui.Code(path.read_text(), lang="python"),
]))
```

## Events by key

`@app.on("change", key="tags")` gets the events of the node with that key, whichever node that is
at the time. Every event of a node with a key carries it as `ev.key`. A key may be anything that
can be compared and hashed; it works with `add` too. `app.node("tags")` is the node with that key,
None while there is none.

## Text that grows

Text, Markdown and code that only got longer are sent as the new end. For what takes data piece by
piece, such as the lines of a `Log`, the points of a `Chart` or the rows of a `Table`, `feed` is all
of it so far:

```python
panel.draw([ktui.Log(feed=lines, height=8), ktui.Chart(label="loss", feed=points)])
```

Only pieces that are new are sent; when earlier ones changed, the data begins anew. A `feed` that
is left out changes nothing.

Finding the difference takes about as long as making the tree. For a stream of single values,
`node.append(value)` on a node you keep is still the shortest way.

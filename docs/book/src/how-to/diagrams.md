# How to draw a diagram

`deadhead graph` scans paths as `deadhead check` does and prints one of the scan's graphs as a
mermaid flowchart on stdout. Use it to see the structure behind a finding, or what a change
did to the shape of the code. [Command line](../reference/cli.md#deadhead-graph) lists every
option.

## Draw the module coupling map

Pass the `coupling` view and the paths to scan:

```console,excerpt
$ deadhead graph coupling examples/layers
flowchart LR
  subgraph community_1["community 1 (mostly core/money.py)"]
    checkout_py["app/checkout.py"]
    money_py["core/money.py"]
  end
  checkout_py -->|16.0| money_py
```

Each node is a file. An arrow weighs the references from one file's functions to the
functions of another, a reference matching several definitions split evenly between them.
The view draws only those. It leaves out a reference from top-level code, one to a type,
class or constant that binds no function, and one to a cross-cutting definition: one that more than 5% of the units
able to see it name, and more than three. Two files joined only by types or by a shared
helper draw no arrow, so the map shows where behaviour pulls, not every dependency. A
subgraph is a community, the grouping `misplaced` and `scattered` read, titled with its number
and the file most of its units sit in. A file is labelled by its path below the scanned
directory. A misplaced or scattered node carries a class of that name.

Save the output and render it with any mermaid renderer. GitHub and most Markdown previews
draw a fenced `mermaid` block:

```console
$ deadhead graph coupling examples/layers > coupling.mmd
```

## Render a large diagram

A mermaid renderer refuses a diagram longer than 50,000 characters or with more than 500
links unless its `maxTextSize` and `maxEdges` settings are raised. GitHub, mermaid.live and
`mmdc` all use those defaults. Past either one, `deadhead graph` still prints the whole diagram
and warns on stderr:

```text
warning: the diagram is 161276 characters with 1162 links, past mermaid's default renderer limits (maxTextSize 50000, maxEdges 500); draw it with `--granularity file`, or raise both limits in the renderer's config
```

A unit diagram usually fits once drawn per file. A file diagram past the limits needs fewer
paths, since the clones view draws every cluster whatever `--focus` says. A renderer draws
the diagram as it is once both limits are raised in its config. For `mmdc`:

```sh
echo '{"maxTextSize": 500000, "maxEdges": 5000}' > mermaid.json
mmdc --configFile mermaid.json -i clones.mmd -o clones.svg
```

## Draw one node per unit

Pass `--granularity unit` to draw functions in place of files:

```console,excerpt
$ deadhead graph coupling --granularity unit examples/placement
  subgraph community_5["community 5 (mostly pricing.py)"]
    u13["pricing_load"]
  class u22 misplaced
  u22 -.->|move| u13
```

A misplaced unit gets a dotted `move` arrow to the unit it belongs beside.

A unit graph of a real corpus is too dense to read, so at unit granularity deadhead keeps only
the nodes the findings touch and their neighbours. `--focus` picks the trim:

- `auto`, the default, keeps the findings at unit granularity and every node at file
  granularity;
- `findings` keeps the findings and their neighbours at either granularity;
- `all` keeps every node.

`--context` sets how many hops of neighbours a trimmed diagram keeps around each finding. `0`
keeps the flagged nodes alone, and the default `1` adds their immediate neighbours:

```console
$ deadhead graph coupling --granularity unit --focus findings --context 0 examples/placement
```

## Find dead code

The `reachability` view draws the graph behind `unreferenced`. A root is public or reached
from top-level code, and a dead node is a private definition no root reaches:

```console,excerpt
$ deadhead graph reachability --granularity unit examples/reading
  subgraph contacts_py["contacts.py"]
    d2["_legacy_header"]
  class d2 dead
```

## See the clone clusters

The `clones` view joins the files or units each duplicate cluster spans. A solid link is an
exact clone and a dotted one a near-miss:

```console,excerpt
$ deadhead graph clones examples/clones
  invoices_py -.- quotes_py
  invoices_py --- quotes_py
```

The view only draws clusters, so `--focus` and `--context` do not change it.

## See what a change did

The `change` view draws the file graph at a git revision against the working tree, keeping
only the edges whose weight moved. Name the revision with `--base`; the view errors without
one. Here an edit makes `orders.py` call into `shipping.py`:

```python,file=src/orders.py
from shipping import shipping_cost


def order_total(items):
    return sum(item.price * item.quantity for item in items)


def apply_discount(total, code):
    if code == "TENOFF":
        return total * 0.9
    return total


def order_due(order):
    return apply_discount(order_total(order.items), order.code) + shipping_cost(order)
```

```console,excerpt
$ deadhead graph change --base origin/main src
  orders_py ==>|new: shipping_cost| shipping_py
```

The arrow shows the state of each edge, so the diagram reads without colour:

| Arrow | Meaning | Label |
| --- | --- | --- |
| `==>` | added, or carrying more references than before | `new: <names>`, or `+N <names>` |
| `-.->` | fewer references than before, or gone | `-N`, or `gone` |

The label names the definitions the edge gained. An edge that lost references names nothing,
since those definitions are gone from the working tree. A change that rewired nothing prints
the header and no edges.

deadhead follows the renames git detects. A renamed file's references at the base count under
its new path, so a rename alone draws nothing, at either granularity. When an edge into a
renamed file does move, its node reads `src/c.py (was b.py)`, with the old path in full if
the file also changed directory.

The scalar rules report a function that got worse, and the architecture rules report a pair
of directories or a file that crossed a band. A change can add thirty references without
pushing any one thing past a threshold. This view shows whether the edit stayed in one place.
An extraction shows as a paired gain and loss: ten files each grow an edge
into the new file and thin their edge into the old one by as much. An edge nobody expected is the thing to ask
about.

### Inside one file

The file view draws nothing for an edit inside one file, since such an edit
moves no file edge.
Pass `--granularity unit` to draw each file's own references, one subgraph per file:

```console,excerpt
$ deadhead graph change --base origin/main --granularity unit src
  subgraph src_orders_py["src/orders.py"]
  orders_py_order_due ==>|new| orders_py_apply_discount
  orders_py_order_due ==>|new| orders_py_order_total
```

An arrow runs from the unit that named a definition to the unit holding it, weighted by how
often it named it. A constant or lookup table at file scope is a node of its own.

deadhead matches units across the two revisions by name, then by body. A function renamed with
its body intact is one node labelled `new (was old)`. Two identical stubs renamed at once are
ambiguous, and deadhead reports both as a deletion and an addition. Overloads merge into one
node per name. Files appear heaviest mover first, and a file whose units never moved is left
out.

Every file with a moved edge appears. On a large change that is more diagram
than anyone reads. Point the view at a focused diff or a single directory.

## Use the project's configuration

`deadhead graph` reads `.deadhead.toml` and takes the same config, script and
cache options as `deadhead check`, `--library` included. The coupling and reachability overlays
then match the findings `deadhead check` reports. Pass `--no-config` to score against the
built-in defaults, as Dendro.jl's `mermaid` does. [Differences from
Dendro.jl](../reference/divergences.md#a-diagram-reads-the-projects-config) explains.

# Your first scan

In this tutorial we scan a small Python project, read what comes back, and turn the
result into something a build can fail on. Along the way we meet the two scores every
finding carries, the error floor, the ratchet against a git commit, and an inline
directive that accepts one finding.

You need `deadhead` on your `PATH` (see [Install](../index.md#install)) and `git`.

## Make a project

Create a directory for the project and make it a git repository:

```console
$ mkdir shop
$ cd shop
$ git init
```

Create `src/orders.py`:

```python,file=src/orders.py
def order_total(items):
    return sum(item.price * item.quantity for item in items)


def apply_discount(total, code):
    if code == "TENOFF":
        return total * 0.9
    return total
```

Create `src/shipping.py`. It holds one function that grew a branch for every case
somebody asked for:

```python,file=src/shipping.py
def shipping_cost(order):
    if order.country == "NZ":
        if order.total > 100:
            return 0
        else:
            if order.express:
                return 15
            else:
                return 5
    else:
        if order.total > 200:
            if order.express:
                for item in order.items:
                    if item.fragile:
                        if item.weight > 10:
                            return 60
                        else:
                            return 40
                return 30
            else:
                return 0
        else:
            if order.express:
                return 45
            else:
                return 25
```

## Run it

Scan the `src` directory:

```console
$ deadhead check src
src/shipping.py:1  shipping_cost  cognitive_complexity 29 (high)
src/shipping.py:1  shipping_cost  nesting_depth 6 (high)
```

deadhead built nothing and ran nothing. It parsed the two files and measured the
syntax.

## Read one line

Take the second line:

```text
src/shipping.py:1  shipping_cost  nesting_depth 6 (high)
```

Left to right, it gives the site and the function there, then the metric and its value.
`high` is the fixed band, the same threshold whatever codebase this is.

A larger codebase adds a second judgement beside the band: the value's percentile among the
other functions in the scan, as in `cyclomatic 10 (ok; p97)`. The text report lists a finding
its percentile alone fired only under `--all`. deadhead ranks a metric only once
a scan holds 20 functions to rank it against, so this three-function project shows bands
alone. [Two scores](../explanation/scoring.md#two-scores) explains why deadhead keeps both.

## Read the top, not the whole thing

Once a codebase is large enough to rank, the report with `--all` never comes back empty. Its
job is triage: it puts the outliers where you will see them, and you stop reading when the
lines stop being interesting. Every such codebase has a most complex function, so something
always ranks at the top.

## Ask what would fail a build

A gate needs a question a clean codebase can answer with nothing. Add `--check`:

```console,status=1
$ deadhead check --check src
src/shipping.py:1  shipping_cost  cognitive_complexity 29 (high)
src/shipping.py:1  shipping_cost  nesting_depth 6 (high)
```

Only the findings at the `high` band count, and `deadhead` exits with status 1. Notice that
nothing in this list depends on the percentile, so the same code fails the same way
whatever else is scanned beside it.

## Accept what is already there

`shipping_cost` predates this tutorial, and we are not going to rewrite it today. Commit
the project as it stands:

```console
$ git add .
$ git commit -m "Start the shop"
```

Now ask what changed since that commit:

```console
$ deadhead check --check --since HEAD src
No findings.
```

`--since` is the ratchet. It reports only the error-severity findings the commit did not
already have. This change added none, so `deadhead` exits with status 0. The two findings on
`shipping_cost` still exist, and the ratchet leaves them alone because they are old.

## Make a change

Add `src/receipts.py`, with a function that deletes a receipt file:

```python,file=src/receipts.py
import os


def forget_receipt(path):
    try:
        os.remove(path)
    except FileNotFoundError:
        pass
```

Stage it, so git sees the new file:

```console
$ git add src/receipts.py
```

Ask for the findings on the lines this change touched:

```console
$ deadhead check --base HEAD src
src/receipts.py:7  empty_catch (high)
```

`--base` scopes the report to the change, so it leaves `shipping_cost` out. The scores
still come from the whole corpus.

Run the ratchet again:

```console,status=1
$ deadhead check --check --since HEAD src
src/receipts.py:7  empty_catch (high)
```

This time it fails. The `except` clause swallows the exception, and that finding is new.

## Accept one finding

Here the code swallows the exception on purpose: when the receipt has already gone, the
function has done its job. Say so in the code. Replace `src/receipts.py` with:

```python,file=src/receipts.py
import os


def forget_receipt(path):
    try:
        os.remove(path)
    except FileNotFoundError:  # deadhead-ignore: empty_catch
        pass
```

Run the ratchet once more:

```console
$ deadhead check --check --since HEAD src
No findings.
```

The directive names the one metric it accepts, so every other check still runs on that
line. A misspelt metric name prints a warning instead of quietly doing nothing. deadhead
marks the finding suppressed and keeps it: `deadhead check --format json src` still lists
it, with `"suppressed": true`.

## What we did

We scanned a project and read a finding's two scores. We asked what would fail a build,
then made that question adoptable on code that is not yet clean by ratcheting against a
commit. Finally we accepted one finding in the code, where the next reader can see it.

## Where to go next

- [How to gate CI on deadhead](../how-to/gating.md) runs the ratchet in GitHub Actions and
  annotates pull requests.
- [How to suppress a finding](../how-to/suppression.md) covers the other directives and
  ignoring whole paths.
- [Command line](../reference/cli.md) lists every subcommand and flag.

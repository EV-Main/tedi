Starlark that a workflow's buckets and a board's views run on their inputs. A script is a module of top-level
`def`s: `def on_<event>(ctx)` handles an event, any other `def` is a helper. An `on_*` that is no event of
where the script runs fails at load.

| where | event | when |
|---|---|---|
| a workflow's `on_enter` | `on_enter` | a move enters the bucket |
| a workflow's `rules` | `on_pull` | a pull stores the card |
| a view's `logic` | `on_changed` | what the view shows changed |
| a view's `logic` | `on_seen` | the view is on screen |

## `ctx`
A workflow's, as a hook library reads it (`tedi_hooks`):
- `ctx.card`, `ctx.params` (the hook's own, beside `script`), `ctx.workflow`, `ctx.now`
- `ctx.move` (`{from, to, mover}`, `on_enter`) or `ctx.current` (the state it sits in, `on_pull`)
- `ctx.edit(field, value)`: `title`, `labels`, `assignees`, `body`, `state`; `on_enter`
- `ctx.reject(why)`: the move lands nothing; `on_enter`
- `ctx.move_to("bucket/leaf")`: `on_pull`

A view's, in the viewer's browser:
- `ctx.cards(query = None)`: the cards the view shows, narrowed by `query` (the board's: `state:pull_requests/review`,
  `assignee:@me`, …), each a dict as the board holds it (`c["link"]`, `c["title"]`, …)
- `ctx.me`, `ctx.now`
- `ctx.memo`: what `ctx.remember` last kept for this viewer and view; `None` before
- `ctx.badge(n, box = None)`: on the view's tab, or the column `box`'s; `n` above 0 a count, `True` a dot, `0` or
  `False` none; `on_changed`
- `ctx.remember(value)`: any JSON-shaped value; `on_seen`

```python
def on_seen(ctx):
    ctx.remember([c["link"] for c in ctx.cards("assignee:@me")])

def on_changed(ctx):
    seen = ctx.memo or []
    ctx.badge(len([c for c in ctx.cards("assignee:@me") if c["link"] not in seen]))
```

## Running
- **Writes buffer**: a call's writes apply once it returns. One that fails, or passes a cap, applies none.
- **Caps**: per load and per call, `TICKS` calls and loop iterations and `HEAP` bytes (consts in `src/lib.rs`), 100 frames deep.
- **Dialect**: Starlark's standard, without `load`; `json` beside the builtins. No IO, no clock but `ctx.now`.

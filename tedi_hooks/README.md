Workflow hooks: what entering a bucket does, and how a pull moves a card. A workflow file names each hook
beside its parameters:

```toml
[[buckets]]
name = "done"
on_enter = [
  { builtin = "status", status = "done" },
  { lib = "libmine.so", symbol = "my_hook", any = "param" },
  { script = "def on_enter(ctx):\n    ctx.edit('labels', ctx.params['label'])\n", label = "shipped" },
]

[[rules]]
builtin = "on_pr"
state = "open"
to = "in_review"
forward_only = true
```

Builtins: `on_enter` — `assign_mover`, `status{status}`, `reject{reason}` (refuses people, never rules);
rules — `on_pr{state}`, `on_status{status}`, `closed_for{after}`, each with `to`, `forward_only`
and `from` (bucket paths it may move out of). Presets in `presets/` are written the same way.

`bottlenecks = "selected"` at the top names the leaf an open issue in the tree of a Bottlenecks is shown no earlier than.

A config names a workflow (`board.workflows.<name>`) as `preset:<name>`, a workflow file's path, or the workflow written out in place; a library path in one written out is absolute.

## A script
Starlark ([`tedi_script`](../tedi_script/README.md)) defining `on_enter` under `on_enter`, `on_pull` under `rules`; a script defining neither for where it sits fails at load. Its `ctx` reads what a library's context holds and asks through the same three writes, buffered the same way.

## A hook library
Any language with a C ABI: include [`tedi.h`](tedi.h), export a `TediHook` under the symbol the workflow names
([`examples/close.c`](examples/close.c)). The host loads it once at startup and checks its `abi_version` against
its own; a mismatch is refused there. A change to `src/abi.rs` bumps `TEDI_ABI_VERSION`.

- **Reads** are JSON (`host->context`): the card as the board shows it, the hook's params, the workflow, now,
  and the move (entering) or the current state (a rule).
- **Writes buffer.** `edit` / `reject` / `move_to` record what the hook asks; the host applies it after every hook
  of the move returned — all of its edits land, made against the card each hook was shown, or none do.
- **No unwinding** across the boundary: a Rust hook wraps its body in `catch_unwind`.
- Strings the host hands out live until the hook returns.

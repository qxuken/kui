---
status: proposed
date: 2026-12-29
---

# A Lua component can wait for an answer

## Decision

Expose [`kui.flow`](../../../crates/kui-lua/src/flow.lua) for placed Lua
components in this trial. Keep prompts in [`kit.ask`](../../../addons/kit/host/lua/kit/ask.lua)
alongside the rest of experimental Kit. Each instance owns at most one
suspended body. The [Rust driver in kui-lua](../../../crates/kui-lua/src/flow.rs)
owns the sessions, event dispatch, timers and cleanup. No script hooks
are installed or replaced. The Lua module provides the yielding functions,
renderer and result checks. A component returns nil, an emit or a dense
list of emits. Kit wraps plain action results in an `on_done` emit. The host
decides when and how to apply the result.

The runner preloads Kit prompts for its child extensions. Other hosts
can provide that Lua module separately. There is no new core event,
runner task type or C ABI. The routing fix below also benefits ordinary
components.

## First trials with short choice dialogs

Both apps load the [same extension](../../../addons/kit/samples/workflows/init.lua)
when started with `--workflows`. They exercise different consequences of
an answer.

- [Field Notes](../../../addons/kit/samples/field-notes/test/workflows.lua)
  copies the current note or the filtered list as Markdown or plain text.
  It skips the scope prompt when the only result is the open note. Changing the query retires
  the old instance. Only the host reads note contents and writes the clipboard.
- [Preferences](../../../addons/kit/samples/preferences/test/workflows.lua)
  offers a section reset when changes span sections. It confirms the
  affected count before applying defaults to the draft. The host keeps
  Undo and Save. The original single confirmation still uses a field.

I ran the same six headless UI cases against a temporary implementation
with explicit steps and the coroutine version. Both passed. The two
versions used identical host code, Kit controls and message shapes,
including tickets. The explicit version kept the step, scope and input
in a table. Both had to handle instance lifetime and stale answers.

| Nonblank Lua lines excluding comments | Explicit steps | Coroutines |
| --- | ---: | ---: |
| Two workflows and their dispatch table | 45 | 31 |
| Shared rendering, routing and lifetime management | 69 | 104 |
| Total extension, excluding tests and hosts | 114 | 135 |

The 14 lines saved in the workflows came from dropping step branches
and saved intermediate answers. Managing threads, validating suspension
and reporting cleanup failures cost more than that across these two
short sequences. These counts describe the initial helper before onboarding.

## Guided onboarding in Preferences

The third trial compares a [coroutine](../../../addons/kit/samples/workflows/guide/coroutine.lua)
and a [seven-state controller](../../../addons/kit/samples/workflows/guide/explicit.lua)
in the same app. They share [pages and validation](../../../addons/kit/samples/workflows/guide/pages.lua),
the renderer, component timer API, revision guard and Undo. Each driver
checks its own messages.
The name check simulates a device list locally. It exercises waiting
and retrying without a network service.

1. Enter a name. Invalid input retries immediately. After 700 ms a
   reserved name returns to the same field with the user's text intact.
2. Two-way sync asks how to resolve conflicts. Backup asks for an upload
   limit and retries invalid numbers. Review lets the user change branches.
3. Use settings starts a three-second grace period. Go back preserves
   the review, Apply now finishes early, and Stop setup discards the session.
   The first valid completion updates the draft once. Save stays separate.

Both passed the [same six UI scenarios](../../../addons/kit/samples/preferences/fixtures/onboarding.lua).
They cover both branches, repeated validation, Undo, changing branches,
cancellation and restart, resize during a wait and a concurrent draft edit.
In the initial desktop comparison, ten corresponding PNG captures were byte-identical.

## What the author writes

Count the application logic including all functions called by the
coordinator. Exclude the host, tests, Kit helpers and both drivers.
This gives the explicit version the benefit of a reusable driver too.

| Nonblank Lua lines excluding comments | Explicit steps | Flow |
| --- | ---: | ---: |
| [Explicit controller](../../../addons/kit/samples/workflows/guide/explicit.lua) | 40 | — |
| [Coordinator](../../../addons/kit/samples/workflows/guide/coroutine.lua) | — | 10 |
| [Device, sync and review](../../../addons/kit/samples/workflows/guide/subflows.lua) | — | 27 |
| Workflow logic | 40 | 37 |
| Shared page definitions and validation | 79 | 79 |
| Total with pages | 119 | 116 |

The difference in size is small. The useful change is how an author
reuses part of a conversation. The second caller, **Change sync…**,
calls `setup.sync(name, true)` to apply the answer immediately. It gets a complete
choice back, including any retries, and skips review. It needs no
knowledge of the branch's intermediate steps. A separate UI test
checks this shorter path and Undo. Reusing that part of the current
explicit machine would require a new entry at `mode` and an exit
before `review`, or a separately factored child machine.

In the longer flow the name validator waits on a timed prompt inside
`ask.input`. The field helper keeps the original spelling on retry.
In the explicit version `s.name` and `s.entered` survive the transition
from `name` to `checking`. Named transitions make Go back and Change
sync particularly easy to trace. They also give a debugger or saved
model an obvious place to read progress. Neither sample persists a wait.

The [explicit driver](../../../addons/kit/samples/workflows/guide/driver.lua)
is sample code. Its own event and unmount hooks handle the explicit steps. Authors using `ask.action` need only register the component.
The earlier standalone driver counts measured maintenance cost. They
are excluded from this comparison, which makes no speed claim.

Use coroutines for transient interactions that compose through function
calls. Prefer explicit steps when other parts of the app must inspect,
jump to or restore a step. Keep the API experimental while we learn
whether other extensions need additional ways to wait.

Before promoting a helper, look for a second workflow that can reuse
it unchanged. Check whether both workflows are easier to follow.
Include routing and cleanup when estimating the cost of maintaining
the library. When comparing the two controllers, count only the code
an extension author writes.

## A routing fix independent of coroutines

The launcher reached its owner, but the first answer arrived with a
group key as `at.instance` and no `at.component`. A button placed in
`kit/dialog`'s actions is keyed under that group for layout. Its
message belongs to the component that supplied the button. The
[fill stack](../../../crates/kui-core/src/runtime/fills.rs) now tracks
the placing frame across forwarded children and uses that frame for
event ownership. A memo can also change the key namespace without
changing the owner. A [core test](../../../crates/kui-core/tests/components.rs)
exercises direct and forwarded children with a plain Rust host.

## Why a component would wait

An export dialog asks for a format, then a set of rows, then confirmation.
The final question needs both earlier answers. A coroutine keeps them in
locals, including across calls to ordinary Lua functions. The author can
read the questions in the order a person answers them.

Here is a simplified example. The workflow receives a copy of the
document identity at launch. Each choice has a stable ID
and a label for display.

```lua
local ask = require("kit.ask")

local export = ask.action(function(doc)
  local format = ask.choice {
    title = "Which file format should we use?", dismiss = "Skip export",
    choices = { { id = "csv", label = "Use CSV…" }, { id = "json", label = "Use JSON…" } },
  }
  local scope = ask.choice {
    title = "Which rows should we export?", dismiss = "Skip export",
    choices = {
      { id = "selected", label = "Export selected…" },
      { id = "all", label = "Export all…" },
    },
  }
  local rows = scope == "all" and "all rows" or "selected rows"
  if ask.confirm {
    title = "Export " .. rows .. " as " .. format:upper() .. "?",
    decline = "Skip export", accept = "Export",
  } then
    return { id = doc.id, revision = doc.revision, format = format, scope = scope }
  end
end)
```

The host checks the document and selection revision before doing any
work. The extension makes a request. File access and success or failure
belong to the host. A control that can show another document should
also include the document identity in its placement key. Changing props
alone can leave the old conversation alive, and the router looks up the
**current** handler when it delivers the result.

For a single yes or no, keep a field. [Field Notes](../../../addons/kit/samples/field-notes/main.lua)
remembers the note ID and looks it up again on confirmation. That is
simpler. Keep explicit state for a form with arbitrary navigation, undo,
restoration after reload or a draft that other components must inspect.
A suspended Lua stack is transient and opaque to those consumers.

## Who advances the workflow

[ADR 0067](../0067-slots-fold-into-components.md) gives a placed component
an instance and a route back to its caller. A view can be skipped on
replay or evaluated twice during layout. An event gives the workflow
one specific opportunity to advance.

| Entry point | Responsibility |
| --- | --- |
| `components.export(env, props, inst)` | Look up the current question by `env.window.id` and `inst.key`. Draw Start or the question with its actions. Rebuilding has no effect on progress. |
| `LuaExtension::on_event` | Use `at.window`, `at.instance` and the expected component to identify the receiving placement. Start when idle or deliver one matching answer. |
| `LuaExtension::unmount` | Remove and close that instance. With a nil key, clear the whole window. Repeated cleanup is harmless. |

Keep the registry in the extension's interpreter, scoped to one
extension list. Two windows can use the same key. Several namespaces
can share an interpreter.

In a custom Lua handler `on_event(ev, at)`, read the
[envelope](../0047-an-event-arrives-as-the-message-its-handler-declared.md)
from `at`. A message can supply its own `ev.window`, for example.
For a placed component, `at.window`, `at.instance` and `at.component`
identify the receiver. When a child emits an event, `at.from` names
the emitting extension's namespace.

To make Escape and the Cancel button answer the same wait, create
one message with `local cancel = reply("cancel")`. For `kit/dialog`,
set `on_dismiss = cancel` and pass `on_press = cancel` to the Kit
button, as [Kit's dialog helper](../../../addons/kit/host/lua/kit/ask.lua)
does. For a plain Lua modal, set `modal = cancel` on the container
and `on_click = cancel` on the button.

A replacement can happen while its provider is building a parent.
The router retires the old instance through a reentrant handle before
drawing its replacement. This includes a different component at the same
key during a bounded layout retry. Use distinct keys for alternatives.
An omitted instance remains live until the final layout. For exclusive
picker and paste requests, settled draw order by default breaks ties when the
request depends on a changing layout or a forwarded child. A sibling
can set focus before a later view reads it. Running that view early
to predict the winner could change focus or issue commands for an
omitted child. An uncontested request follows its surviving owner.
An accepted request can opt into `retry_priority = "first"` to keep its
slot through the retry even if its return is uncertain. If the owner
disappears, Kui drops the command and requests a frame for another try.
This lets the extension choose between serving another caller now and
preserving a one-shot request. Neither rule needs speculative execution.
`Fill::presented` retires instances absent from that layout, once per
presented build. One removal uses a keyed lookup. Window cleanup
drains the window's remaining sessions.

The [router](../../../crates/kui-core/src/slot.rs) marks the receiving
instance for a fresh evaluation. Keep the question and its controls
within that instance. Resuming an unrelated instance would leave its
cached view valid and route its result through the wrong placement.
No global event listener or forced `fresh` flag is needed.

## Which answer counts

A button label cannot identify a question. In a standalone export
prototype, delivering a saved Confirm message from a cancelled JSON
export at the confirmation step of a new CSV export submitted the CSV
request. Both buttons said Confirm. Repeating this experiment with a
fresh ticket per question discarded the old message.

1. **Start.** Accept a declared Start action only while idle. Install
   the session at mount. Take it out of the registry during a resume. A repeated Start while busy has
   no effect. Never retain `env`, a drawing pen, a node tree or a host
   callback across a yield.
2. **Suspend.** Validate the yielded question and its unique choice IDs.
   Give it a ticket from an increasing counter shared by all placements in
   this interpreter. A redraw reuses it. Restarting or remounting never
   resets the counter. Attach it to every answer and dismissal, for
   example the message returned by `reply("csv")`. The `$flow` envelope
   carries the ticket and a local reply index. The answer stays in the
   interpreter, leaving `ev.value` and `ev.op` free for child data.
   Scope the rendered subtree to that ticket so a held press, stale
   dismissal or replayed child click cannot reach the next question.
   A replacement dialog inherits the original focus return target unless
   the app explicitly redirects focus (ADR 0003). Use `initial_focus` to
   choose an entry point without overriding that return target.
3. **Answer.** Check the owner, event kind, ticket and allowed choice.
   Ignore stale, duplicate and unrelated messages. Consume the ticket
   **before** resuming with a choice ID, field text or timeout. While running, reject
   re-entry. A new question gets a new ticket even if its choices match.
4. **Finish.** A successful resume can yield or return. Check
   the thread status to distinguish them. On return, validate the
   entire result before handing any emit to the ordinary event router.
   Only data crosses the boundary. An
   unwired prop has the usual Kui behavior and delivers nothing.
5. **Stop.** Cancel, Escape and outside dismissal invalidate the current
   ticket. Detach the session before calling `coroutine.close`, also on
   unmount, malformed yield or failed resume. Report the original error
   and any distinct cleanup error returned by Lua through the existing
   diagnostic path. During forced closure Lua runs all remaining guards
   but `coroutine.close` returns only the last error from that thread.
   Finish cleaning other owners even if one close fails. Never
   emit a partial result. A later Start can try again.

Allocate reply IDs when a renderer or deferred memo builder requests them.
Keep a cached reply bound to its original value for the recording's lifetime.
A fresh launch rejects child input from a previous run, using the
frame where a key or pointer gesture began, even on a later release. A failed deferred builder cancels its wait
before the timer can commit an unseen answer. While a prompt is active,
Kui checks child component failures on every draw, including failures in
other extensions with diagnostics off. Nested memos can still replay. Modal entry
owns initial focus so dismissal can return focus to the launcher.

The body runs inside Lua's yieldable `xpcall`. Capture the traceback before
unwinding and preserve the error object for `<close>`. Ordinary `on_unmount`
errors also reach the host diagnostic handler. This means a headless CLI
run can fail at shutdown even when the script uses no flows. The headless
runner forgets the main window before teardown. Lua extensions loaded
by the app inherit its error handler unless they install their own.

A wait releases control only when Lua yields. Expensive computation
between questions still blocks the UI. Discard sessions with the owning
interpreter and keep threads out of saved models, traces and reload data.

## Why keep this separate from runner tasks?

The [desktop runner](../../../crates/kui-cli/src/lua/runtime.lua) owns
the coroutine created by `kui.spawn`. An integer yield identifies a
pending operation. A question table is an error there. A waiting runner
call made in a separately resumed coroutine can take the blocking path.
The [packaged runner](../../../crates/kui-runner/src/app.lua) queues
tasks between frames and rejects a task that stays suspended.

A placed extension can use plain Lua in [different hosts](../0059-a-lua-extension-loads-in-every-host.md).
It needs neither runner service. Keep the workflow synchronous between
answers and let the host choose how to perform I/O after an emit. This
preserves the task contract in [ADR 0064](../0064-the-kui-runner.md)
and avoids granting an extension new services.

## When a clock is needed

[Component timers in alpha.95](https://github.com/qxuken/kui/blob/8df9ef6fc49c5239e1573eddb36b9a2e3a5a799c/docs/book/src/extensions.md#send-a-message-later)
give the onboarding timers the same owner as a click. A timed page
includes a delay in milliseconds. A timeout resumes it with nil.

- Record the pending wait in the handler. During the next actual view,
  arm `env.after(id, ms, msg)` once for that ticket. The delay starts
  when armed. For an absolute frame-clock deadline use
  `env.at(id, seconds, msg)`. Reusing a timer ID replaces its deadline.
  Rebuilding must leave an armed ticket alone. Replay preserves it.
- Give the timer message the ticket. Accept it only as a `timer` event
  for that wait. The first matching answer or timeout consumes the
  ticket. Cancel any remaining timer with `env.cancel_timer(id)` on
  the next view. Unmount removes owned timers. The ticket still guards
  against messages already in the event queue.
- Keep animation in Kui's transitions or the application's simulation.
  [Kit's toast](https://github.com/qxuken/kui/blob/8df9ef6fc49c5239e1573eddb36b9a2e3a5a799c/addons/kit/src/overlays.tl#L200-L245)
  separates expiry from entry, exit and reduced motion. A deadline
  cannot say whether a transition finished. `env.next_frame(id, msg)`
  delivers after a subsequent core frame, which can be a layout retry
  at the same time and can run while hidden. Desktop
  `kui.next_frame(fn)` runs before the view. Neither guarantees a
  picture reached the screen.

## Verification and limits

Run the [sample checks](../../../addons/kit/samples/workflows/README.md)
against a local build. The UI cases cover pointer, keyboard and
accessibility actions, Escape, cancellation, restart, clipboard contents,
reset scope and Undo. [Driver checks](../../../addons/kit/samples/workflows/check.lua)
cover the explicit controller and shared choice rules.
[Binding tests](../../../crates/kui-lua/tests/flows.rs) exercise the
router with real Kit dialogs, forwarded children, same-key replacements,
invalid replies and results, multiple failures and two headless window
cores sharing an interpreter. [Timer tests](../../../crates/kui-lua/tests/timers.rs)
cover start on mount, sleep, emit and removal while waiting.

A [CLI watch test](../../../crates/kui-cli/tests/run.rs) checks rollback
during a wait and replacement at an unchanged key while asleep. After a
successful reload, close the app interpreter's flows and invalidate each
window's cached component views and memos. Retain the ticket counter.
Cancel the prior timer before a surviving placement draws again and
discard queued timer messages carrying a retired ticket.
A successful save removes old component and unmount declarations.
A failed save restores them and preserves the suspended stack. Separately loaded extensions
have their own interpreters and lifetimes.

The trials use a simulated device lookup. Native multi-window interaction
and packaged distribution remain outside these headless checks.

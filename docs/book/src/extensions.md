# Extensions: components and slots

Two Lua plugins share a Rust window. The host puts a list of notes
in the body and leaves room in the toolbar. Each plugin adds a button
to that toolbar.

<a data-kui-example="340" href="live/gallery.html?example=tutorial/11_extensions">Live Lua extensions</a>

## Set up the project

Start with the [Rust project from Setup](setup.md#your-project).
It already depends on `kui-native`. Add the crate that runs the Lua scripts.

```bash
cargo add kui-lua
```

Copy the complete files below into your project. Create `11_extensions`
inside `src` because `include_str!` resolves each path relative to
`main.rs` at compile time.

| Source in the kui repository | Destination in your project |
| --- | --- |
| [11_extensions.rs](https://github.com/qxuken/kui/blob/main/examples/rust/tutorial/11_extensions.rs) | `src/main.rs` |
| [notes.lua](https://github.com/qxuken/kui/blob/main/examples/rust/tutorial/11_extensions/notes.lua) | `src/11_extensions/notes.lua` |
| [stamp.lua](https://github.com/qxuken/kui/blob/main/examples/rust/tutorial/11_extensions/stamp.lua) | `src/11_extensions/stamp.lua` |

Run `cargo run`. Choose **New note**, click **Note 4**, then click
**Stamp (0)**. The status line shows the selected note and which
plugin handled the last toolbar action.

## A guest in your frame

An **extension** is code a host loads to draw in its frame: a Lua
script, a C library, another Rust type. It does not get a window. It
gets a place in yours, and it draws there with the same nodes, on the
same frame, while you build it. What it draws is tagged with its
origin, keyed under its own name, and its events go to it first.

You load it under a **namespace** you choose, the way an import picks
an alias. The notes plugin below is `notes`, so its list is
`notes/list`:

```rust,noplayground
{{#rustdoc_include ../../../examples/rust/tutorial/11_extensions.rs:main}}
```

## A component: placed by name

The script says what it provides in a `components` table. Each entry
is a function from the environment, the host's props and the instance
to a tree — the same builders a Lua view uses:

```lua
{{#include ../../../examples/rust/tutorial/11_extensions/notes.lua:provides}}
```

The host places it where it wants it, as often as it likes, with props
in:

```rust,noplayground
{{#rustdoc_include ../../../examples/rust/tutorial/11_extensions.rs:component}}
```

Each placement is an **instance**, keyed by where it is (or by a `key`
prop). Its nodes are keyed under the instance, so two lists never share
a key.

## Its events are your messages

The script hears its own nodes' events in `on_event`. It answers the
host by raising one of its component's events with `emit`:

```lua
{{#include ../../../examples/rust/tutorial/11_extensions/notes.lua:events}}
```

`emit("on_pick", …)` arrives as whatever the host passed for `onPick` —
here `Msg::Picked` — with the plugin's fields in the event's field,
named for the prop without its `on`: `pick`. The host never learns the
plugin's own messages, and the plugin never learns the host's.

## A slot: placed by everyone

A component is placed by name, so the host has to know it. A toolbar
that plugins add buttons to is the other way round: the host knows the
place, not who will fill it. That is a **slot**:

```rust,noplayground
{{#rustdoc_include ../../../examples/rust/tutorial/11_extensions.rs:slot}}
```

A plugin contributes by naming the slot and one of its own components:

```lua
{{#include ../../../examples/rust/tutorial/11_extensions/notes.lua:contributes}}
```

The stamp plugin contributes too, with `order = -1` to go first:

```lua
{{#include ../../../examples/rust/tutorial/11_extensions/stamp.lua}}
```

The slot places contributions as siblings in the host's container,
in increasing `order`. Ties keep plugin load order. Both buttons
receive the slot's props and raise `Msg::Ran`. The `from` field
identifies the plugin.

```rust,noplayground
{{#rustdoc_include ../../../examples/rust/tutorial/11_extensions.rs:on_event}}
```

A slot's name is any string. The convention is `owner.place` — your
app's name, then the place — so two apps' plugins never meet by
accident. A slot nobody contributes to draws nothing and says nothing:
whether it is drawn at all is your view's call.

## Replayed unless something changed

An instance whose props are what they were, and that read nothing that
changed, is not asked again: kui pushes last frame's nodes back. That
is what makes a plugin cheap — and it is why the host passes a
`revision` to the list. "New note" changes the list's state from a
*different* instance, the toolbar button, and the list's own props are
the only thing the host can see change. Pass what moves as a prop, or
`fresh: true` to be asked every frame.

## Send a message later

A component can give itself a one-shot message. For example, Kit's toast
starts a timer when the message changes and cancels it while the pointer
is over the toast. In Lua, these calls belong in the component's view.

```lua
if hovered then
  env.cancel_timer("expire")
elseif message_changed or pointer_just_left then
  env.after("expire", 3000, { kind = "dismiss" })
end
```

After the first frame at or past the deadline, the component's
`on_event` gets `ev.event == "timer"`, `ev.kind == "dismiss"` and
the placement key in `ev.instance`. The driver can sleep until the
deadline. Scheduling again under the same name replaces the message
and deadline, so only call `after` when you want the countdown to start
over. A replay keeps the original deadline. Removing the component
cancels its timers, even if another component takes its key.

Rust's `ui.after(id, ms, message)` uses milliseconds too. Both bindings
also offer `at(id, seconds, message)` for an absolute time on the frame
clock, `next_frame(id, message)` for the frame after this one and
`cancel_timer(id)`. Each instance has its own names. The host has its
own set per window and can schedule from a handler through `Core`.

## Wait for a reply in Lua

A placed component can describe a sequence of interactions as a function.
Load `kui.flow` in the extension. The binding runs the function
once per placement, starting with a message on the next frame.

```lua
local flow = require("kui.flow")

components = {
  confirm = flow.component(function(props)
    local accepted = flow.wait(function(reply)
      return row {
        button { label = "Cancel", on_click = reply(false) },
        button { label = "Continue", on_click = reply(true) },
      }
    end)
    if accepted then return emit("on_done", { id = props.id }) end
    return emit("on_cancel", {})
  end),
}
```

The renderer may run repeatedly. It builds the tree and declares messages.
The body advances only on an event. `reply(value)` creates a message with
an opaque token. Kui keeps the answer in this wait, so a child can supply
`ev.value` or `ev.op` without changing it. Each wait gets a new subtree
key. A press that began on an earlier question cannot answer the next one.
Kui ignores OS key repeats for launches and answers. A custom `on_event`
can check `at.key_repeat` for the same distinction while accepting edits.
A memo builder can call `reply` or reuse a message from the same wait. Kui keeps that answer
while the recording is live. Include changing inputs in the memo dependencies.
For custom modals use `initial_focus = true` to pick an entry control and
preserve the launcher as the return target. Setting `key_focus = true` on
a replacement explicitly overrides restoration under ADR 0003.
`flow.wait(draw, ms, edit)` passes `(reply, change, ticket)` to the renderer.
Wire the optional `change` message to a field's `on_change`. The synchronous
`edit(ev)` callback can update the field without resuming the body.
The wait returns the answer and event, or nil and the timer event on expiry. `flow.sleep(ms)` waits without drawing a prompt.
Only one answer wins. Removing the placement or calling `flow.cancel()`
closes the suspended body and its Lua `<close>` locals without an emit.

For a repeatable action, pass a second function to `flow.component`.
It receives `(props, start)` and returns a control wired to the start
message. While busy, `start` is nil. The body receives props from launch.
Give the placement a new key to retire a conversation when the underlying
object changes. Reusing the same component and key across a layout
retry keeps one-shot commands issued directly by that component, even
if its props change. Use distinct keys when the switch should cancel them.

Only one file picker and one paste request can be pending at a time.
By default (`retry_priority = "settled"`), a stable owner keeps priority on a layout retry. Kui decides when the
caller asks. It uses declarations that parents have already returned.
For parents yet to draw, changed props or a change to the layout,
focus or pending requests they observed makes the child's reservation
uncertain. Forwarded children also depend on whether their receiver draws them. In these
cases the first request in settled draw order wins. An uncontested
request follows its returning owner.

Use `retry_priority = "first"` to reserve a slot for the first accepted
request through a layout retry. Choose separately for each operation.

```lua
local accepted = env.request_files { tag = "import", retry_priority = "first" }
env.request_paste { retry_priority = "settled" }
```

The accepted request sets the rule. If its owner disappears, a
`"first"` reservation expires without sending a command. Kui schedules
another frame so a blocked caller can ask again. Kui never runs a child
early to decide who wins.

A rejected request stays rejected even if a later action removes the
owner. For example, if moving focus should hide the previous requester,
move focus before asking for the picker. Check the return value of
`request_files` and try again on a later frame if needed.

Give different components in alternative lazy branches
distinct keys, too. Drawing another component at a flow's key closes the
flow immediately, even if a layout retry brings it back. Simply omitting
a component during the first pass of `build_settled` preserves its wait
when the final layout restores it.
Use only the flow waits in the body. Keep work between waits short and
leave file or network operations to the host. A suspended stack lives
only as long as its interpreter.

A `flow.component` body returns one `emit(...)`, a dense list of emits,
or nil. Use event prop names such as `on_done` or `onDone`. Kui checks
the whole list before routing any part. With Kit,
`require("kit.ask").action(run)` wraps that contract. It passes `props.input`
to `run` and wraps a non-nil data result such as `{name = "Ada"}` in
`emit("on_done", result)`. Returning nil finishes silently in both cases.

The Lua binding owns the session for each window, placement and component.
It reserves the `$flow` message envelope and `$kui.flow` timer ID on these
placements. Script handlers still receive ordinary messages and unmounts.
Errors in `on_unmount` reach the host error handler even in scripts without
flows. Lua extensions loaded by an app inherit its error handler unless
they install their own. In a normal headless CLI run, a cleanup error
changes a successful exit to status 1. The CLI closes waits before `on_exit`.
Failure to draw a prompt, including a failed child component, cancels the
wait and reaches the host error handler. Its timeout cannot commit a result.
A successful CLI watch reload closes the old app's flows and rebuilds the
views. Declare `components` and `on_unmount` at the top level so every
reload installs them. When the model survives a save, Kui skips `init()`.
Under watch the app resolves component names at draw time, including
placements from other extensions. A failed reload, including an invalid
component declaration, restores the declarations and preserves pending
waits. Extensions loaded into separate interpreters retain their own lifetimes.

## The test

The [headless driver](testing.md#rust-apps) loads extensions too.
Run `cargo test` in your project to check the toolbar order, messages
and note selection.

```rust,noplayground
{{#rustdoc_include ../../../examples/rust/tutorial/11_extensions.rs:tests}}
```

From a checkout of kui, the example belongs to `kui-lua`.

```bash
cargo test -p kui-lua --example tutorial_11_extensions
cargo run -p kui-lua --example tutorial_11_extensions
```

## The other bindings

| Binding | Place the named list | Invite toolbar contributions |
| --- | --- | --- |
| Node | `<component name="notes/list" props={props} />` | `<slot name="app.toolbar" props={props} />` |
| Lua | `component("notes/list", props)` | `slot("app.toolbar", props)` |
| C | `kui_component` | `kui_slot` |
| Odin | `kui.component` | `kui.slot` |

The [C host](https://github.com/qxuken/kui/blob/main/examples/c/features/slots/host.c)
uses the return value of `kui_slot` to count the components placed.
The [plugin](https://github.com/qxuken/kui/blob/main/examples/c/features/slots/panel.c)
lists its components in `kui_ext_components` and the ones it adds to
slots in `kui_ext_contributions`. Both exports are optional. The host
reads them at load time.

In [Apps in Lua](runner.md), the whole app is a Lua script and the kui
runner supplies the host.

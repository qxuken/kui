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

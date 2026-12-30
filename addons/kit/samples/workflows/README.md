# Waiting for answers in Kit

Two desktop samples share a Lua extension using `kui.flow` and `kit.ask`. Run these from the repo
root with the local build. Earlier binaries misroute button events from
a dialog's action group.

```sh
cargo build --locked -p kui-cli
target/debug/kui run addons/kit/samples/field-notes -- --workflows --db :memory:
target/debug/kui run addons/kit/samples/preferences -- --workflows
```

- **Field Notes** — choose **Copy…**, then the current note or the whole
  filtered list, and finally **Copy text** or **Copy Markdown**. When the open note is the only
  result, the first question disappears. Unpin it in Pinned and you can
  still choose between the open note and a different visible result. The app writes the clipboard.
- **Preferences** — edit Device name in General and Kept for in Sync.
  Choose **Reset…** while in Sync. Pick **Reset Sync…**, confirm and check
  that the device name survives. Undo restores both edits. Resetting
  only changes the draft. Save is still a separate action.

## Guided setup with two controllers

Run one command at a time. Both open the same Preferences app.

```sh
target/debug/kui run addons/kit/samples/preferences -- --onboarding coroutine
target/debug/kui run addons/kit/samples/preferences -- --onboarding explicit
```

Choose **Start setup…**. Try `Studio` to fail a simulated 700 ms
availability check. Replace it with `Office`. Pick **Back up only…** and
try `10001`, then `1500`. Choose **Use settings…**, then **Go back…**
within three seconds. Choose **Change sync…**, **Sync both ways…**, and
**Ask me…**. Choose **Use settings…** again and wait. Only the two-way
choices should reach the draft. Undo restores the prior draft.

Compare [the coordinator](guide/coroutine.lua) and its [subflows](guide/subflows.lua)
with [the named steps](guide/explicit.lua).
Both use [the same pages](guide/pages.lua) and run the same
[onboarding tests](../preferences/fixtures/onboarding.lua).

## Reuse one part

```sh
target/debug/kui run addons/kit/samples/preferences -- --onboarding sync
```

**Change sync…** calls `setup.sync(name, true)` with the current device
name. The second argument selects final action labels for applying the
policy or validated upload limit directly to the draft.
Only the longer caller asks for a name, review and grace period.

## Writing a placed extension

The runner preloads [Kit prompts](../../host/lua/kit/ask.lua) in the
app and the Lua extensions it loads. A custom host can supply this
module beside the extension and mount Kit under `kit`. The low-level
[flow module](../../../../crates/kui-lua/src/flow.lua) comes with the Lua binding.

```lua
local ask = require("kit.ask")

components = {
  rename = ask.action(function(input)
    local name = ask.input {
      title = "What should we call this device?", field = "Device name", value = input.name,
      detail = "We’ll check the name and rename this device if it’s available.",
      submit = "Rename", dismiss = "Keep current name",
      validate = function(text)
        if text == "" then return "Enter a name" end
        ask.progress {
          title = "Is this name available?", detail = "Checking name…",
          dismiss = "Keep current name", delay = 700,
        }
        if text == "Studio" then return "Already taken" end
      end,
    }
    return { name = name, revision = input.revision }
  end),
}
```

Place it as `component("devices/rename", { key = key, label = "Rename…",
input = { name = name, revision = revision }, on_done = { kind = "renamed" } })`.
Read the result in `msg.done`. Use a revision in the key when switching
documents should cancel the prompt. Check that revision before applying edits.

| Call | Result |
| --- | --- |
| `ask.action(run)` | A repeatable launcher. Calls `run(props.input)` and emits its non-nil result on `on_done`. |
| `ask.input(spec)` | Text. `validate(value)` returns an error to retry or nil and an optional normalized value. A validator may wait. |
| `ask.number(spec)` | A whole number with optional inclusive `min` and `max`. `error` overrides the range message. |
| `ask.choice(page)` | The selected ID. Use a list of `{id = "save", label = "Save"}` records in `choices`. |
| `ask.confirm(spec)` | Supply a title, `decline` and `accept` labels. The first button returns false, the second true. |
| `ask.progress(page)` | Wait on a dismissible information page for `delay` milliseconds. |
| `ask.countdown(page)` | Supply `choices` and `delay`. Returns the selected ID or nil on timeout. |

Pages have a title and optional `detail` and `dismiss` labels. A review
uses `ask.choice` with actions such as **Change sync…** and **Use settings…**.
Use `ask.input` or `ask.number` for fields. Choice pages cannot contain a
field. Set `submit` to the final action label when a field applies the result
immediately. A normalized result must preserve the field type and any
whole-number and range restrictions. Teal checks the validator's problem string and accepts the optional
second result. Kui checks a flow's completion value at runtime.
The ID `cancel` is reserved. Escape and dismissal stop the whole flow.
Declining a confirmation or going back is a normal answer.
A disabled launcher can explain why via its `tooltip` prop.

The low-level `flow.component` body returns nil, one emit, or a dense
list of emits. `ask.action` accepts the data itself and supplies the
`on_done` emit. A malformed list fails before any part can be delivered.

For custom UI use `flow.wait(draw, ms, edit)`. The renderer receives
`(reply, change, key)`. Use `reply(value)` for an answer, `change` as
the message for a field's `on_change`, and the key for that wait's
input identity. The optional `edit(ev)` callback updates local state
without resuming the body. Keep it synchronous. Kui scopes each wait's
interactive subtree and dispatches replies directly. No script hook is
required. The `$flow` envelope and timer ID `$kui.flow` are reserved on
flow placements. The binding passes ordinary events to the script and
runs its unmount hook even when cleanup reports an error.

## Running the checks

Either flag loads this sibling directory from a source checkout. The samples
still run independently without it. [init.lua](init.lua) contains Copy, Reset
and both setup entry points. [The explicit driver](guide/driver.lua)
handles messages for the state machine independently.
The host reads the notes, writes the clipboard and applies draft edits.

```sh
cargo test --locked -p kui-lua --test flows --test timers
target/debug/kui test addons/kit/samples/field-notes
target/debug/kui test addons/kit/samples/preferences
target/debug/kui run addons/kit/samples/workflows/check.lua --headless
```

The [design record](../../../../docs/adr/drafts/a-lua-component-can-wait-for-an-answer.md)
compares all three workflows with explicit state machines.

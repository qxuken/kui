# kui

A UI core with bindings for Rust, C, Odin, Node and Lua. A view declares
a tree of nodes on every frame, and what the user does comes back as
data.

## Nodes and names

**Key**:
The identity a node keeps across frames, derived from its path in the
tree. Events name their node by it.
_Avoid_: id, hash

**Key label**:
The name a view opens a node under, unique among its siblings. `keyOf`
turns it into a key and `labelOf` turns a key back into it.
_Avoid_: label (that is the accessible name), id

**Label**:
The accessible name a reader hears for a node. It is not a key label.
_Avoid_: name, title

**Rule**:
One entry of a node's `when` list: a condition set and the props it sets
while every condition holds (ADR 0069). Every matching rule applies, in
order.
_Avoid_: breakpoint, style variant

**Condition**:
One fact a rule tests: the node's own size, the window's size, a system
setting (dark, reduced motion, contrast, platform, scale) or the node's
state (hovered, pressed, focused).
_Avoid_: query (that is the lazy form's), media query

**Table**:
Cells in rows that a reader hears by row and column: a node of role
`table` holding `row`s of `cell`s, header cells among them, or a layout
`table()`, which implies those roles. With a focusable cell it is a
composite moved through in two dimensions (ADR 0070). A table that moves
whole rows is a `list`.
_Avoid_: grid (that is CSS layout)

**Container**:
A node that reads its own size in an axis, so its size there does not
come from its content.
_Avoid_: box, wrapper

## Events and messages

**Event**:
Something that happened, delivered with its event kind, the key of the
node it happened to, and its payload.
_Avoid_: message (that is the app's value inside it)

**Event kind**:
Which event it was: a drag, a click, a submit. It rides beside the
payload, not inside it.
_Avoid_: type, kind (that belongs to the app's message)

**Message**:
A value the app defines, declares on a node (or on a playback or a file
dialog), and receives back in `update`. What a handler names is "the
handler's message".
_Avoid_: action, command, tag

**Handler**:
A row that names the message an event arrives as: on a node, `onClick`,
`onDrag`, `onChange` and the rest; on a window, a key of its
`windowEvents` group or of its `windows` entry; on the menu bar,
`onMenu`. Nothing that declares no handler for an event hears it.
_Avoid_: listener, callback, subscription

**Payload**:
Everything an event carries: the handler's message plus the event
field, if the event has one.
_Avoid_: using it for a part of the payload

**Event field**:
The one field the core writes into a handler's message, named after the
event's kind (`drag`, `change`, `hover`). It holds that event's data.
Its type is spelled `With<Event>`: `WithDrag`, `WithEditChange`.
_Avoid_: payload, event data, tag data

**Window event**:
An event about a window rather than a node: a resize, its keyboard
focus, a system setting, the fonts, the modifiers, the OS's documents.
It arrives as the message the window's root declared in its
`windowEvents` group. A window's opening, closing and a popup's
dismissal arrive as the messages on its `windows` entry.
_Avoid_: root event (there are none since ADR 0048), global event, core
message

## Extensions

**Extension**:
Code a host loads to draw in its frame: a Lua script, a C library, a
Rust type. It is loaded under a namespace the host chooses.
_Avoid_: plugin (fine in prose, not as a type), module

**Namespace**:
The word a host loads an extension under, which fronts every component
name it provides: `fs` in `fs/panel`.
_Avoid_: prefix, scope

**Built-in control**:
A control the core draws directly, such as a button, checkbox or slider.
Every binding can place it without loading an extension. Rust exposes
these controls through `widgets::` ([ADR 0034](docs/adr/0034-stock-controls-over-the-roles.md)).
_Avoid_: stock control, component

**Component**:
Something an extension provides by name and a view places with
`component("ns/name", props, children)`, as often as it likes. Its
`on_*` props are the messages its events arrive as. An extension's
`view` is its component `root`.
_Avoid_: slot (since ADR 0067 that is a place many extensions append
to), built-in control

**Slot**:
A place a view declares by name (`slot("app.toolbar", props)`) where every
loaded extension that contributes to that name appends one of its
components. The name is any string, by the convention `owner.place`.
_Avoid_: hook, extension point, island; and the old meaning (one
extension's named place, folded into components by ADR 0067)

**Instance**:
One placement of a component, keyed by its position or its `key` prop.
It is kept and replayed while its props and what it read stay the same.
An event names the instance its node was drawn in.
_Avoid_: slot, fill (that is the drawing of an instance)

## Editors

**Seed**:
The text a new editor starts from (`initial`). After the first frame
the editor owns its text.
_Avoid_: default value, initial value

**Value**:
The text a view declares for an editor on every frame. When it differs
from the editor's text, the editor is brought to it.
_Avoid_: controlled text, model text

## Kit styling

**Skin**:
Kit's visual treatment of controls and tool surfaces, including their
shapes, borders and label conventions.
_Avoid_: content theme

**Content theme**:
A reusable look for Kit content: its colours, typography and visual
rhythm, independent of the arrangement of content.
_Avoid_: layout preset, skin

**Layout preset**:
A reusable arrangement of content regions and their adaptive behavior.
_Avoid_: theme

**Style preset**:
A named pairing of a content theme and a layout preset whose parts remain
independently selectable.
_Avoid_: theme (when the arrangement is also being selected)

## Perf exploration

**Measurement scope**:
The part of a recording, or selected population of frames, whose costs
and frame statistics are being measured.
_Avoid_: window (which can also mean the app's native window)

**Span filter**:
A restriction on which spans contribute to an attribution result within
a measurement scope. It does not change that scope's frame population.
_Avoid_: scope, frame filter

**Inclusive time**:
A span's elapsed duration, including time inside its nested children.
_Avoid_: self time, CPU time (which is a separate measurement)

**Self time**:
A span's elapsed duration excluding time inside its nested children,
regardless of whether those children are visible under a span filter.
_Avoid_: inclusive time, CPU time
## Testing

**Test step**:
A driving action or explicitly named interval of a test, with its
before/after state and the events, messages and operations within it.
_Avoid_: step (unqualified near presentation reveals), frame

**Test-run artifact**:
The durable history of a test execution: its results, test steps,
captured state, drawings and effects, available after the app ends.
_Avoid_: trace (without distinguishing a performance recording)

**Drawing playback**:
Rendering a captured frame from its recorded drawing and resources,
independently of the app that produced it.
_Avoid_: execution replay, checkpoint restore

**State rendering**:
Constructing a fresh view from captured app state through its explicit
capture/render adapter.
_Avoid_: execution replay, runtime restore

## Presentations

**Deck**:
An ordered collection of slides presented as one talk or demonstration.
_Avoid_: slideshow, presentation document

**Slide**:
One audience-facing composition in a deck, which may include interactive
content as well as text and visuals.
_Avoid_: page, frame (those already have other meanings in kui)

**Slide key**:
The stable name of a slide within its deck, independent of its position
in the talk.
_Avoid_: node key, slide index

**Step**:
One position in a slide's reveal sequence, starting with its initial
composition and progressing through its staged content.
_Avoid_: slide (a slide can have several steps), animation frame

**Reveal**:
Content whose visibility depends on the current step of its slide.
_Avoid_: slide, transition

**Audience window**:
The window showing the deck to its audience, without the presenter's
private notes and controls.
_Avoid_: presenter window, stage (which could also mean a slide's canvas)

**Presenter window**:
The private view of a talk's notes, navigation, timer and slide previews.
_Avoid_: audience window, presenter screen (a screen is a physical display)

**Snapshot view**:
A noninteractive representation of a slide for previews and export,
without its live demonstration activity.
_Avoid_: live preview (which implies running the demonstration)

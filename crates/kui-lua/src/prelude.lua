-- kui prelude: injected before every extension script.
-- Views are plain tables — the same IR the Rust builders lower into.

-- A list's gaps closed: `{ a, cond and b or nil, c }` is how a view writes
-- a child that is sometimes there, but `#t` is a border, not a count, and
-- Lua 5.5's starts from a hint and stops at the first hole, losing `c`
-- (and the Rust walk reads `#t`). Straight out of a constructor every
-- positional value is in the array part, so `next(t, #t)` is an integer
-- exactly when one lies past a hole: the common case costs a length and a
-- `next`, and only a list with a gap is walked and closed up.
local math_type = math.type
local function close_gaps(t)
  local n = #t
  local k
  if n == 0 then k = next(t) else k = next(t, n) end
  -- past the array part `next` reaches the named keys: no child is left
  if math_type(k) ~= "integer" then return t end
  local last = n
  for key in next, t do
    if math_type(key) == "integer" and key > last then last = key end
  end
  local j = 0
  for i = 1, last do
    local v = rawget(t, i)
    if v ~= nil then
      j = j + 1
      t[j] = v
    end
  end
  for i = j + 1, last do t[i] = nil end
  return t
end

-- A container: its children's gaps closed, then its type.
local function seal(t, ty)
  close_gaps(t)
  t.type = ty
  return t
end

function row(t)
  t = t or {}
  return seal(t, "row")
end

function column(t)
  t = t or {}
  return seal(t, "column")
end

-- grid { row { text("name"), text("value") }, row { ... } }: a table
-- (docs/adr/0033) -- a column whose rows' children line up in columns,
-- each column as wide as its widest cell, so a label column sits at its
-- longest label with no width picked by hand. A cell's `width` sizes its
-- column (fit or a number is content, "grow" grows the column, a percent
-- takes its cut), a bare text is a cell held to its column, and the rows
-- are rows -- give them width = "grow" for the columns to grow into, and
-- their own gap, pad, bg, hover_bg, on_click. Every other key is the
-- column's. Named `grid` here because `table` is Lua's own.
function grid(t)
  t = t or {}
  return seal(t, "grid")
end

-- text("plain", opts) or text({ "plain ", { "bold", bold = true, color = 0x.. } }, opts)
-- The options are copied, not written into: a style table a script hoists
-- (`local mono = { size = 14 }`) and hands to several texts is several
-- nodes, not one table that ends up holding the last string.
function text(s, opts)
  local t = {}
  if opts then
    for k, v in pairs(opts) do t[k] = v end
  end
  t.type = "text"
  if type(s) == "table" then
    t.spans = close_gaps(s)
  else
    t.value = tostring(s)
  end
  return t
end

function button(t)
  t.type = "button"
  return t
end

-- The stock toggles (docs/adr/0034): checkbox { label = "Mute", checked =
-- muted, on_click = "mute" }, radio { ... }, switch { ... }. The state is
-- the model's: a press posts on_click and the view flips it. A checkbox
-- also takes mixed = true, the select-all box over a partial selection.
-- `label` is the name and the text both unless `text` says otherwise.
function checkbox(t)
  t.type = "checkbox"
  return t
end

function radio(t)
  t.type = "radio"
  return t
end

function switch(t)
  t.type = "switch"
  return t
end

-- radio_group { label = "Theme", radio { ... }, radio { ... } }: one Tab
-- stop whose arrows move the choice and press the radio they land on.
-- Takes every box row; a column by default.
function radio_group(t)
  t.type = "radio_group"
  return t
end

-- slider { label = "Volume", value_now = v, value_min = 0, value_max = 100,
-- value_step = 5, on_change = { kind = "vol" } }: the core turns the pointer
-- and the keys into that message with `change = { value, phase }` in it
-- (ev.event == "change"); store `ev.change.value` and draw the slider at it.
-- Without on_change the slider does not move.
function slider(t)
  t.type = "slider"
  return t
end

-- progress { label = "Upload", value_now = done, value_max = total,
-- value_text = "3 of 8 files" }: the slider's track and a fill, read-only.
-- A reader hears the value the view declares, and the new one each time it
-- moves on; without value_now it is busy. role = "meter" makes it a level
-- (a battery, a disk) rather than a task's progress.
function progress(t)
  t.type = "progress"
  return t
end

-- Single-line input with chrome: input { label = "name", value = name,
-- on_change = { kind = "name" }, on_submit = { kind = "go" }, on_cancel = ... }.
-- `value` is the text, declared every frame (or `initial`, a seed for a new
-- field); a change arrives as the on_change message with `change = { text }`
-- in it, Enter and Escape as on_submit and on_cancel as declared. A handler
-- left out still reports, as the field alone on its key.
function input(t)
  t.type = "input"
  return t
end

-- The stock select: dropdown { label = "language", options = { "English",
-- "Deutsch", { label = "Latin", id = "la", enabled = false } }, current = 2 }.
-- A field showing the choice in force that, clicked, opens the core's own
-- menu of the options under it; the choice arrives as the `on_menu` message
-- with `menu = { role, item }` in it (ev.event == "menu"), `item` the
-- option's label or id -- or, with no on_menu, as `{ menu = ... }` on the
-- field's key. `current` counts from 1, as a Lua list does; nil for none.
-- Named `dropdown` here because `select` is Lua's own.
function dropdown(t)
  t.type = "dropdown"
  return t
end

-- Bare editor: edit { key = "note", value = note, on_change = { kind = "note" },
-- multiline = true, autofocus = true, size = 14, ...spec props }. An edit
-- arrives as the on_change message with `change = { text }` in it, the whole
-- text after it; store it and declare it back as `value`, which the editor
-- is brought to wherever they differ. `initial` instead seeds a new editor
-- that then keeps its own text (env.edit_text(key) reads it). on_submit,
-- on_cancel and on_boundary report Enter, Escape and an edge; an editor
-- that declares none of them hears nothing.
function edit(t)
  t.type = "edit"
  return t
end

-- canvas { layers = { scenery, actors }, width = 640, height = 360 }:
-- immutable drawings in paint order, clipped to one node.
function canvas(t)
  t.type = "canvas"
  return t
end

-- image { id = handle, width = 16, sampling = "nearest", fit = "contain" }:
-- a registered image (an integer from env.add_image or the host).
-- `sampling` is "linear" (default) or "nearest"; `fit` is
-- "fill" (default), "contain" or "cover" -- how the pixels meet the box,
-- which is itself the same in every mode (docs/adr/0025).
function image(t)
  t.type = "image"
  return t
end

-- fragment { id = handle, params = {0.1, 0.2, ...}, animate = true, ... }: a
-- box the registered WGSL `id` paints (the host registers it with
-- Core::add_fragment and passes the handle in as a plain integer). An
-- ordinary node otherwise -- it lays out, rounds, clips, fades, takes input
-- and may hold children, which paint over it -- but it has no intrinsic
-- size, so give it a width and height or `fill`. `params` is up to sixteen
-- numbers the shader reads as four vec4<f32>; `animate` asks for a frame
-- every frame, which a fragment reading `time` needs.
function fragment(t)
  t.type = "fragment"
  return t
end

-- line { from = {x, y}, to = {x, y}, width = 2, color = 0x7f9cf5ff } or
-- line { points = {{x, y}, ...}, curve = true, ... }: a round-capped stroke
-- in the parent's box space, never in layout (it floats, sized to its own
-- bounding box). `width` is the stroke width, `color` the stroke colour;
-- `key`, `transition`, `opacity`, `on_layout` apply, and `on_click`,
-- `on_drag`, `on_hover`, `hoverable` hit by the stroke (docs/adr/0026).
-- `dash = {6, 4}` cuts it into 6 px marks with 4 px gaps, as seen (one
-- length is both, four are a dash-dot); a mark no longer than `width` is a
-- dot, and a gap the dots overlap closes; `dash_offset` starts that far
-- into the pattern.
function line(t)
  t.type = "line"
  return t
end

-- polygon { points = {{x, y}, ...}, bg = 0xd8863bff }: a filled polygon
-- through up to eight points in the parent's box space, the fill in `bg`,
-- placed like a line (never in layout; floats, sized to its own bounding
-- box). The outline may be concave. `key`, `transition`, `opacity`,
-- `on_layout` apply, and `on_click`, `on_drag`, `on_hover`, `hoverable`
-- hit by the outline (docs/adr/0025 decision 6, docs/adr/0026).
function polygon(t)
  t.type = "polygon"
  return t
end

-- path { d = "M60 60 L100 60 A40 40 0 0 1 60 100 Z", bg = 0xd8863bff,
-- fill_rule = "nonzero", width = 2, color = 0xffffffff }: any outline as SVG
-- path data (or `ops`, the flat op form), filled with `bg` by `fill_rule`
-- and stroked `width` wide in `color` when `width` is given, placed like a
-- line. Hit by its outline under the rule (docs/adr/0040). `rotate = 0.25`
-- turns it a quarter turn clockwise about `pivot = {x, y}` (the centre of
-- its box without one): the quad turns, the mask is drawn once (docs/adr/0041).
-- `dash` and `dash_offset` cut the stroke as a line's do.
function path(t)
  t.type = "path"
  return t
end

-- component("kit/card", { title = "Deploys", key = "deploys", on_close = { close = true } },
-- { text("body"), footer = { button { label = "OK" } } }): a component an
-- extension provides (docs/adr/0060), placed here and keyed by where it is
-- (or by `key`); its events arrive as the messages in its `on_*` props.
-- The third argument's list is the host children the component puts where
-- it calls `children()`, a named group where it calls `children("footer")`.
-- An instance whose props did not change is replayed; `fresh = true` asks
-- every frame.
function component(name, props, kids)
  if kids then
    close_gaps(kids)
    for k, v in pairs(kids) do
      if type(k) == "string" and type(v) == "table" then close_gaps(v) end
    end
  end
  return { type = "component", name = name, props = props, children = kids }
end

-- slot("app.toolbar", { on_run = { kind = "run" } }): a contribution slot
-- (docs/adr/0067) — every component the loaded extensions contribute to
-- the name (their `contributes`) placed here as siblings by ascending
-- `order` (ties in load order). Each gets these props. Events arrive as these
-- messages with `at.from` naming who raised them. An empty slot draws
-- nothing and says nothing.
function slot(name, props)
  return { type = "slot", name = name, props = props }
end

-- lazy { needs = { w = 320 }, render = function() return chart() end,
-- fallback = function() return text("too narrow") end }: a branch built
-- only when it can be shown (docs/adr/0069) -- `render` when the parent
-- offers the room `needs` names (`w`, `h` or both), laid out at exactly
-- that size, or while `query` (`{ width = { below = 700 } }`, the
-- parent's size, the window's or the environment's) holds; `fallback`
-- otherwise, and neither before the first layout. A bare child table with
-- a `render` function is the same thing; this names it for Teal.
function lazy(t)
  t.type = "lazy"
  return t
end

-- memo("fleet", { units = n, seed = s }, function() return column { … } end):
-- a part of the view built once and pushed again while `deps` hold
-- (backlog F285) -- the function runs on the first frame, and on every
-- frame after it only when `deps` differ (compared as values) or a fact of
-- the frame it read moved (a hover it asked about, a scroll, the theme);
-- otherwise what it built last is drawn again without calling it. `deps`
-- is everything the function reads that kui does not see: what it draws
-- from your model. `key` is a string, or an integer for a list's rows.
-- The function returns a node, a list of nodes, or nil. A memo inside a
-- memo is kept on its own.
function memo(key, deps, render)
  return { type = "memo", key = key, deps = deps, render = render }
end

-- In a component's function (`components.card = function(env, props,
-- inst) … end`): where the host's children of `group` go, the unnamed group
-- without one.
function children(group)
  return { type = "children", group = group or "" }
end

-- In `on_event`: raise the component's event `prop` ("on_close", or
-- "onClose" — either spelling finds the host's) with `fields`, which the
-- host hears as the message it passed for that prop.
function emit(prop, fields)
  return { ["$emit"] = prop, ["$fields"] = fields }
end

-- svg { data = "<svg …>", label = "Search", color = "$accent" } or
-- svg { src = "icons/search.svg", width = 16 }: an SVG document in a box
-- (docs/adr/0063). `mode` is "auto" (paths when it can, an image when it
-- cannot), "paths" or "image"; `fit` is "contain", "cover" or "fill";
-- `color` is what `currentColor` paints. A relative `src` is the
-- script's folder's.
function svg(t)
  t.type = "svg"
  return t
end

-- cells { rows=, cols=, lines={"row text", ...}, runs={{row, col, len, fg,
-- bg, flags}, ...}, cursor_at={row, col}, cursor_shape="block", cursor_color=,
-- size=, family= }: a terminal's screen as one node (backlog C20). Rows and
-- columns are 0-based in runs and the cursor; a run's fg or bg of 0 keeps
-- the default.
function cells(t)
  t.type = "cells"
  return t
end

-- audio { src = id, loop = true, volume = 0.5, paused = false, tag = {...},
-- key = "music" }: a playback retained by key while the view declares it
-- (present = playing, gone = stopped; volume/paused apply live). Draws
-- nothing. The host registers the sound and hands the id to the script.
-- `tag` is the playback's message: its end arrives as that message with
-- `sound = { phase, playback }` in it (ev.event == "sound").
function audio(t)
  t.type = "audio"
  return t
end

-- titlebar { title = "app" } draws the standard title; with children it
-- hosts custom content between the drag inset and the window buttons.
function titlebar(t)
  t = t or {}
  return seal(t, "titlebar")
end

function window_buttons()
  return { type = "window_buttons" }
end

-- menu_bar { menu = { { label = "File", items = { ... } } } }: the
-- application menu (docs/adr/0018-a-menu-bar-the-app-declares.md). `menu`
-- is what it is; where this sits is where its titles go when they have to
-- be drawn in the window. Nothing is drawn where the platform owns the bar
-- (macOS), so a view writes it once and is portable. A choice from it
-- arrives as `on_menu = msg`, with `menu = { role, item }` in it (ADR
-- 0048); a bar with no `on_menu` posts nothing.
function menu_bar(t)
  t = t or {}
  t.type = "menu_bar"
  return t
end

-- tooltip("hint") or tooltip { children }: a float hanging below the parent.
-- For the common hover-gated case use the `tooltip = "hint"` prop on a
-- row/column instead; the node form always draws.
function tooltip(s, t)
  if type(s) == "table" then
    t = s
  else
    t = t or {}
    t.value = tostring(s)
  end
  return seal(t, "tooltip")
end

function latency_graph()
  return { type = "latency_graph" }
end

-- latency_hud { at = { "end", "end" } }
function latency_hud(t)
  t = t or {}
  t.type = "latency_hud"
  return t
end

-- devtools_tab { name = "syntax", label = "Tree-sitter", component = "ts/panel",
--   props = { on_pick = { kind = "picked" } } }
-- devtools_tab { name = "syntax", label = "Tree-sitter", view = function()
--   return column { text("identifier 12:4") }
-- end }
--
-- A tab in the core's devtools panel (ADR 0032), beside facts, events,
-- tree and perf. The first form names a component a plugin provides: the
-- panel places it in the tab's body while the tab is on show, with `props`
-- and the panel's facts (ADR 0067); its events arrive as the messages in
-- `props`. The second is the script's
-- own content: `view` is called only while the tab is on show -- so a tab
-- nobody looks at costs its declaration and nothing else -- and the tree
-- it returns is drawn over the tab's body, the script's to hear as any of
-- its nodes. `view` takes no arguments; close over the `env` the script's
-- view received. Not a node: declare it anywhere in the tree, every frame.
function devtools_tab(t)
  t.type = "devtools_tab"
  return t
end

-- uniform_list(env, { key = "log", rows = 10000, row_h = 28, ... }, function(i)
--   return column { fill = true, on_click = { kind = "pick", row = i }, text("line " .. i) }
-- end)
--
-- A scrolling column of `rows` uniform rows that declares only the visible
-- ones, plus the two spacers that hold the height of the rest -- so the
-- frame costs a screenful however long the list is. `env.scroll_geometry`
-- is what it slices by, so the container needs the `key` this reads it back
-- under. Every other key of `opts` is the container's own; `scroll_y` and
-- `gap` are the widget's (put a row's spacing inside `row_h`).
--
-- `row(i)` returns row i's *contents*: the widget owns the row's own node,
-- `row_h` tall and keyed by the row's data `index`, so a row keeps its
-- hover, focus, edit buffer and tweens as the built range slides over it,
-- and a virtualised list and a full one agree on identity. A clickable row
-- puts its on_click on a `fill = true` child, as above -- or on the row's
-- own node: `row_props = function(i) return { on_click = ..., bg = ... } end`
-- in `opts` gives each row's node its props (backlog DX22), its `index`
-- and `height` staying the widget's.
--
-- The geometry is the previous frame's, so the first frame -- before any
-- layout has resolved the container -- slices by the viewport, and a resize
-- is one frame late and covered by `overscan` (two rows each side).
--
-- To reach a row that is not built, `reveal_row(env, key, i, row_h)`
-- before the list scrolls it to the middle when it does not show.
function uniform_list(env, opts, row)
  local key = opts.key
  if type(key) ~= "string" or key == "" then
    error("uniform_list needs a string `key` -- its geometry is read back by that name", 2)
  end
  local row_h = opts.row_h
  if type(row_h) ~= "number" or row_h <= 0 then
    error("uniform_list needs a positive `row_h` -- one row's height is the whole stride", 2)
  end
  if type(row) ~= "function" then
    error("uniform_list needs a row builder -- uniform_list(env, opts, function(i) ... end)", 2)
  end
  local n = math.max(0, math.floor(opts.rows or 0))
  local overscan = opts.overscan or 2

  -- nil until a layout has resolved the container, which is the first
  -- frame: a screenful of the viewport is a safe over-build for one.
  local g = env.scroll_geometry(key)
  local vh = g and g.h or env.viewport_h
  -- Layout puts the flow's origin at the top padding - offset, so the
  -- band starts there; only the top padding shifts it. `pad` is a number
  -- or a table of edges; a `"$token"` is not resolved here and counts as
  -- none, which `overscan` covers.
  local pad = opts.pad
  local pad_t = 0
  if type(pad) == "table" then pad = pad.t or pad.y or pad.all end
  if type(pad) == "number" then pad_t = pad end
  local top = (g and g.offset.y or 0) - pad_t
  -- Both ends are clamped to the list, `first` included: the geometry is the
  -- previous frame's, so a list that shrank under its own scroll offset
  -- slices past its new end. Left unclamped that builds a lead spacer taller
  -- than the whole list and no rows at all, and the oversized spacer keeps
  -- the offset legal, so it unwinds one viewport a frame instead of landing
  -- in one.
  local first = math.min(n, math.max(0, math.floor(top / row_h) - overscan))
  local last = math.min(n, math.ceil((top + math.max(vh, 0)) / row_h) + overscan)
  if last < first then last = first end

  local row_props = opts.row_props
  local t = {}
  for k, v in pairs(opts) do t[k] = v end
  t.rows, t.row_h, t.overscan, t.row_props = nil, nil, nil, nil
  t.type = "column"
  t.scroll_y = true
  t.gap = 0
  -- The whole list's size, built or not: what Select All inside a
  -- selectable list spans.
  t.row_count = n

  local at = 1
  -- Keyed, not auto-keyed: an auto key *is* the sibling index, and the rows
  -- already occupy that namespace at their data indices.
  if first > 0 then
    t[at] = column { key = "kui:lead", width = "grow", height = first * row_h }
    at = at + 1
  end
  for i = first, last - 1 do
    local r = { width = "grow" }
    if row_props then
      for k, v in pairs(row_props(i)) do
        if type(k) == "string" then r[k] = v end
      end
    end
    r.index, r.height, r[1] = i, row_h, row(i)
    t[at] = column(r)
    at = at + 1
  end
  if last < n then
    t[at] = column { key = "kui:tail", width = "grow", height = (n - last) * row_h }
  end
  return t
end

-- reveal_row(env, "log", i, 28)
--
-- Scrolls the `uniform_list` keyed "log" so row i shows, when it does
-- not: to the middle, so a jump lands with rows on both sides (backlog
-- DX22, Rust's `widgets::reveal_row`). Call it before the list, so the
-- frame that scrolls builds the rows it scrolled to; `env.reveal` finds
-- nothing for a row the list has not built. True when it scrolled; the
-- first frame, before the list has laid out, scrolls nothing. Assumes the
-- rows start at the list's content top, as they do without top padding.
function reveal_row(env, key, i, row_h)
  local g = env.scroll_geometry(key)
  if not g then return false end
  local y = i * row_h
  -- A row past the content, or no stride, scrolls nothing (backlog RG75).
  if not (row_h > 0) or y + row_h > g.content_h + 0.5 then return false end
  if g.offset.y <= y and y + row_h <= g.offset.y + g.h then return false end
  env.set_scroll(key, g.offset.x, math.max(0, y + row_h / 2 - g.h / 2))
  return true
end

-- How many whole rows of `row_h` the list keyed `key` shows as of the last
-- layout -- a page's stride; 0 before it has laid out.
function rows_in_view(env, key, row_h)
  local g = env.scroll_geometry(key)
  if not g or not (row_h > 0) then return 0 end
  return math.max(0, math.floor(g.h / row_h))
end

-- splitter(env, { key = "divider", dir = "row", thickness = 4, on_drag = { kind = "split" } })
--
-- A divider between two panes that the pointer drags (backlog DX22, Rust's
-- `widgets::splitter`): `thickness` px across (4 unless said) and growing
-- along the rest of its parent, in the theme's border colour and its accent
-- while hovered or held, with the resize arrows, and `keep_focus`, so a
-- press on it leaves the keyboard with the editor beside it. `dir` is the
-- parent's: "row" (the default) for panes side by side, "column" for panes
-- stacked. The split is the handler's: a `drag` event carries `x`, `y` and
-- `parent`, and `(x - parent.x) / parent.w` is a row's new fraction.
function splitter(env, t)
  local th = env.theme
  local across = (t.dir or "row") == "row"
  local n = t.thickness or 4
  return column {
    key = t.key,
    width = across and n or "grow",
    height = across and "grow" or n,
    cursor = across and "ewResize" or "nsResize",
    bg = th.border,
    hover_bg = th.accent,
    pressed_bg = th.accent,
    on_drag = t.on_drag,
    keep_focus = true,
  }
end

-- local heights = row_heights(#lines, 20)
-- list(env, { key = "chat", heights = heights },
--   function(i, width) return env.measure_text(lines[i + 1], { size = 14 }, width).height + 8 end,
--   function(i) return text { pad = 4, lines[i + 1] } end)
--
-- A scrolling column of rows of *different* heights that declares only the
-- visible ones -- `uniform_list` where no single stride describes the list.
-- `heights` is a `row_heights(rows, estimate)` the script makes once and
-- keeps: the core's own prefix sums over the rows measured so far, with the
-- mean of those standing in for every other row. `set_len` it when rows are
-- appended, `clear` it when they change under the same indices.
--
-- `measure(i, width)` returns row i's height at that content width, and is
-- called only for rows the frame is about to build that `heights` has no
-- number for; `env.measure_text(s, style, width)` is layout's own answer for
-- a text row. What it returns is the height the row gets: the widget fixes
-- each row's node to it. `row(i)` returns row i's contents, as
-- `uniform_list`'s does, keyed by the row's data `index` (0-based).
--
-- Measuring moves the estimate, and with it every row above the window, so
-- the widget puts the row the window starts in back where it was
-- (`env.shift_scroll`) -- and, mid-glide on a container with a
-- `transition`, the row the glide is going to. The arithmetic is the core's
-- (`widgets::list` in Rust); this is the loop around the script's callback.
--
-- `env.set_scroll(key, 0, heights:offset_of(i))` puts row i at the top.
function list(env, opts, measure, row)
  local key = opts.key
  if type(key) ~= "string" or key == "" then
    error("list needs a string `key` -- its geometry is read back by that name", 2)
  end
  local heights = opts.heights
  if type(heights) ~= "userdata" then
    error("list needs `heights` -- a row_heights(rows, estimate) the script keeps between views", 2)
  end
  if type(measure) ~= "function" then
    error("list needs a measure function -- list(env, opts, function(i, width) return h end, row)", 2)
  end
  if type(row) ~= "function" then
    error("list needs a row builder -- list(env, opts, measure, function(i) ... end)", 2)
  end

  -- The padding the rows sit inside: its top shifts where the window
  -- starts, its sides narrow what a row is measured at. A `"$token"` is
  -- not resolved here and counts as none.
  local pad = opts.pad
  local pad_t, pad_x = 0, 0
  if type(pad) == "number" then
    pad_t, pad_x = pad, 2 * pad
  elseif type(pad) == "table" then
    local function n(v) return type(v) == "number" and v or nil end
    local all = n(pad.all)
    pad_t = n(pad.t) or n(pad.y) or all or 0
    pad_x = (n(pad.l) or n(pad.x) or all or 0) + (n(pad.r) or n(pad.x) or all or 0)
  end

  local width, pending = heights:slice_begin {
    geometry = env.scroll_geometry(key),
    scroll_y = env.scroll_offset(key).y,
    viewport_w = env.viewport_w,
    viewport_h = env.viewport_h,
    pad_t = pad_t,
    pad_x = pad_x,
    overscan = opts.overscan or 2,
  }
  while #pending > 0 do
    local measured = {}
    for n, i in ipairs(pending) do
      measured[n] = measure(i, width)
    end
    pending = heights:slice_measured(measured)
  end
  local plan = heights:slice_finish()
  if plan.shift then
    env.shift_scroll(key, plan.shift.drawn, plan.shift.target)
  end

  local t = {}
  for k, v in pairs(opts) do t[k] = v end
  t.heights, t.overscan = nil, nil
  t.type = "column"
  t.scroll_y = true
  t.gap = 0
  t.row_count = heights:len()

  local at = 1
  if plan.lead > 0 then
    t[at] = column { key = "kui:lead", width = "grow", height = plan.lead }
    at = at + 1
  end
  for i = plan.first, plan.last - 1 do
    t[at] = column { index = i, width = "grow", height = plan.heights[i - plan.first + 1], row(i) }
    at = at + 1
  end
  if plan.tail > 0 then
    t[at] = column { key = "kui:tail", width = "grow", height = plan.tail }
  end
  return t
end

-- The Kit app's pages. Every card is a file of its own under demos/ — its
-- data, its helpers, the state it keeps, the messages it answers and what
-- it draws — and its Source button shows that file, read from the app's
-- folder, so what a card says it does is what it does. Every component in
-- addons/kit/schema.lua is placed by one of them (the runner's
-- `the_kit_app_places_every_component` checks).

local kit = require("kit.ui")
local design = require("design")
local playground = require("playground")

local M = {}

-- The pages in the sidebar's order: each a list of cards, a card being a
-- demo's name under demos/ — or a list of names, side by side as room
-- allows.
M.PAGES = {
  { value = "overview", label = "Overview", cards = { "overview/start" } },
  { value = "inputs", label = "Inputs", cards = { "inputs/buttons", "inputs/fields", "inputs/text_areas", "inputs/choices", "inputs/checklist" } },
  { value = "data", label = "Data", cards = { "data/table", { "data/list", "data/notices" }, "data/log", "data/badges" } },
  { value = "content", label = "Content", cards = { "content/reading", "content/code" } },
  { value = "presentations", label = "Presentations", cards = { "presentations/deck" } },
  { value = "charts", label = "Charts", cards = { "charts/live_line", { "charts/sparkline", "charts/histogram" }, "charts/bars", "charts/bars_lying" } },
  { value = "trace", label = "Trace", cards = { "trace/waterfall" } },
  { value = "overlays", label = "Overlays", cards = { "overlays/dialog", "overlays/menu", "overlays/toasts" } },
  { value = "layout", label = "Layout", cards = { "layout/split", "layout/tabs", "layout/conditions", "layout/divider", "layout/empty" } },
  { value = "playground", label = "Playground", view = playground.view },
  { value = "loading", label = "Loading", cards = { { "loading/profile", "loading/skeleton" }, "loading/shader" } },
  { value = "keyboard", label = "Keyboard", cards = { { "keyboard/segments", "keyboard/list" }, "keyboard/bars", "keyboard/cells", "keyboard/elsewhere" } },
  -- Kit describing itself (design.lua, from the files under design/): a
  -- page drawn by its `view`, not of cards.
  { value = "foundations", label = "Foundations", section = "Design system", view = design.foundations },
  { value = "colours", label = "Colours", section = "Design system", view = design.colours },
  { value = "type", label = "Type and spacing", section = "Design system", view = design.type },
  { value = "icons", label = "Icons", section = "Design system", view = design.icons },
}

-- Every card's module, by its name.
M.DEMOS = {}
local entries = {}
for _, p in ipairs(M.PAGES) do
  entries[#entries + 1] = { title = p.label, page = p.value, keywords = p.label:lower() }
  for _, c in ipairs(p.cards or {}) do
    for _, name in ipairs(type(c) == "table" and c or { c }) do
      local demo = require("demos." .. name:gsub("/", "."))
      M.DEMOS[name] = demo
      local keywords = { demo.title, name:match("[^/]+$") }
      for component in demo.call:gmatch("kit%.(%w[%w_]*)") do keywords[#keywords + 1] = component end
      entries[#entries + 1] = { title = demo.title, section = p.label, page = p.value, card = name,
        keywords = table.concat(keywords, " "):lower():gsub("_", " ") }
    end
  end
end

-- Exact primitive names take priority over partial card-title matches.
-- A hit can also select the example's initial direction.
local topics = {
  { title = "Row", axis = "row", terms = { "row", "minColumn", "crossGap", "gap", "wrap" } },
  { title = "Column", axis = "column", terms = { "column", "stack" } },
  { title = "Text labels", terms = { "text", "labels", "scratchpad", "repro", "main.lua" } },
}

local function normalized(s)
  return s:lower():gsub("[ _%-]", "")
end

function M.find(query)
  local matches = {}
  local needle = normalized(query)
  if needle == "" then return matches end
  for _, topic in ipairs(topics) do
    for _, term in ipairs(topic.terms) do
      if normalized(term):find(needle, 1, true) then
        local match = { page = "playground", section = "Playground", title = topic.title, axis = topic.axis }
        if normalized(term) == needle then table.insert(matches, 1, match)
        else matches[#matches + 1] = match end
        break
      end
    end
  end
  local api = needle:match("^kit%.(.+)$")
  for _, entry in ipairs(entries) do
    if api and entry.card then
      for component in M.DEMOS[entry.card].call:gmatch("kit%.([%w_]+)") do
        if normalized(component) == api then matches[#matches + 1] = entry; break end
      end
    elseif not api and normalized(entry.keywords):find(needle, 1, true) then
      if normalized(entry.title) == needle then table.insert(matches, 1, entry)
      else matches[#matches + 1] = entry end
    end
  end
  return matches
end

function M.open(m, page, card, axis)
  m.page, m.find = page, ""
  if axis then m.play.axis = axis end
  if card then
    for _, p in ipairs(M.PAGES) do
      if p.value == page and p.cards and p.cards[1] == card then
        -- A first card taller than the viewport would be revealed at its
        -- foot, leaving the source visible and the example above the fold.
        kui.next_frame(function(env)
          local key = "page." .. page
          if env.scroll_geometry(key) then env.set_scroll(key, 0, 0) end
        end)
        return
      end
    end
    kui.next_frame(function(env) env.reveal("demo." .. card) end)
  end
end

function M.topic(m, query)
  local item = M.find(query)[1]
  if item then M.open(m, item.page, item.card, item.axis)
  else m.find = query end
end

-- What every card keeps in the app's model, made once.
function M.state(m)
  m.play = playground.new()
  for _, d in pairs(M.DEMOS) do
    for k, v in pairs(d.state or {}) do
      if m[k] == nil then m[k] = v end
    end
  end
end

-- Every card hears every message, as an app's parts would.
function M.update(m, msg)
  playground.update(m, msg)
  for _, d in pairs(M.DEMOS) do
    if d.update then d.update(m, msg) end
  end
end

-- The app's own files, read once each (a --watch reload reads them again).
local files = {}

-- A file's text by its path in the app's folder (`demos/inputs/buttons.lua`),
-- nil when it cannot be read. A packed app (`kui pack`) runs from its files
-- extracted, so this reads there too.
local function source(path)
  local text = files[path]
  if text == nil then
    local ok, t = kui.fs.try_read(path)
    if not ok then
      text = false
    elseif t:sub(1, 4) == "\27Lua" then
      text = "-- This app was packed with --bytecode, so its sources are compiled.\n-- Pack it without --bytecode to read them here."
    else
      text = t
    end
    files[path] = text
  end
  return text or nil
end

-- A card's full source: its own file, then each of the app's modules it
-- requires (the sample data two cards share) and each file a line
-- `-- Source also: path` names (where its data comes from: the live feeds,
-- the worker's job), each with Lua highlighting, scrolled past 24 lines
-- and with a Copy button — so no card shows data the reader cannot see made.
function M.files_of(name)
  local paths, seen = {}, {}
  local function add(path)
    if seen[path] then return end
    seen[path] = true
    local text = source(path)
    if not text then return end
    paths[#paths + 1] = path
    for dep in text:gmatch('require%(%s*"(demos%.[%w_.]+)"%s*%)') do add(dep:gsub("%.", "/") .. ".lua") end
    for also in text:gmatch("%-%- Source also: ([%w_./]+)") do add(also) end
  end
  add("demos/" .. name .. ".lua")
  return paths
end

local function sources(name)
  local out = {}
  for _, path in ipairs(M.files_of(name)) do
    out[#out + 1] = kit.code({ label = path, language = "lua", text = source(path) or "", copy = true, line_numbers = true, max_lines = 24 })
  end
  if #out == 0 then
    out[1] = text("The source could not be read from the app's folder.", { size = 11, family = "$kitUi", color = "$kitMuted" })
  end
  return out
end

-- A card's guidelines (design/components/<Component>.md), one for each
-- component its call places, each with its name over it.
local function guides(name)
  local out = {}
  for _, comp in ipairs(design.guides_of(M.DEMOS[name].call)) do
    out[#out + 1] = kit.markdown({ text = design.guideline(comp) })
  end
  return out
end

-- A card: its title and what it shows, the thing itself — the preview —
-- and under it the call that places it; with Source on, the card's whole
-- file; with Guide on, the guideline of each component it places.
local function card(m, name)
  local d = M.DEMOS[name]
  local open = m.source[name] == true
  local guided = m.guide[name] == true
  local foot = { kit.code({ language = "lua", text = d.call, wrap = true }) }
  if open then foot = sources(name) end
  if guided then
    local g = guides(name)
    foot = #g > 0 and g or { text("No guideline under design/components/ for this card.",
      { size = 11, family = "$kitUi", color = "$kitMuted" }) }
  end
  local has_guide = #design.guides_of(d.call) > 0
  return column { key = "demo." .. name, width = "grow", kit.panel({ title = d.title, subtitle = d.note }, {
    column { width = "grow", gap = 12, d.view(m) },
    actions = {
      has_guide and kit.button({ label = "Guide", icon = "info", variant = "ghost", pressed = guided, name = "Guide to " .. d.title,
        tooltip = guided and "Show the call" or "When to use it, what to give it, do's and don'ts",
        on_press = { kind = "guide", name = name } }) or nil,
      kit.button({ label = "Source", icon = "code", variant = "ghost", pressed = open, name = "Source of " .. d.title,
        tooltip = open and "Show the call" or "Show the card's whole file", on_press = { kind = "source", name = name } }),
    },
    footer = { column { width = "grow", pad = 10, gap = 8, table.unpack(foot) } },
  }) }
end

-- A line of cards sharing its width, each 320 px at least: they wrap
-- onto lines of their own when the page is narrower.
local function grid(m, names)
  local t = { width = "grow", gap = 16, cross_gap = 16, wrap_children = true }
  for _, name in ipairs(names) do t[#t + 1] = column { width = "grow", min_width = 320, card(m, name) } end
  return row(t)
end

-- What the Overview page says before its card.
local function overview()
  return text("Kit component gallery",
      { size = 21, bold = true, family = "$kitUi", color = "$kitFg" }),
    text("Search for a component or browse by category. Open Guide for usage tips or Source for the Lua example.",
      { size = "$kitSize", family = "$kitUi", color = "$kitMuted", wrap = "word" }),
    row { width = "grow", gap = 8, cross_gap = 8, wrap_children = true,
      kit.button({ label = "Buttons and fields", on_press = { kind = "page", change = { value = "inputs" } } }),
      kit.button({ label = "Tables and lists", on_press = { kind = "page", change = { value = "data" } } }),
      kit.button({ label = "Live charts", on_press = { kind = "page", change = { value = "charts" } } }),
      kit.button({ label = "Slide deck", on_press = { kind = "page", change = { value = "presentations" } } }) }
end

local HEADS = {
  overview = overview,
  keyboard = function()
    return text("Each of these is one Tab stop. The arrows move inside it; Enter or Space picks; Tab moves on.",
        { size = 15, bold = true, family = "$kitUi", color = "$kitFg", wrap = "word" }),
      text("Tab lands on the chosen item, not the first. A click focuses without the ring; the keyboard shows it. Components nobody picks in (no on_select) take no keyboard at all.",
        { size = 11, family = "$kitUi", color = "$kitMuted", wrap = "word" }),
      text("⌥↑ and ⌥↓ (Alt+Up and Alt+Down off a Mac) go to the previous and the next page, round from the last to the first, wherever the keyboard is but in a text field, which keeps them. The app hears them on a key sink around everything: the keys a focused control does not use bubble to it.",
        { size = 11, family = "$kitUi", color = "$kitMuted", wrap = "word" })
  end,
  loading = function()
    return text("What a view shows while it waits: skeletons in the shape of what is coming, and a shader's box.",
      { size = "$kitSize", family = "$kitUi", color = "$kitMuted", wrap = "word" })
  end,
}

function M.page(m, value, env)
  local page = M.PAGES[1]
  for _, p in ipairs(M.PAGES) do
    if p.value == value then page = p end
  end
  local t = { width = "grow", gap = 16 }
  if page.view then
    for _, n in ipairs({ page.view(m, env) }) do t[#t + 1] = n end
    return column(t)
  end
  local head = HEADS[page.value]
  if head then
    for _, n in ipairs({ head(m) }) do t[#t + 1] = n end
  end
  for _, c in ipairs(page.cards) do
    t[#t + 1] = type(c) == "table" and grid(m, c) or card(m, c)
  end
  return column(t)
end

local function results(query)
  local t = { key = "results", width = "grow", height = "grow", scroll_y = true, gap = 4 }
  for _, item in ipairs(M.find(query)) do
    t[#t + 1] = column { width = "grow", gap = 3, pad = 8, radius = "$kitRadius",
      key = "match." .. (item.card or item.page .. "." .. item.title), role = "button", label = item.title, cursor = "pointer",
      hover_bg = "$kitHover", pressed_bg = "$kitPress", focus_ring = "$kitFocus",
      on_click = { kind = "page", change = { value = item.page }, card = item.card, axis = item.axis },
      text(item.title, { size = "$kitSize", bold = true, family = "$kitUi", color = "$kitFg", wrap = "word" }),
      text(item.section or "Page", { size = "$kitSizeLabel", family = "$kitUi", color = "$kitMuted" }) }
  end
  if #t == 0 then
    t[1] = text("No matches. Try row, minColumn or kit.table.",
      { size = "$kitSize", family = "$kitUi", color = "$kitMuted", wrap = "word" })
  end
  return column(t)
end

function M.nav(m)
  if m.find and m.find ~= "" then return results(m.find) end
  local t = {}
  local section = nil
  for _, p in ipairs(M.PAGES) do
    -- A section's name over its first page.
    if p.section ~= section then
      section = p.section
      t[#t + 1] = row { width = "grow", pad = { x = 10, t = 12, b = 4 }, role = "none",
        text(section, { size = 11, bold = true, family = "$kitUi", color = "$kitMuted" }) }
    end
    local here = p.value == m.page
    t[#t + 1] = row {
      key = "nav." .. p.value,
      role = "tab",
      label = p.label,
      selected = here,
      width = "grow",
      height = "$kitCtl",
      pad = { x = 10 },
      cross_align = "center",
      radius = "$kitRadius",
      bg = here and "$kitChosen" or nil,
      hover_bg = here and "$kitChosen" or "$kitHover",
      focus_ring = "$kitFocus",
      cursor = "pointer",
      on_click = { kind = "page", change = { value = p.value } },
      text(p.label, { size = "$kitSize", family = "$kitUi", bold = here, color = here and "$kitChosenFg" or "$kitFg" }),
    }
  end
  return column { key = "navigation", role = "tabList", width = "grow", height = "grow", scroll_y = true, gap = 2, table.unpack(t) }
end

-- The page `by` away from `value` in the sidebar's order, round from the
-- last to the first and back: what ⌥↓ and ⌥↑ go to.
function M.step(value, by)
  local n = #M.PAGES
  for i, p in ipairs(M.PAGES) do
    if p.value == value then return M.PAGES[(i - 1 + by) % n + 1].value end
  end
  return M.PAGES[1].value
end

-- The page shortcut, as the platform spells it.
function M.shortcut(platform)
  return platform == "macos" and "⌥↑ ⌥↓ change page" or "Alt+↑ Alt+↓ change page"
end

return M

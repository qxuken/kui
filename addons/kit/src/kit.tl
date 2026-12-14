-- Kit's entry: the script a host loads. It provides components (ADR 0060)
-- and nothing else: a host places `kit/<name>` as often as it likes, each
-- instance keyed by where it is and replayed while its props hold, and
-- hears Kit's events as its own messages. `schema.lua` beside `src/` is
-- the API these functions answer to; every binding's typed wrappers are
-- generated from it (ADR 0066).
--
-- `settings` draws nothing: it holds the window's skin, density, shadows
-- and brand roles, and declares Kit's tokens whenever they move — which
-- re-asks every instance that painted with them.
--
-- The modules beside this file are found through `package.path`, which
-- every host's loader starts with this file's folder (ADR 0059).

local skin = require("skin")
local themes = require("themes")
local content = require("content")
local ctx = require("ctx")
local ledger = require("ledger")
local phosphor = require("phosphor")
local neutral = require("neutral")
local layout = require("layout")
local inputs = require("inputs")
local data = require("data")
local overlays = require("overlays")
local charts = require("charts")
local waterfall = require("waterfall")

local type P = themes.P
local type View = function(ctx.Ctx, P): kui.Node

local SKINS: {string:skin.Skin} = { ledger = ledger, phosphor = phosphor, neutral = neutral }

local settings: skin.Settings = { skin = ledger, density = "comfortable", shadows = true }
local declared: {integer:string} = {}

-- Kit's tokens, declared again when the settings move — and the
-- appearance Kit's own `dark` / `light` rules read, which is the one its
-- colours are held to (nil, the palette's, while they follow the OS), so
-- a rule agrees with the colours it paints beside.
local function ensure_tokens(env: kui.Env)
  local k = skin.key(settings)
  local window = env.window.id
  if declared[window] ~= k then
    env.set_tokens(skin.tokens(settings))
    env.set_rules_appearance(settings.appearance)
    declared[window] = k
  end
end

local function num(v: any): number
  return v is number and v or nil
end

local function faces(v: any): {string}
  if v is string then return { v } end
  if v is {string} and #v > 0 then return v end
  return nil
end

local function apply(p: P)
  p = themes.settings(p)
  local roles = p.roles
  settings = {
    skin = SKINS[p.skin as string] or ledger,
    density = p.density == "compact" and "compact" or "comfortable",
    shadows = p.shadows ~= false,
    radius = num(p.radius),
    roles = roles is {string:any} and roles or nil,
    appearance = (p.appearance == "light" or p.appearance == "dark") and p.appearance as string or nil,
    hair = num(p.hair),
    rule_w = num(p.rule),
    font_ui = faces(p.font_ui),
    font_data = faces(p.font_data),
    font_title = faces(p.font_title),
    font_content = faces(p.font_content),
    sizes = p.sizes as {string:number},
  }
end

-- Each component's view, by the module that draws it.
local VIEWS: {string:View} = {}
-- Each component's module's event handler, by component name.
local EVENTS: {string:function(P, string): any} = {}

local function provide(module: {string:any}, names: {string})
  for _, name in ipairs(names) do
    VIEWS[name] = module[name] as View
    EVENTS[name] = module.event as function(P, string): any
  end
end

provide(layout as {string:any}, { "panel", "toolbar", "statusbar", "split", "tabs", "section", "divider" })
provide(inputs as {string:any}, {
  "button", "icon_button", "text_field", "password", "search", "select", "checkbox", "checklist", "switch",
  "radio_group", "segmented", "slider", "text_area",
})
provide(data as {string:any}, { "table", "list", "inspector", "log", "badge", "stat", "code", "markdown", "empty", "progress", "notice", "skeleton", "shader" })
provide(overlays as {string:any}, { "dialog", "popover", "menu", "toast", "toaster" })
provide(charts as {string:any}, { "sparkline", "line_chart", "bar_chart", "histogram" })
provide(waterfall as {string:any}, { "waterfall" })
provide(content as {string:any}, { "heading", "paragraph", "content", "columns", "comparison", "quote", "figure", "visibility" })

local type Component = function(kui.Env, P, kui.Instance): kui.Node

global components: {string:Component} = {
  settings = function(env: kui.Env, props: P, _inst: kui.Instance): kui.Node
    apply(props or {})
    ensure_tokens(env)
    return column { width = 0, height = 0 }
  end,
}

local function instance_key(window: integer, key: integer): integer
  return key ~ (window * -7046029254386353131)
end

global function on_unmount(window: integer, key?: integer)
  if key then ctx.forget(instance_key(window, key))
  else declared[window] = nil end
end

for name, view in pairs(VIEWS) do
  components[name] = function(env: kui.Env, props: P, inst: kui.Instance): kui.Node
    ensure_tokens(env)
    -- Node keys belong to one window's tree. Kit's private state lives
    -- in the shared interpreter, so include the window in its identity.
    local state_key = instance_key(env.window.id, inst.key)
    local c: ctx.Ctx = { env = env, s = settings, inst = state_key }
    local node = view(c, props or {}) as kui.Props
    -- The core's focus ring in the skin's focus colour, for everything
    -- the component draws (C93: inherited, the nearest declaration wins).
    -- Kit drew its own 2 px rings per control to get there.
    if node and node.focus_ring == nil then node.focus_ring = ctx.ref(c, "focus") end
    return node as kui.Node
  end
end

global function on_event(ev: kui.Event): any
  local m = ev as P
  local kit = m.kit as string
  if not kit then return nil end
  local name = kit:match("^([%w_]+)%.")
  local handler = name and EVENTS[name]
  if not handler then return nil end
  return handler(m, kit)
end

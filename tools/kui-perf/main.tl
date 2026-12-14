-- kui-perf: kui's trace inspector (ADR 0075), a Kit app on the runner.
-- This is its shell — the file and the window: opening a recording from
-- the command line, File ▸ Open, a file dropped on the window or the
-- recent ones; the File and View menus; Live, which brings what the
-- watched file gains; the look and the preferences. Everything about one
-- recording is the inspector's (inspector.tl).
--
--   kui perf session.kuitrace
--   kui run tools/kui-perf -- session.kuitrace

local kit = require("kit.ui")
local inspector = require("inspector")
local state = require("state")

local type Model = state.Model
local type Msg = state.Msg
local type Prefs = state.Prefs

global model: Model

local PREFS = kui.data_dir and (kui.data_dir .. "/prefs.json") or nil
local RECENT = 8
local DESKTOP = kui.name == "Kui"

local function load_prefs(): Prefs
  local p: Prefs = { recent = {}, lanes = {} }
  if not PREFS then return p end
  local ok, text = kui.fs.try_read(PREFS)
  if not ok then return p end
  local fine, v = kui.json.try_decode(text)
  if not fine or type(v) ~= "table" then return p end
  local t = v as {string:any}
  p.recent = (t.recent or {}) as {string}
  p.lanes = (t.lanes or {}) as {string:{string}}
  p.split = t.split as number
  p.dock = t.dock as number
  p.helped = t.helped as boolean
  p.name = t.name as string
  p.min_us = t.min_us as number
  p.frames = t.frames as string
  if type(t.origins) == "table" then p.origins = t.origins as {string:boolean} end
  p.devtools = t.devtools as boolean
  return p
end

-- What the inspector holds that is a preference, written beside the app.
local function save_prefs(m: Model)
  if not PREFS then return end
  local p = m.prefs
  local st = m.ins
  if st then
    p.split, p.dock, p.name, p.min_us, p.frames, p.devtools = st.split, st.dock, st.name, st.min_us, st.frames, st.devtools
    local app = (st.session.app or "") as string
    p.lanes[app] = st.lanes
    p.origins = st.origins
  end
  kui.fs.try_mkdir(kui.data_dir)
  kui.fs.try_write(PREFS, kui.json.encode(p))
end

local function remember(m: Model, path: string)
  local recent: {string} = { path }
  for _, r in ipairs(m.prefs.recent) do
    if r ~= path and #recent < RECENT then recent[#recent + 1] = r end
  end
  m.prefs.recent = recent
end

local function open(m: Model, path: string)
  -- A bundle contains arbitrary code, including its manifest. Never
  -- inspect it, even for a title or icon, before the user consents.
  if m.bundle then return end
  if path:lower():match("%.kui$") then
    m.bundle, m.help, m.error = path, false, nil
    return
  end
  local ok, rec = kui.trace.try_open(path, { message = { kind = "moved" } })
  if not ok then
    m.error = rec as string
    return
  end
  m.path, m.error, m.waiting = path, nil, 0
  m.ins = inspector.new(rec as kui.Recording, m.prefs)
  -- The keys' card, the first time a recording opens.
  if not m.prefs.helped then m.help, m.prefs.helped = true, true end
  remember(m, path)
  save_prefs(m)
end

local function run_bundle(m: Model, path: string)
  local file = kui.fs.stat(path)
  if not file or not file.file or not kui.process.executable then
    m.error = "Cannot run " .. path
    return
  end
  -- Keep the inspector and its session alive. No shell, even for paths
  -- with spaces, and never depend on a CLI being installed on PATH.
  local ok, result = kui.process.try_spawn(kui.process.executable, { "run", path }, { detach = true })
  if not ok then m.error = tostring(result) return end
  local child = result as kui.Process
  child:close()
  -- Drain both pipes throughout the run so log output cannot pile up.
  kui.spawn(function()
    for _ in child:lines("stdout") do end
  end)
  kui.spawn(function()
    local last: string
    for line in child:lines("stderr") do last = line end
    local done, code = child:try_wait()
    if not done or code ~= 0 then
      kui.dispatch({kind="bundle_error", name=last or ("Could not run " .. path)})
    end
  end)
end

global function init(): Model
  local m: Model = { live = true, waiting = 0, prefs = load_prefs() }
  local path = kui.args[1]
  if path then open(m, path) end
  if m.ins and #kui.args > 1 then
    local ok, err = pcall(function(): boolean
      if #kui.args ~= 3 then error("choose one focus selector and its value") end
      inspector.focus(m.ins, kui.args[2], kui.args[3])
      return true
    end)
    if not ok then m.error = tostring(err) else m.help = false end
  end
  return m
end

local function ask_open()
  kui.next_frame(function(env: kui.Env)
    env.request_files({ mode = "open", title = "Open a trace or Kui app", tag = { kind = "picked" } })
  end)
end

-- What came while the file moved: in, or waiting for a refresh.
local function poll(m: Model)
  local st = m.ins
  if not st then return end
  local before = #st.rec.frames
  local how = st.rec:poll()
  if how == "reset" then
    m.ins = inspector.new(st.rec, m.prefs)
    m.waiting = 0
  elseif how == "more" or #st.rec.frames ~= before then
    inspector.grew(st)
  end
end

local function set_live(m: Model, live: boolean)
  m.live = live
  if live then m.waiting = 0; poll(m) end
end

local function first_path(t: {string:any}): string
  local paths = t and t.paths as {string}
  return paths and paths[1] or nil
end

-- Only settings persist. Moving the timeline and selecting frames can
-- deliver many events per second and should never write the preferences.
local preferences: {string:boolean} = {
  ins_split = true, ins_dock = true, ins_lane = true, ins_name = true,
  ins_frames = true, ins_min = true, ins_origin = true, ins_devtools = true, ins_filters_reset = true,
}

global function update(msg: Msg)
  local m = model
  local k = msg.kind
  if k == "bundle_error" then m.error = msg.name return end
  if m.bundle and k ~= "moved" and k ~= "ins_restat" then
    if k == "bundle_run" then
      local path = m.bundle
      m.bundle = nil
      run_bundle(m, path)
    elseif k == "bundle_cancel" or (k == "keys" and msg.key and msg.key.code == "escape") then
      m.bundle = nil
    end
    return
  end
  if m.ins and inspector.update(m.ins, msg) then
    if preferences[k] then save_prefs(m) end
    return
  end
  if k == "help" then m.help = not m.help
  elseif k == "dismiss_error" then m.error = nil
  elseif k == "help_close" then m.help = false
  elseif k == "moved" then
    if m.live then poll(m) else m.waiting = m.waiting + 1 end
  elseif k == "refresh" then
    m.waiting = 0
    poll(m)
  elseif k == "live" then
    set_live(m, msg.toggle.on as boolean)
  elseif k == "open" then ask_open()
  elseif k == "picked" or k == "documents" then
    local p = first_path(msg.files or msg.open)
    if p then open(m, p) end
  elseif k == "dropped" then
    -- Only a file let go over the window: one dragged across it on its
    -- way elsewhere replaced the recording as it came in.
    local d = msg.drop as {string:any}
    if d and d.phase ~= "drop" then return end
    local p = first_path(msg.files) or first_path(d)
    if p then open(m, p) end
  elseif k == "recent" then open(m, msg.name)
  elseif k == "menu" then
    local id = msg.menu and msg.menu.item
    if not (id is string) then return end
    if id == "open" then ask_open()
    elseif id:find("^recent:") then open(m, id:sub(8))
    elseif id == "fit" and m.ins then inspector.update(m.ins, { kind = "ins_fit" })
    elseif id == "latest" and m.ins then inspector.update(m.ins, { kind = "ins_latest" })
    elseif id == "live" then set_live(m, not m.live)
    elseif id == "help" then m.help = true
    end
  elseif k == "keys" then
    local key = msg.key
    if not key then return end
    if key.phase == "down" and (key.super or key.ctrl) and key.code == "o" then ask_open() return end
    if key.phase == "down" and (key.text == "?" or (key.code == "/" and key.shift)) then m.help = not m.help return end
    if m.help then
      if key.phase == "down" and key.code == "escape" then m.help = false end
      return
    end
    if m.ins then inspector.key(m.ins, key) end
  end
end

local function menus(m: Model): kui.Node
  local recent: {any} = {}
  for _, r in ipairs(m.prefs.recent) do
    recent[#recent + 1] = { label = r:match("[^/\\]+$") or r, id = "recent:" .. r }
  end
  if #recent == 0 then recent = { { label = "Nothing yet", enabled = false } } end
  return menu_bar {
    standard_menus = true,
    on_menu = { kind = "menu" },
    menu = {
      { label = "File", items = {
        { label = "Open…", id = "open", accel = "mod+o" },
        { label = "Open Recent", items = recent },
      } },
      { label = "View", items = {
        { label = "Fit the recording", id = "fit", enabled = m.ins ~= nil, accel = "0" },
        { label = "Go to the latest", id = "latest", enabled = m.ins ~= nil },
        { label = "Live", id = "live", enabled = m.ins ~= nil, checked = m.live },
      } },
      { label = "Help", items = {
        { label = "Keys and gestures", id = "help", accel = "shift+/" },
      } },
    },
  }
end

local function open_key(): string
  return kui.platform == "macos" and "⌘O" or "Ctrl+O"
end

local function toolbar(m: Model): kui.Node
  local st = m.ins
  local name = m.path and (m.path:match("[^/\\]+$") or m.path) or "No recording"
  return kit.toolbar({ key = "top" }, {
    text(DESKTOP and "Kui" or "kui perf", { size = 16, family = "$kitUi", bold = true, color = "$kitFg" } as kui.text),
    st and kit.button({ key = "open", label = "Open…", icon = "folder", shortcut = open_key(), on_press = { kind = "open" } }) or nil,
    st and text(name, { size = "$kitSizeLabel", family = "$kitData", color = "$kitMuted", max_lines = 1, ellipsis = true } as kui.text) or nil,
    trailing = {
      st and not m.live and m.waiting > 0 and kit.button({ key = "refresh", icon = "refresh", variant = "primary",
        label = ("%d new · refresh"):format(m.waiting), on_press = { kind = "refresh" } }) or nil,
      st and m.live and not st.follow and kit.button({ key = "latest", label = "Latest", tooltip = "Follow the end of the recording", variant = "ghost",
        on_press = { kind = "ins_latest" } }) or nil,
      st and kit.button({ key = "fit", label = "Fit", tooltip = "Show the entire recording (0)", variant = "ghost", on_press = { kind = "ins_fit" } }) or nil,
      st and kit.switch({ key = "live", label = "Live", on = m.live, on_toggle = { kind = "live" } }) or nil,
      kit.icon_button({ key = "help", icon = "info", label = "Keys and gestures (?)", on_press = { kind = "help" } }),
    },
  })
end

local function status(m: Model): kui.Node
  local st = m.ins
  local parts: {any} = {}
  if st and m.error then
    return row { key = "open-error", width = "grow", pad = { x = 12, y = 6 }, gap = 10, bg = "$kitPanel",
      cross_align = "center",
      column { width = "grow", tooltip = m.error,
        text(m.error, { size = "$kitSize", family = "$kitUi", color = "$kitDanger",
          max_lines = 2, ellipsis = true, wrap = "word" } as kui.text) },
      kit.button({ label = "Dismiss", on_press = { kind = "dismiss_error" } }) }
  end
  if st then
    local s = st.session
    local seconds = ((s.finish or 0) as number - (s.start or 0) as number) / 1000
    local line = ("%s · %.1f s · %d frames · %d spans · %.0f Hz · %.2f ms budget · %s"):format(
      (s.app ~= "" and s.app or "app") as string, seconds, s.frames as integer, s.spans as integer,
      (s.hz or 0) as number, (s.budget or 0) as number, (s.platform or "?") as string)
    parts[#parts + 1] = text(line, { size = "$kitSizeLabel", family = "$kitData", color = "$kitMuted", max_lines = 1, ellipsis = true } as kui.text)
    if inspector.filtering(st) then
      parts[#parts + 1] = kit.badge({ key = "filtered", label = ("filtered: %d spans, %d frames shown"):format(#st.rec.spans, #st.rec.frames), tone = "accent" })
    end
  else
    parts[1] = text("Record a session in Devtools → Perf or set KUI_PERF_TRACE.",
      { size = "$kitSizeLabel", family = "$kitUi", color = "$kitMuted", max_lines = 1, ellipsis = true } as kui.text)
  end
  return kit.statusbar({ key = "status" }, parts)
end

local function welcome(m: Model): kui.Node
  local recent: kui.Props = { key = "recents", width = "grow", gap = 4,
    text("Recent recordings", { size = "$kitSizeLabel", family = "$kitUi", bold = true, color = "$kitMuted" } as kui.text) }
  for i, path in ipairs(m.prefs.recent) do
    local file = path:match("[^/\\]+$") or path
    local folder = path:sub(1, #path - #file)
    recent[#recent + 1] = row { key = "recent-" .. i, width = "grow", pad = { x = 12, y = 8 },
      role = "button", label = file, tooltip = path, radius = "$kitRadius", cursor = "pointer",
      hover_bg = "$kitHover", pressed_bg = "$kitPress", focus_ring = "$kitFocus", cross_align = "center",
      on_click = { kind = "recent", name = path },
      column { width = "grow", gap = 4,
        text(file, { size = "$kitSize", bold = true, family = "$kitUi", color = "$kitFg", max_lines = 1, ellipsis = true } as kui.text),
        folder ~= "" and text(folder, { size = "$kitSizeLabel", family = "$kitUi", color = "$kitMuted", max_lines = 1, ellipsis = true } as kui.text) or nil },
      text("→", { size = 15, family = "$kitUi", color = "$kitMuted" } as kui.text) }
  end
  return column { key = "welcome", width = "grow", height = "grow", scroll_y = true, pad = 24,
    main_align = "center", cross_align = "center", gap = 18,
    column { width = "grow", max_width = 480, gap = 14,
      text(m.error and "Could not open file" or (DESKTOP and "Open a trace or app" or "Inspect a performance trace"),
        { size = 20, family = "$kitUi", color = "$kitFg", bold = true, wrap = "word" } as kui.text),
      text(m.error or "Drop a .kuitrace here to inspect frames and spans. For .kui apps, Kui asks before running any code.",
        { size = "$kitSize", family = "$kitUi", color = m.error and "$kitDanger" or "$kitMuted", wrap = "word" } as kui.text),
      kit.button({ key = "open-big", label = "Choose file…", icon = "folder", shortcut = open_key(), variant = "primary", on_press = { kind = "open" } }),
      #m.prefs.recent > 0 and row { width = "grow", height = "$kitHair", bg = "$kitRule" } or nil,
      #m.prefs.recent > 0 and column(recent) or nil },
  }
end

-- The keys' card: what the keys, the wheel and a drag do, a line each,
-- after two lines on how the window reads.
local KEYS: {{string}} = {
  { "Frames", "" },
  { "← →  h l", "the frame before or after" },
  { "[ ]", "the slow frame before or after" },
  { "{ }", "the burn before or after" },
  { "Spans", "" },
  { "↓ j", "the selected span's first child, or the top lane's first span" },
  { "↑ k", "the selected span's parent" },
  { "Esc", "clear the range, then the selection" },
  { "The window", "" },
  { "wheel · pinch", "zoom about the pointer, over the timeline, a lane or the overview" },
  { "swipe sideways · ⇧ wheel", "pan" },
  { "drag the lanes", "pan" },
  { "w s", "zoom in, out" },
  { "a d", "pan left, right" },
  { "drag the overview", "move the window" },
  { "The range", "" },
  { "drag the time axis", "select a range; a click clears it" },
  { "double-click", "a span, a frame's row or a burn's: its time is the range" },
  { "f · z", "zoom to the range, or fit the selected frame or span" },
  { "0", "the whole recording" },
  { "Elsewhere", "" },
  { "/", "filter spans by name" },
  { "a table's header", "sort by it; again, the other way" },
  { open_key(), "open a recording" },
  { "?", "this card" },
}

local function help(env: kui.Env): kui.Node
  local body: kui.Props = {
    text("Drag the overview to move the timeline. Select a frame or span to see its details. Press ? to reopen this guide.",
      { size = "$kitSize", family = "$kitUi", color = "$kitFg", wrap = "word" } as kui.text),
  }
  for i, k in ipairs(KEYS) do
    if k[2] == "" then
      body[#body + 1] = row { key = "h" .. i, pad = { t = 6 },
        text(k[1], { size = "$kitSizeLabel", family = "$kitUi", bold = true, color = "$kitAccent" } as kui.text) }
    else
      body[#body + 1] = row { key = "k" .. i, width = "grow", gap = 12, cross_align = "center",
        row { width = 170, text(k[1], { size = "$kitSizeLabel", family = "$kitData", color = "$kitFg", max_lines = 1 } as kui.text) },
        column { width = "grow", text(k[2], { size = "$kitSizeLabel", family = "$kitUi", color = "$kitMuted", wrap = "word" } as kui.text) } }
    end
  end
  local children = body as {any:any}
  children.actions = { kit.button({ key = "help-ok", label = "Got it", variant = "primary", on_press = { kind = "help_close" } }) }
  return kit.dialog({ key = "help-card", title = "Keys and gestures", width = math.min(520, env.viewport_w - 32), on_dismiss = { kind = "help_close" } },
    children)
end

local function confirm_bundle(env: kui.Env, path: string): kui.Node
  local children: {any:any} = {
    text(path, { family = "$kitData", color = "$kitFg", size = "$kitSize", wrap = "glyph", max_lines = 4, ellipsis = true } as kui.text),
    text("This app can read and change your files and start other programs. Only run it if you trust its source.",
      { family = "$kitUi", color = "$kitMuted", size = "$kitSize", wrap = "word" } as kui.text),
    actions = {
      kit.button({ key = "bundle-cancel", label = "Cancel", variant = "primary", on_press = { kind = "bundle_cancel" } }),
      kit.button({ key = "bundle-run", label = "Run app", on_press = { kind = "bundle_run" } }),
    },
  }
  return kit.dialog({ key = "bundle", title = "Run this Kui app?", width = math.min(460, env.viewport_w - 32),
    on_dismiss = { kind = "bundle_cancel" } }, children)
end

global function view(env: kui.Env): kui.Node
  local m = model
  return column { key = "root", width = "grow", height = "grow", bg = "$kitBg",
    on_key = { kind = "keys" }, key_focus = env.focus == nil or nil,
    on_drop = { kind = "dropped" },
    window_events = { on_open = { kind = "documents" } },
    kit.settings(({
      skin = "neutral", density = "compact", radius = 3,
      roles = { accent = { light = 0x000000ff, dark = 0xffffffff } },
    } as {string:any}) as kit.SettingsProps),
    menus(m),
    toolbar(m),
    m.ins and inspector.view(m.ins, env) or welcome(m),
    status(m),
    m.bundle and confirm_bundle(env, m.bundle) or (m.help and help(env) or nil),
  }
end

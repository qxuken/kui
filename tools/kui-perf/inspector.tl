-- The inspector (ADR 0075, decisions 7–10 and 13): one recording, drawn
-- from the channels `kui.trace` keeps in Rust — the frames as an
-- overview, the spans and marks as Kit's waterfall with counters and
-- gauges as graph lanes under it on the same window, the frame or span
-- selected, and the tables over the window — and what the keys, the
-- filter and the window do to it. The shell (main.tl) owns the file;
-- this owns everything about one recording, so a devtools tab can mount
-- it over the live recording later.

local kit = require("kit.ui")
local state = require("state")

local type Inspector = state.Inspector
local type Msg = state.Msg

local record inspector
  new: function(rec: kui.Recording, prefs: state.Prefs): Inspector
  update: function(st: Inspector, msg: Msg): boolean
  key: function(st: Inspector, key: {string:any}): boolean
  view: function(st: Inspector, env: kui.Env): kui.Node
  filtering: function(st: Inspector): boolean
  grew: function(st: Inspector)
  restat: function(st: Inspector)
  focus: function(st: Inspector, flag: string, value: string)
end

local LANE_H = 52
-- The y labels' column of the graph lanes, and the empty one the
-- waterfall keeps beside its lanes, so both plots start at one x.
local GUTTER = 44
-- The waterfall's own padding, which the lanes under it match.
local PAD = 10
-- The least the timeline and the dock under it are, in px.
local DOCK_MIN = 140
-- The most the waterfall's lanes take before they scroll: twelve lanes.
local WF_MAX = 12 * 22
local TABS = {
  { value = "frames", label = "Frames" },
  { value = "spans", label = "Spans" },
  { value = "origins", label = "Origins" },
  { value = "components", label = "Components" },
  { value = "counters", label = "Counters" },
  { value = "burns", label = "Burns" },
  { value = "gaps", label = "Gaps" },
}

local function ms(v: number): string
  if not v then return "—" end
  if v >= 1000 then return ("%.2f s"):format(v / 1000) end
  if v >= 10 then return ("%.1f ms"):format(v) end
  return ("%.2f ms"):format(v)
end

local function muted(s: string): kui.Node
  return text(s, { size = "$kitSizeLabel", family = "$kitUi", color = "$kitMuted", max_lines = 1, ellipsis = true } as kui.text)
end

local function extent(st: Inspector): number, number
  local s = st.session
  return (s.start or 0) as number, (s.finish or 1) as number
end

-- The first row of `ch` whose `field` is at least `t` (the column sorted).
local function first_at(ch: kui.Channel, field: string, t: number): integer
  local lo, hi = 0, #ch
  while lo < hi do
    local mid = (lo + hi) // 2
    if (ch:get(mid, field) as number) < t then lo = mid + 1 else hi = mid end
  end
  return lo
end

-- A visible row for an original timeline index. A filtered-out index has
-- no row; its insertion position must never select the following frame.
local function frame_row(ch: kui.Channel, index: integer): integer
  if not index then return nil end
  local at = first_at(ch, "index", index)
  if at < #ch and ch:get(at, "index") == index then return at end
  return nil
end

local function set_window(st: Inspector, v0: number, v1: number)
  local lo, hi = extent(st)
  local len = math.max(v1 - v0, 0.01)
  len = math.min(len, hi - lo)
  if v0 < lo then v0 = lo end
  if v0 + len > hi then v0 = hi - len end
  st.v0, st.v1 = v0, v0 + len
  st.measurement = nil
  st.stale = true
  st.moves = (st.moves or 0) + 1
end

local function apply_filter(st: Inspector)
  local shown: {string} = nil
  local hidden = 0
  for _, off in pairs(st.origins) do if off then hidden = hidden + 1 end end
  if hidden > 0 then
    shown = {}
    for _, name in ipairs((st.session.origins or {}) as {string}) do
      if not st.origins[name] then shown[#shown + 1] = name end
    end
  end
  st.rec:filter({
    origins = shown,
    name = st.name ~= "" and st.name or nil,
    hide_names = not st.devtools and { "devtools" } or nil,
    min_us = st.min_us > 0 and st.min_us or nil,
    verdicts = st.frames == "slow" and { "slow", "late", "blocked", "waited" } or nil,
    hide_unchanged = st.frames == "changed" or nil,
  })
  st.frame, st.span = -1, -1
  st.frame_ref, st.span_ref = nil, nil
  st.stale = true
  st.stats_for = nil
end

-- The tables over the window: the readings `rec:stats` takes in Rust,
-- made into channels for Kit's tables.
local function tables_of(s: {string:any}): {string:kui.Channel}
  local function list(k: string): {{string:any}} return (s[k] or {}) as {{string:any}} end
  local t: {string:kui.Channel} = {}
  do
    local name, origin, calls, per, total, self, worst: {any}, {any}, {any}, {any}, {any}, {any}, {any} = {}, {}, {}, {}, {}, {}, {}
    for i, r in ipairs(list("spans")) do
      name[i], origin[i], calls[i] = r.name, r.origin, r.calls
      per[i], total[i], self[i], worst[i] = r.per_frame ~= nil and r.per_frame or "—", r.total, r.self, r.worst
    end
    t.spans = channel({ name = name, origin = origin, calls = calls, per_frame = per, total = total, self = self, worst = worst })
  end
  do
    local origin, self, spans: {any}, {any}, {any} = {}, {}, {}
    for i, r in ipairs(list("origins")) do origin[i], self[i], spans[i] = r.origin, r.self, r.spans end
    t.origins = channel({ origin = origin, self = self, spans = spans })
  end
  do
    local comp, placed, replayed, why: {any}, {any}, {any}, {any} = {}, {}, {}, {}
    for i, r in ipairs(list("components")) do
      comp[i], placed[i] = r.component, r.placed
      replayed[i] = ("%d%%"):format(math.floor((r.replayed as number) * 100 / math.max(1, r.placed as number) + 0.5))
      local f = ((r.fresh or {}) as {{string:any}})[1]
      why[i] = f and (("%s %s ×%d"):format(f.answer as string, f.why as string, f.count as integer)) or "—"
    end
    t.components = channel({ component = comp, placed = placed, replayed = replayed, why = why })
  end
  do
    local name, kind, a, b, c: {any}, {any}, {any}, {any}, {any} = {}, {}, {}, {}, {}
    for _, r in ipairs(list("counters")) do
      local i = #name + 1
      name[i], kind[i], a[i], b[i], c[i] = r.name, "counter", ("avg %.2f"):format(r.avg as number), ("most %d"):format(r.max as integer), ""
    end
    for _, r in ipairs(list("gauges")) do
      local i = #name + 1
      name[i], kind[i], a[i], b[i], c[i] = r.name, "gauge", ("last %.0f"):format(r.last as number),
        ("least %.0f"):format(r.least as number), ("most %.0f"):format(r.most as number)
    end
    t.counters = channel({ name = name, kind = kind, a = a, b = b, c = c })
  end
  do
    local first, last, n: {any}, {any}, {any} = {}, {}, {}
    for i, r in ipairs(list("burns")) do first[i], last[i], n[i] = r.first, r.last, r.frames end
    t.burns = channel({ first = first, last = last, frames = n })
  end
  return t
end

-- Whether the filter hides what the user asked it to (the devtools' own
-- spans, hidden by default, are not that).
function inspector.filtering(st: Inspector): boolean
  for _, off in pairs(st.origins) do if off then return true end end
  return st.name ~= "" or st.min_us > 0 or st.frames ~= "all"
end

function inspector.restat(st: Inspector)
  local key = ("%s-%s-%s-%s"):format(tostring(st.v0), tostring(st.v1), tostring(#st.rec.frames), tostring(#st.rec.spans))
  if key == st.stats_for and st.stats then st.stale = false return end
  local lo, hi = extent(st)
  if st.measurement then st.stats = st.rec:scope_readings(st.measurement)
  elseif st.v0 <= lo and st.v1 >= hi then st.stats = st.rec:stats()
  else st.stats = st.rec:readings(st.v0, math.max(st.v1, st.v0 + 0.001)) end
  st.stats_for = key
  st.tables = tables_of(st.stats)
  local wanted: {integer:boolean} = {}
  for _, i in ipairs((st.stats.frame_indices or {}) as {integer}) do wanted[i] = true end
  local rows: {integer} = {}
  local frames = st.rec.frames
  for i = 0, #frames - 1 do
    if wanted[frames:get(i, "index") as integer] then rows[#rows + 1] = i end
  end
  st.tables.frames = frames:take(rows)
  st.stale = false
end

function inspector.new(rec: kui.Recording, prefs: state.Prefs): Inspector
  local s = rec:session()
  local st: Inspector = {
    rec = rec, session = s, follow = false, frame = -1, span = -1,
    tab = "frames", pane = "detail", split = prefs.split or 0.42, dock = prefs.dock or 0.58,
    lanes = {}, series = {}, origins = prefs.origins or {}, name = prefs.name or "", min_us = prefs.min_us or 0,
    frames = prefs.frames or "all", devtools = prefs.devtools == true, search_focus = 0,
    sorts = {}, shown = {},
  }
  local lo, hi = (s.start or 0) as number, (s.finish or 1) as number
  st.v0, st.v1 = lo, hi
  local app = (s.app or "") as string
  local wanted = prefs.lanes and prefs.lanes[app]
  local names = rec:series_names()
  if wanted then
    for _, n in ipairs(wanted) do
      for _, have in ipairs(names) do if have == n then st.lanes[#st.lanes + 1] = n end end
    end
  else
    for i, n in ipairs(names) do if i <= 2 then st.lanes[#st.lanes + 1] = n end end
  end
  -- No origin is hidden yet, so the filter needs no reading first; the
  -- tables are read after the first frame (`view`).
  apply_filter(st)
  return st
end

-- More came (Live): the window rides the end while it is followed.
function inspector.grew(st: Inspector)
  st.session = st.rec:session()
  st.stats_for = nil
  st.series = {}
  if st.follow then
    local lo, hi = extent(st)
    local len = st.v1 - st.v0
    st.v0, st.v1 = math.max(lo, hi - len), hi
  end
  st.stale = true
end

-- The next (or previous) row of `rec.frames` from `from` whose column
-- `field` is `want`, the first of a run when `run`.
local function seek(st: Inspector, from: integer, step: integer, field: string, want: any, run: boolean): integer
  local f = st.rec.frames
  local i = from + step
  while i >= 0 and i < #f do
    if f:get(i, field) == want and (not run or i == 0 or f:get(i - 1, field) ~= want) then return i end
    i = i + step
  end
  return nil
end

-- Selects frame row `row`, the window moved to show it when it is out.
local function select_frame(st: Inspector, row: integer)
  local f = st.rec.frames
  if row < 0 or row >= #f then return end
  st.frame, st.span = row, -1
  st.frame_ref, st.span_ref = f:get(row, "frame") as integer, nil
  local b, e = f:get(row, "begin") as number, f:get(row, "end") as number
  if b < st.v0 or e > st.v1 then
    local len = st.v1 - st.v0
    set_window(st, b - len / 2, b + len / 2)
    st.follow = false
  end
end

-- Up and down the waterfall's lanes: the span selected's parent, and its
-- first child — or, with none selected, the first span of the top lane in
-- the window. The spans are in tree order, each one's subtree in the rows
-- right after it: its parent is the nearest row before it a lane up on
-- its track, its children the rows a lane down until one is back at its
-- own lane. A walk stops at `REACH` rows.
local REACH = 200000

local function span_at(st: Inspector, row: integer): number, integer, integer
  local sp = st.rec.spans
  return sp:get(row, "start") as number, math.floor(sp:get(row, "depth") as number),
    math.floor(sp:get(row, "track") as number)
end

local function parent(st: Inspector): integer
  if st.span < 0 then return nil end
  local _, d, t = span_at(st, st.span)
  if d <= 0 then return nil end
  local i = st.span - 1
  while i >= 0 and st.span - i <= REACH do
    local _, pd, pt = span_at(st, i)
    if pd == d - 1 and pt == t then return i end
    i = i - 1
  end
  return nil
end

local function child(st: Inspector): integer
  local sp = st.rec.spans
  if st.span < 0 then
    -- The window's first span on the top lane, from the channel's lanes
    -- (Rust keeps them per revision, as the waterfall's).
    -- Zoomed out, the first is a strip of spans merged; its first span
    -- is the first of a window of that strip alone, merging nothing.
    local lanes = sp:lanes("start", "len", "depth")
    local runs = lanes:window(0, st.v0, st.v1, (st.v1 - st.v0) * 1e-4)
    if #runs.s == 0 then return nil end
    if runs.row[1] >= 0 then return runs.row[1] end
    local inner = lanes:window(0, runs.s[1], runs.e[1], 0)
    return #inner.s > 0 and inner.row[1] >= 0 and inner.row[1] or nil
  end
  local _, d, t = span_at(st, st.span)
  local best, best_s: integer, number = nil, nil
  local i = st.span + 1
  while i < #sp and i - st.span <= REACH do
    local cs, cd, ct = span_at(st, i)
    if ct == t and cd <= d then break end
    -- The earliest of them: siblings are kept latest first.
    if cd == d + 1 and ct == t and (not best_s or cs < best_s) then best, best_s = i, cs end
    i = i + 1
  end
  return best
end

-- Selects span row `row`, the window moved to show it when it is out.
local function select_span(st: Inspector, row: integer)
  if not row then return end
  st.pane = "detail"
  st.span = row
  st.span_ref = st.rec.spans:get(row, "id") as integer
  local s = span_at(st, row)
  local l = st.rec.spans:get(row, "len") as number
  if s + l < st.v0 or s > st.v1 then
    local len = st.v1 - st.v0
    set_window(st, s + l / 2 - len / 2, s + l / 2 + len / 2)
    st.follow = false
  end
end

local function frame_detail(st: Inspector): kui.TraceFrame
  if st.frame_ref then return st.rec:frame_id(st.frame_ref) end
  if st.frame < 0 or st.frame >= #st.rec.frames then return nil end
  return st.rec:frame_id(st.rec.frames:get(st.frame, "frame") as integer)
end

local function span_detail(st: Inspector): kui.TraceSpan
  if st.span_ref then return st.rec:span_id(st.span_ref) end
  if st.span < 0 or st.span >= #st.rec.spans then return nil end
  return st.rec:span_id(st.rec.spans:get(st.span, "id") as integer)
end

-- Startup focus uses the same selection resolver as terminal queries. A
-- direct reference must remain visible even if saved preferences hide it.
function inspector.focus(st: Inspector, flag: string, value: string)
  local scope = st.rec:focus(flag, value)
  st.origins, st.name, st.min_us, st.frames, st.devtools = {}, "", 0, "all", true
  apply_filter(st)
  if scope.from and scope.to then set_window(st, scope.from as number, scope.to as number) end
  if scope.frame_id then
    st.frame_ref = scope.frame_id as integer
    local f = st.rec.frames
    st.frame = #f -- an incomplete frame may not have a published row yet
    for i = 0, #f - 1 do
      if f:get(i, "frame") == scope.frame_id then st.frame = i; break end
    end
  elseif scope.span_id then
    st.span_ref = scope.span_id as integer
    local sp = st.rec.spans
    for i = 0, #sp - 1 do
      if sp:get(i, "id") == scope.span_id then st.span = i; break end
    end
    if scope.span_start and scope.span_finish then
      local a, b = scope.span_start as number, scope.span_finish as number
      local pad = math.max((b - a) * 0.1, 0.01)
      set_window(st, a - pad, b + pad)
    end
  end
  st.measurement = scope.requested as {string:any}
  st.follow = false
end

local function fit_recording(st: Inspector)
  local lo, hi = extent(st)
  set_window(st, lo, hi)
  st.follow = false
end

local function fit(st: Inspector)
  if st.r0 then
    set_window(st, st.r0, st.r1)
    st.r0, st.r1 = nil, nil
  elseif st.span >= 0 or st.span_ref then
    local s = span_detail(st)
    if s then set_window(st, s.start - s.len * 0.1, s.start + s.len * 1.1) end
  elseif st.frame >= 0 or st.frame_ref then
    local d = frame_detail(st)
    if d then
      local from = d.begin - d.gap
      local finish = d.finish or d.begin
      set_window(st, from, finish + math.max((finish - from) * 0.1, 0.01))
    end
  end
  st.follow = false
end

function inspector.key(st: Inspector, key: {string:any}): boolean
  if key.phase ~= "down" or key.ctrl or key.super or key.alt then return false end
  local c = key.code as string
  local len = st.v1 - st.v0
  local mid = (st.v0 + st.v1) / 2
  if c == "right" or c == "l" then select_frame(st, math.max(st.frame, -1) + 1)
  elseif c == "left" or c == "h" then select_frame(st, math.max(st.frame - 1, 0))
  elseif c == "down" or c == "j" then select_span(st, child(st))
  elseif c == "up" or c == "k" then select_span(st, parent(st))
  elseif c == "]" or c == "[" then
    local i = seek(st, st.frame, c == "]" and 1 or -1, "verdict", "slow", false)
    if i then select_frame(st, i) end
  elseif c == "}" or c == "{" then
    local i = seek(st, st.frame, c == "}" and 1 or -1, "burn", true, true)
    if i then select_frame(st, i) end
  elseif c == "w" then set_window(st, mid - len / 4, mid + len / 4); st.follow = false
  elseif c == "s" then set_window(st, mid - len, mid + len); st.follow = false
  elseif c == "a" then set_window(st, st.v0 - len / 5, st.v1 - len / 5); st.follow = false
  elseif c == "d" then set_window(st, st.v0 + len / 5, st.v1 + len / 5); st.follow = false
  elseif c == "f" or c == "z" then fit(st)
  elseif c == "0" then fit_recording(st)
  elseif c == "/" then st.search_focus = st.search_focus + 1
  elseif c == "escape" then
    if st.r0 then st.r0, st.r1 = nil, nil else st.frame, st.span, st.frame_ref, st.span_ref = -1, -1, nil, nil end
  else return false end
  return true
end

-- The wheel or a pinch over a view of the window that spans `w` px from
-- `x0`: rolled up and down or pinched, the window zooms about the time
-- under the pointer (`at` maps the pointer to it); swiped sideways, it
-- pans, a pixel the window's width over `w`.
local function wheel(st: Inspector, s: {string:any}, at: function(number): number, w: number)
  local a, b = st.v0, st.v1
  if b <= a then return end
  local about = math.max(a, math.min(b, at((s.x or 0) as number)))
  local factor = math.exp(-((s.dy or 0) as number) * 0.005 - ((s.zoom or 0) as number))
  local len = math.max((b - a) * factor, 0.01)
  local v0 = about - (about - a) / (b - a) * len
  local shift = ((s.dx or 0) as number) / math.max(w, 1) * len
  set_window(st, v0 - shift, v0 + len - shift)
  st.follow = false
end

-- A table's rows in the order its header asks for: its channel taken in
-- that order in Rust, kept while the channel and the order hold, with
-- the rows it was taken from.
local function shown(st: Inspector, tab: string, ch: kui.Channel): kui.Channel, {integer}
  local by = st.sorts[tab]
  if not by or not ch then st.shown[tab] = nil; return ch, nil end
  local key = ("%s@%s/%s/%s"):format(tostring(ch.id), tostring(ch.rev), by.field, tostring(by.desc))
  local c = st.shown[tab]
  if not c or c.key ~= key then
    local order = ch:sort(by.field, by.desc)
    c = { key = key, ch = ch:take(order), order = order }
    st.shown[tab] = c
  end
  return c.ch, c.order
end

-- The row of `order` holding `row`, 0-based; nil when it is not there.
local function place_of(st: Inspector, tab: string, row: integer): integer
  local c = st.shown[tab]
  if not c then return row end
  if not c.inv then
    c.inv = {}
    for i, r in ipairs(c.order) do c.inv[r] = i - 1 end
  end
  return c.inv[row]
end

function inspector.update(st: Inspector, msg: Msg): boolean
  local k = msg.kind
  if k == "ins_restat" then
    -- Read only once the window has been still since it was asked for:
    -- a pan or a zoom that goes on asks again, so a whole long
    -- recording's tables (300 ms over 72,000 frames) are not read every
    -- 150 ms of it.
    st.restat_due = false
    if st.stale and msg.value == st.moves then inspector.restat(st) end
  elseif k == "ins_zoom" then
    -- Zooming to the range spends it.
    local z = msg.zoom
    if st.r0 and math.abs(z.start - st.r0) < 1e-9 and math.abs(z.start + z.length - st.r1) < 1e-9 then
      st.r0, st.r1 = nil, nil
    end
    set_window(st, z.start, z.start + z.length)
    st.follow = false
  elseif k == "ins_range" then
    local r = msg.range
    if r.length > 0 then st.r0, st.r1 = r.start, r.start + r.length else st.r0, st.r1 = nil, nil end
  elseif k == "ins_span" then
    if msg.select.row >= 0 then st.pane = "detail" end
    st.span = msg.select.row
    st.span_ref = st.span >= 0 and st.rec.spans:get(st.span, "id") as integer or nil
  elseif k == "ins_frame" then
    local rows = shown(st, "frames", st.tables and st.tables.frames or st.rec.frames)
    local source = frame_row(st.rec.frames, rows:get(msg.select.row, "index") as integer)
    if source then select_frame(st, source) end
  elseif k == "ins_activate" then
    -- A double click (or Enter) on a frame or a burn: its time is the
    -- range, the window moved to show it.
    local tab = msg.name
    local a, b: number, number
    local f = st.rec.frames
    if tab == "frames" then
      local rows = shown(st, "frames", st.tables and st.tables.frames or f)
      local source = frame_row(f, rows:get(msg.activate.row, "index") as integer)
      if source then
        a, b = f:get(source, "begin") as number, f:get(source, "end") as number
        st.frame = source
        st.frame_ref = f:get(source, "frame") as integer
        st.span, st.span_ref = -1, nil
      end
    elseif tab == "burns" then
      local burns = shown(st, "burns", st.tables.burns)
      local first = frame_row(f, burns:get(msg.activate.row, "first") as integer)
      local last = frame_row(f, burns:get(msg.activate.row, "last") as integer)
      if first and last then a, b = f:get(first, "begin") as number, f:get(last, "end") as number end
    end
    if a and b and b > a then
      st.r0, st.r1 = a, b
      if a < st.v0 or b > st.v1 then
        local len = math.max(st.v1 - st.v0, (b - a) * 1.5)
        set_window(st, (a + b) / 2 - len / 2, (a + b) / 2 + len / 2)
        st.follow = false
      end
    end
  elseif k == "ins_burn" then
    local burns = shown(st, "burns", st.tables.burns)
    local first = burns:get(msg.select.row, "first") as integer
    -- A burn names the timeline's frame; the frames view's row for it.
    local f = st.rec.frames
    local source = frame_row(f, first)
    if source then select_frame(st, source) end
  elseif k == "ins_sort" then
    -- A header: by it, the greatest first for a number; again, the
    -- other way; the frames by their number, as they came.
    local tab, field = msg.name, msg.sort.field as string
    local by = st.sorts[tab]
    if by and by.field == field then
      by.desc = not by.desc
    else
      local ch = (st.tables or {})[tab] or (tab == "frames" and st.rec.frames or nil)
      local v = ch and #ch > 0 and ch:get(0, field) or nil
      st.sorts[tab] = { field = field, desc = v is number }
    end
    by = st.sorts[tab]
    if tab == "frames" and field == "frame" and not by.desc then st.sorts[tab] = nil end
    -- Taken now: the table and a pick in it read it next.
    shown(st, tab, (st.tables or {})[tab] or (tab == "frames" and st.rec.frames or nil))
  elseif k == "ins_wheel" then
    local r = msg.value as {string:number}
    if r and r.w and r.w > 0 then
      local a, b = st.v0, st.v1
      wheel(st, msg.scroll, function(x: number): number return a + (x - r.x) / r.w * (b - a) end, r.w)
    end
  elseif k == "ins_overview_wheel" then
    -- Over the overview the pointer names a time of the whole recording,
    -- the window zooming about it once it is in the window.
    local r = msg.value as {string:number}
    if r and r.w and r.w > 0 then
      local lo, hi = extent(st)
      wheel(st, msg.scroll, function(x: number): number return lo + (x - r.x) / r.w * (hi - lo) end,
        r.w * (st.v1 - st.v0) / math.max(hi - lo, 1e-9))
    end
  elseif k == "ins_tab" or k == "ins_pane" then
    -- Keep the user's table active across the dock breakpoint. Detail
    -- occupies its own column when wide, so it never replaces that table.
    st.pane = msg.change.value as string
    if st.pane ~= "detail" then st.tab = st.pane end
  elseif k == "ins_split" then st.split = msg.resize.fraction
  elseif k == "ins_dock" then st.dock = msg.resize.fraction
  elseif k == "ins_toggle_filters" then st.filters_open = not st.filters_open
  elseif k == "ins_filters_reset" then
    st.name, st.min_us, st.frames, st.origins, st.devtools = "", 0, "all", {}, false
    apply_filter(st)
  elseif k == "ins_name" then st.name = msg.change.text as string; apply_filter(st)
  elseif k == "ins_frames" then st.frames = msg.change.value as string; apply_filter(st)
  elseif k == "ins_min" then st.min_us = tonumber(msg.change.value as string) or 0; apply_filter(st)
  elseif k == "ins_origin" then
    st.origins[msg.name] = not st.origins[msg.name]
    apply_filter(st)
  elseif k == "ins_devtools" then st.devtools = not st.devtools; apply_filter(st)
  elseif k == "ins_lane" then
    local found = false
    for i, n in ipairs(st.lanes) do
      if n == msg.name then table.remove(st.lanes, i); found = true break end
    end
    if not found then st.lanes[#st.lanes + 1] = msg.name end
  elseif k == "ins_fit" then fit_recording(st)
  elseif k == "ins_latest" then
    st.follow = true
    local lo, hi = extent(st)
    local len = st.v1 - st.v0
    set_window(st, math.max(lo, hi - len), hi)
  elseif k == "ins_overview" then
    -- A press or a drag on the overview moves the window's middle there.
    local r = msg.value as {string:number}
    if r and r.w and r.w > 0 then
      local lo, hi = extent(st)
      local at = lo + (hi - lo) * math.max(0, math.min(1, ((msg.drag.x or 0) - r.x) / r.w))
      local len = st.v1 - st.v0
      set_window(st, at - len / 2, at + len / 2)
      st.follow = false
    end
  else
    return false
  end
  return true
end

-- ---------- the parts ----------

local function overview(st: Inspector, env: kui.Env): kui.Node
  local r = env.layout_of("overview")
  local w = r and r.w or 600
  local lo, hi = extent(st)
  local x0 = (st.v0 - lo) / math.max(hi - lo, 1e-9) * w
  local x1 = (st.v1 - lo) / math.max(hi - lo, 1e-9) * w
  -- The window at least 8 px wide about its middle, so a zoomed-in one is
  -- still seen; what lies outside it dimmed, its edge in the ink, not the
  -- accent the frames are drawn in.
  local ww = math.max(8, x1 - x0)
  local bx = math.max(0, math.min(w - ww, (x0 + x1) / 2 - ww / 2))
  local function dim(key: string, from: number, to: number): kui.Node
    if to - from < 0.5 then return nil end
    return column { key = key, float = { anchor = "parent", dx = from, dy = 0 }, width = to - from, height = 40,
      bg = "$kitBg", opacity = 0.7 }
  end
  return column { key = "overview", width = "grow", height = 40, clip = true,
    on_layout = { kind = "ins_layout" },
    on_drag = { kind = "ins_overview", value = r and { x = r.x, w = r.w } or nil },
    on_scroll = { kind = "ins_overview_wheel", value = r and { x = r.x, w = r.w } or nil },
    label = "Overview: the work of every frame; drag to move the window",
    #st.rec.frames > 0 and kit.sparkline({ key = "ov-line", data = st.rec.frames, field = "work",
      width = w, height = 40, unit = "ms" }) or nil,
    dim("ov-before", 0, bx),
    dim("ov-after", bx + ww, w),
    column { key = "ov-window", float = { anchor = "parent", dx = bx, dy = 0 },
      width = ww, height = 40, border = { w = 2, color = "$kitFg" } },
  }
end

local function lanes(st: Inspector, env: kui.Env): kui.Node
  -- The lanes take what the waterfall leaves, and scroll past it.
  -- Padded as the waterfall is, and their y labels as wide as its gutter,
  -- so a lane's plot runs under its lanes at the same x.
  local rows: kui.Props = { key = "lanes", width = "grow", height = "grow", gap = 6, scroll_y = true,
    pad = { x = PAD } }
  for _, name in ipairs(st.lanes) do
    local ch = st.series[name]
    if not ch then
      ch = st.rec:series(name)
      st.series[name] = ch
    end
    if ch then
      -- Its plot starts past the gutter and its gap; the wheel and a pinch
      -- over it zoom the window as over the waterfall.
      local r = env.layout_of("lane-" .. name)
      local plot = r and { x = r.x + GUTTER + 6, w = r.w - GUTTER - 6 } or nil
      rows[#rows + 1] = column { key = "lane-" .. name, width = "grow", gap = 2,
        on_layout = { kind = "ins_layout" }, on_scroll = { kind = "ins_wheel", value = plot },
        row { width = "grow", cross_align = "center", main_align = "end",
          kit.icon_button({ key = "hide-" .. name, icon = "x", label = "Hide the " .. name .. " lane",
            on_press = { kind = "ins_lane", name = name } }) },
        kit.line_chart({ key = "chart-" .. name, data = ch, x = "at",
          series = { { field = "value", name = name } }, height = LANE_H, x_min = st.v0, x_max = st.v1,
          x_unit = "ms", gutter = GUTTER }),
      }
    end
  end
  return column(rows)
end

local function lane_picker(st: Inspector): kui.Node
  local shown: {string:boolean} = {}
  for _, n in ipairs(st.lanes) do shown[n] = true end
  local items: kui.Props = { key = "lane-picker", gap = 4, cross_align = "center", wrap_children = true,
    muted("Lanes") }
  for _, n in ipairs(st.rec:series_names()) do
    items[#items + 1] = kit.button({ key = "lane-toggle-" .. n, label = n, pressed = shown[n] == true,
      variant = "ghost", on_press = { kind = "ins_lane", name = n } })
  end
  return row(items)
end

local function entry(k: string, v: string, mono?: boolean): {string:any}
  return { key = k, value = v, mono = mono }
end

local function detail(st: Inspector): kui.Node
  if st.span >= 0 or st.span_ref then
    local s = span_detail(st)
    if s then
      -- A component's fill first says whether it replayed or drew fresh,
      -- and why (a prop it was given moved, it heard its own event, it
      -- read the clock…), and the span it was recorded as.
      local entries: {kit.Entry} = {}
      if s.component then
        entries[#entries + 1] = entry("drawn", (s.answer or "—") .. (s.why and (" · " .. s.why) or "")) as kit.Entry
        entries[#entries + 1] = entry("recorded as", s.span) as kit.Entry
      end
      for _, e in ipairs({
          entry("span ID", tostring(s.id), true), entry("parent ID", tostring(s.parent), true),
          entry("origin", s.origin), entry("start", ms(s.start), true), entry("length", ms(s.len), true),
          entry("self", ms(s.self), true), entry("cpu", s.cpu and ms(s.cpu) or "—", true),
          entry("track", s.track), entry("depth", tostring(s.depth), true),
          entry("node", s.node ~= "" and s.node or "—", true), entry("cut", s.cut and "yes" or "no"),
        } as {kit.Entry}) do entries[#entries + 1] = e end
      return column { key = "detail", width = "grow", gap = 8,
        text(s.name, { size = "$kitSizeTitle", family = "$kitUi", bold = true, color = "$kitFg" } as kui.text),
        kit.inspector({ key = "span-entries", key_width = 110, entries = entries }),
      }
    end
  end
  if st.frame < 0 and not st.frame_ref then
    return column { key = "no-frame", width = "grow", height = "grow",
      main_align = "center", cross_align = "center", gap = 6,
      text("Click a span or use ← and → to inspect frames.",
        { size = "$kitSize", family = "$kitUi", color = "$kitMuted", wrap = "word" } as kui.text) }
  end
  local f = frame_detail(st)
  if not f then return kit.empty({ key = "gone", title = "That frame is filtered out" }) end
  local v = f.verdict or { kind = "unavailable" } as kui.TraceVerdict
  local verdict = v.kind
  if v.kind == "slow" then verdict = ("slow — %s of work, most in %s%s"):format(ms(v.work), v.phase, v.span and (" (" .. v.span .. ")") or "")
  elseif v.kind == "late" then verdict = ("late — its input waited %s%s"):format(ms(v.wait), v.slept and ", the loop asleep" or "")
  elseif v.kind == "blocked" then verdict = ("blocked — %s busy outside kui"):format(ms(v.busy))
  elseif v.kind == "waited" then verdict = ("waited — %s wall, %s on a CPU"):format(ms(v.wall), ms(v.cpu))
  elseif v.kind == "wasted" then verdict = "wasted — drew what the frame before drew"
  elseif v.kind == "burn" then verdict = ("burn — frame %d of %d with no input"):format(v.k, v.of)
  elseif v.kind == "fine" then verdict = ("fine — %d%% of the budget"):format(math.floor(v.share * 100 + 0.5)) end
  local entries: {kit.Entry} = {
    entry("verdict", verdict) as kit.Entry, entry("work", ms(f.work), true) as kit.Entry,
    entry("timing", "Core/driver recording; GPU completion and display unavailable") as kit.Entry,
    entry("gap", ms(f.gap), true) as kit.Entry, entry("nodes", tostring(f.nodes), true) as kit.Entry,
    entry("why", #f.causes > 0 and table.concat(f.causes, ", ") or "nobody here asked") as kit.Entry,
  }
  for _, p in ipairs({ "handler", "build", "devtools", "layout", "emit", "render", "vsync wait" }) do
    local x = f.phases[p]
    if x and x > 0 then entries[#entries + 1] = entry(p, ms(x), true) as kit.Entry end
  end
  if f.path then
    local legs: {string} = {}
    for _, l in ipairs(f.path.legs) do legs[#legs + 1] = ("%s %s"):format(l.what, ms(l.ms)) end
    local endpoint = f.path.endpoint == "present_call" and "present call" or f.path.endpoint == "core_end" and "core end" or "frame begin"
    entries[#entries + 1] = entry("input to " .. endpoint, ("%s %s: %s"):format(f.path.input, ms(f.path.total), table.concat(legs, " · "))) as kit.Entry
  end
  for _, h in ipairs(f.holders) do entries[#entries + 1] = entry("held by", h.what .. " " .. h.name) as kit.Entry end
  for _, p in ipairs(f.fresh) do
    entries[#entries + 1] = entry("drawn fresh", ("%s %s%s"):format(p.component, p.answer, p.why ~= "" and (" · " .. p.why) or "")) as kit.Entry
  end
  for _, n in ipairs(f.notes) do entries[#entries + 1] = entry("note", n) as kit.Entry end
  for name, value in pairs(f.counters) do entries[#entries + 1] = entry(name, tostring(value), true) as kit.Entry end
  return column { key = "detail", width = "grow", gap = 8,
    text(("Frame %d"):format(f.frame), { size = "$kitSizeTitle", family = "$kitUi", bold = true, color = "$kitFg" } as kui.text),
    kit.inspector({ key = "frame-entries", key_width = 120, entries = entries }),
  }
end

local function col(field: string, title: string, width?: number, mono?: boolean, priority?: integer): kit.Column
  return { field = field, title = title, width = width, priority = priority, mono = mono, align = mono and "end" or nil } as kit.Column
end

local function table_for(st: Inspector, tab: string): kui.Node
  local by = st.sorts[tab]
  local sort = by and by.field or nil
  local desc = by and by.desc or nil
  local on_sort = { kind = "ins_sort", name = tab }
  if tab == "frames" then
    local source = st.tables and st.tables.frames or st.rec.frames
    local rows = shown(st, "frames", source)
    local sel: integer = nil
    if st.frame >= 0 then
      local index = st.rec.frames:get(st.frame, "index") as integer
      if index then
        local at = first_at(source, "index", index)
        if at < #source and source:get(at, "index") == index then sel = place_of(st, "frames", at) end
      end
    end
    return kit.table({ key = "t-frames", rows = rows, selected = sel, sort = sort or "frame", descending = desc,
      on_sort = on_sort, on_select = { kind = "ins_frame" }, on_activate = { kind = "ins_activate", name = "frames" },
      grow = true, columns = {
        -- Phases and causes also appear in Detail. Keep the frame number,
        -- work and verdict together even in a narrow dock.
        col("frame", "frame", 60, true), col("work", "work", 66, true), col("build", "build", 60, true, 2),
        col("layout", "layout", 60, true, 2), col("render", "render", 60, true, 2), col("verdict", "verdict", 74),
        col("causes", "why it ran", nil, false, 1),
      } })
  end
  local t = st.tables or {}
  if tab == "gaps" then
    local g = ((st.stats or {}).gaps or {}) as {string:number}
    return kit.inspector({ key = "t-gaps", key_width = 140, entries = {
      entry("between frames", ms(g.total), true), entry("in handlers", ms(g.handlers), true),
      entry("asleep", ms(g.asleep), true), entry("busy outside kui", ms(g.busy), true),
    } as {kit.Entry} })
  end
  local ch = t[tab]
  if not ch then return kit.empty({ key = "t-none", title = "Counting…" }) end
  local cols: {kit.Column}
  local on_select: any = nil
  local on_activate: any = nil
  if tab == "spans" then
    cols = { col("name", "span"), col("origin", "origin", 90), col("calls", "calls", 70, true),
      col("per_frame", "per frame", 80, true), col("worst", "worst", 70, true), col("self", "self", 80, true) }
  elseif tab == "origins" then
    cols = { col("origin", "origin"), col("self", "own time", 100, true), col("spans", "spans", 80, true) }
  elseif tab == "components" then
    cols = { col("component", "component"), col("placed", "placed", 80, true), col("replayed", "replayed", 80, true),
      col("why", "most often fresh for") }
  elseif tab == "counters" then
    cols = { col("name", "name"), col("kind", "kind", 80), col("a", "", 100, true), col("b", "", 100, true), col("c", "", 100, true) }
  elseif tab == "burns" then
    cols = { col("first", "first frame", 100, true), col("last", "last frame", 100, true), col("frames", "frames", 80, true) }
    on_select = { kind = "ins_burn" }
    on_activate = { kind = "ins_activate", name = "burns" }
  end
  return kit.table({ key = "t-" .. tab, rows = shown(st, tab, ch), columns = cols, grow = true, on_select = on_select,
    on_activate = on_activate, sort = sort, descending = desc, on_sort = on_sort })
end

local function tables(st: Inspector, with_detail: boolean): kui.Node
  local tabs: {kit.Tab} = {}
  if with_detail then tabs[1] = { value = "detail", label = "Detail" } end
  for _, t in ipairs(TABS) do tabs[#tabs + 1] = t as kit.Tab end
  local value = with_detail and st.pane or st.tab
  local scroll = value == "detail" or value == "gaps"
  local body = value == "detail" and detail(st) or table_for(st, value)
  -- The split can make the table pane narrow even on a large display.
  -- Swap only the control so resizing preserves the same table and selection.
  local change = { kind = with_detail and "ins_pane" or "ins_tab" }
  local choices: {kit.Choice} = {}
  for i, tab in ipairs(tabs) do choices[i] = { value = tab.value, label = tab.label } end
  return column { width = "grow", height = "grow", gap = 8,
    when = {
      { width = { below = 660, band = 16 }, hidden = { "tab-strip" } },
      { width = { above = 660, band = 16 }, hidden = { "tab-picker" } },
    },
    column { key = "tab-strip", width = "grow", height = "$kitCtl",
      kit.tabs({ key = with_detail and "pane" or "tables", value = value, tabs = tabs, on_change = change }, {}) },
    row { key = "tab-picker", width = "grow", gap = 8, cross_align = "center", muted("Show"),
      kit.select({ key = with_detail and "pane-choice" or "table-choice", width = 180, value = value, options = choices, on_change = change }) },
    column { key = "tab-body", width = "grow", height = "grow", scroll_y = scroll,
      pad = { r = scroll and 12 or 0 }, body },
  }
end

local function filters(st: Inspector, compact: boolean): kui.Node
  local origins: kui.Props = { key = "origins", gap = 3, cross_align = "center", muted("Origins") }
  for _, name in ipairs((st.session.origins or {}) as {string}) do
    origins[#origins + 1] = kit.button({ key = "origin-" .. name, label = name, pressed = not st.origins[name],
      variant = "ghost", on_press = { kind = "ins_origin", name = name } })
  end
  origins[#origins + 1] = kit.button({ key = "origin-devtools", label = "devtools", pressed = st.devtools,
    variant = "ghost", on_press = { kind = "ins_devtools" } })
  local active = (st.name ~= "" and 1 or 0) + (st.min_us > 0 and 1 or 0) +
    (st.frames ~= "all" and 1 or 0) + (st.devtools and 1 or 0)
  for _, hidden in pairs(st.origins) do if hidden then active = active + 1 end end
  local toggle = active == 0 and "Filters" or ("Filters (%d)"):format(active)
  -- Keep the search and toggle together. Giving the options their own
  -- line at compact widths leaves every choice reachable after Reset appears.
  local root: kui.Props = { key = "filters", width = "grow", gap = compact and 6 or 10,
    row { key = "controls", gap = 8, cross_align = "center",
      row { key = "name-box", width = 180,
        kit.search({ key = "name", value = st.name, placeholder = "Filter spans   /", label = "Filter spans by name",
          focus = st.search_focus, on_change = { kind = "ins_name" } }) },
      compact and kit.button({ key = "toggle", label = toggle, icon = "sliders", pressed = st.filters_open,
        on_press = { kind = "ins_toggle_filters" } }) or nil,
      active > 0 and kit.button({ label = "Reset filters", icon = "reset",
        variant = "ghost", on_press = { kind = "ins_filters_reset" } }) or nil },
    (not compact or st.filters_open) and row { key = "options", width = "grow", gap = 10, cross_gap = 6, cross_align = "center", wrap_children = true,
      kit.segmented({ key = "min", label = "Shortest span shown", value = tostring(math.floor(st.min_us)),
        on_change = { kind = "ins_min" }, options = {
          { value = "0", label = "Any duration" }, { value = "50", label = "≥ 50 µs" },
          { value = "500", label = "≥ 0.5 ms" }, { value = "5000", label = "≥ 5 ms" } } }),
      kit.segmented({ key = "frames-filter", label = "Frames shown", value = st.frames,
        on_change = { kind = "ins_frames" }, options = {
          { value = "all", label = "All frames" }, { value = "slow", label = "Slow" },
          { value = "changed", label = "Changed" } } }),
      row(origins) } or nil,
  }
  if compact then return column(root) end
  return row(root)
end

local function timeline(st: Inspector, env: kui.Env): kui.Node
  local span_count = #st.rec.spans
  -- The waterfall as tall as its lanes, up to WF_MAX: under its last
  -- lane there is nothing to pan or zoom, so the graph lanes take the rest.
  return column { key = "timeline", width = "grow", height = "grow", gap = 6,
    column { key = "wf", width = "grow",
      kit.waterfall({ key = "waterfall", bars = st.rec.spans, marks = st.rec.instants,
        start = st.v0, length = st.v1 - st.v0, selected = st.span >= 0 and st.span or nil,
        range_start = st.r0, range_length = st.r0 and (st.r1 - st.r0) or nil, gutter = GUTTER,
        max_height = WF_MAX, on_select = { kind = "ins_span" }, on_zoom = { kind = "ins_zoom" },
        on_range = { kind = "ins_range" } }) },
    #st.lanes > 0 and lanes(st, env) or nil,
    span_count == 0 and muted("No span is kept by the filter.") or nil,
  }
end

local function scope_label(st: Inspector): kui.Node
  if not st.stats then return muted("Measuring…") end
  local scope = st.stats.scope as {string:any}
  local summary = st.stats.summary as {string:any}
  local range = scope and scope.from and scope.to and (" · %s–%s"):format(ms(scope.from as number), ms(scope.to as number)) or ""
  local filtered = inspector.filtering(st) and " · filtered" or ""
  local incomplete = ((summary.frames or 0) as integer) - ((summary.complete_frames or 0) as integer)
  if incomplete > 0 then filtered = filtered .. (" · %d incomplete"):format(incomplete) end
  local work = (summary.work or {}) as {string:number}
  local tails = work.p99 and (" · work p95 %s / p99 %s"):format(ms(work.p95), ms(work.p99)) or ""
  if summary.over_budget_percent then tails = tails .. (" · %.1f%% over budget"):format(summary.over_budget_percent as number) end
  local frames, groups = (summary.frames or 0) as integer, (st.stats.matched or 0) as integer
  return muted(("%d frame%s%s"):format(frames, frames == 1 and "" or "s", filtered) .. tails ..
    (" · %d span group%s%s"):format(groups, groups == 1 and "" or "s", range))
end

function inspector.view(st: Inspector, env: kui.Env): kui.Node
  -- The tables over the window are read once it has been still a moment:
  -- a pan or a zoom draws its frames without reading them each step.
  if st.stale and not st.restat_due then
    st.restat_due = true
    local moves = st.moves
    kui.timer.after(150, function() kui.dispatch({ kind = "ins_restat", value = moves }) end)
  end
  local bounds = env.layout_of("inspector")
  local compact = (bounds and bounds.w or env.viewport_w) < 860
  -- The bands (decision 9) by the body's own width, a container query
  -- (ADR 0069): wide, the detail beside the tables in the dock; narrower,
  -- one pane of tabs with the detail first, and under 700 px no lane
  -- picker. The filter row switches to a collapsible column at 860 px.
  return column { key = "inspector", on_layout = { kind = "ins_layout" }, width = "grow", height = "grow", gap = 8, pad = { x = 10, t = 8 },
    when = {
      { width = { below = 700, band = 24 }, hidden = { "lane-picker" } },
      { height = { below = 440, band = 16 }, hidden = compact and st.filters_open and { "overview", "lane-picker" } or { "lane-picker" } },
    },
    filters(st, compact),
    scope_label(st),
    overview(st, env),
    lane_picker(st),
    column { key = "bands", width = "grow", height = "grow", gap = 8,
      -- The timeline over the dock, the rule between them dragged.
      kit.split({ key = "dock-split", axis = "column", fraction = st.dock, min = DOCK_MIN,
        on_resize = { kind = "ins_dock" } }, {
        first = { column { key = "top", width = "grow", height = "grow", timeline(st, env) } },
        -- The dock's own width picks its pane: a `when` reaches only the
        -- nodes of the scope it is declared in, and the split's are Kit's.
        second = { column { key = "dock", width = "grow", height = "grow",
          when = {
            { width = { above = 1180, band = 24 }, hidden = { "pane-box" } },
            { width = { below = 1180, band = 24 }, hidden = { "bottom" } },
          },
          column { key = "bottom", width = "grow", height = "grow",
            kit.split({ key = "bottom-split", fraction = st.split, min = 280, on_resize = { kind = "ins_split" } }, {
              first = { column { key = "detail-pane", width = "grow", height = "grow", scroll_y = true, pad = { r = 12 }, detail(st) } },
              second = { column { key = "tables-pane", width = "grow", height = "grow", tables(st, false) } },
            }) },
          column { key = "pane-box", width = "grow", height = "grow", tables(st, true) },
        } },
      }),
    },
  }
end

return inspector

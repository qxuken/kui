-- Charts over a channel. A column is read once per channel revision and
-- kept, then cut into at most two points a pixel (each bucket's least and
-- greatest), so a line's cost is its width however many rows it has, and
-- an unchanged revision at an unchanged size replays without asking.

local ctx = require("ctx")
local data = require("data")
local skin = require("skin")

local type Ctx = ctx.Ctx
local type P = {string:any}
local ref, act = ctx.ref, ctx.act

local M = {}

local function str(v: any): string
  return v is string and v or nil
end

-- Columns as Lua lists, kept by channel id, revision and name.
local record Held
  id: integer
  rev: integer
  cols: {string:{number}}
end
local held: {integer:Held} = {}
local held_n = 0

local function col(ch: kui.Channel, name: string): {number}
  if ch == nil or name == nil then return {} end
  local h = held[ch.id]
  if not h or h.rev ~= ch.rev then
    if not h then
      -- Channels come and go: past a few dozen, start again.
      held_n = held_n + 1
      if held_n > 64 then held, held_n = {}, 1 end
    end
    h = { id = ch.id, rev = ch.rev, cols = {} }
    held[ch.id] = h
  end
  local c = h.cols[name]
  if not c then
    local raw = ch:column(name)
    c = {}
    for i = 1, #raw do
      local v = raw[i]
      c[i] = v is number and v or (tonumber(v) or 0)
    end
    h.cols[name] = c
  end
  return c
end

local function nice(raw: number): number
  if raw <= 0 then return 1 end
  local p = 10 ^ math.floor(math.log(raw, 10))
  local steps: {number} = { 1, 2, 2.5, 5, 10 }
  for _, m in ipairs(steps) do
    if m * p >= raw then return m * p end
  end
  return 10 * p
end

local function short(v: number): string
  local a = math.abs(v)
  if a >= 1e9 then return string.format("%.3gG", v / 1e9) end
  if a >= 1e6 then return string.format("%.3gM", v / 1e6) end
  if a >= 1e4 then return string.format("%.3gk", v / 1e3) end
  if a > 0 and a < 1e-9 then return "0" end
  return string.format("%.4g", v)
end

-- A value with the host's unit after it: `12 ms`, `40%`.
local function with_unit(s: string, unit: string): string
  if not unit or unit == "" then return s end
  if unit:match("^[%%°]") then return s .. unit end
  return s .. " " .. unit
end

-- Steps a clock axis ticks at, in seconds: round minutes and hours.
local CLOCK_STEPS: {number} = { 1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 10800, 21600, 43200, 86400 }

-- The nice step after `step` (1, 2, 2.5, 5, 10 a decade), or before it.
local NICE: {number} = { 1, 2, 2.5, 5, 10 }
local function nicer(step: number, down: boolean): number
  local p = 10 ^ math.floor(math.log(step, 10) + 1e-9)
  local m = step / p
  if down then
    for i = #NICE, 1, -1 do
      if NICE[i] < m - 1e-6 then return NICE[i] * p end
    end
    return p / 2
  end
  for _, u in ipairs(NICE) do
    if u > m + 1e-6 then return u * p end
  end
  return 20 * p
end

-- The clock step after `step`, or before it.
local function clock_step(step: number, down: boolean): number
  if down then
    for i = #CLOCK_STEPS, 1, -1 do
      if CLOCK_STEPS[i] < step then return CLOCK_STEPS[i] end
    end
    return CLOCK_STEPS[1]
  end
  for _, st in ipairs(CLOCK_STEPS) do
    if st > step then return st end
  end
  return step * 2
end

-- A tick's number for ticks `step` apart: as many decimals as the step
-- has and no more — ticks half a unit apart read `12.5`, not `12` twice —
-- in k, M or G by the axis's largest value, `top`.
local function tick_number(v: number, step: number, top: number): string
  if math.abs(v) < step * 1e-6 then v = 0 end
  if step < 1e-9 or top >= 1e20 then return string.format("%.5g", v) end
  local scale, suffix = 1.0, ""
  local a = math.abs(top)
  if a >= 1e9 then scale, suffix = 1e9, "G"
  elseif a >= 1e6 then scale, suffix = 1e6, "M"
  elseif a >= 1e4 then scale, suffix = 1e3, "k" end
  -- A step far under the values (a window zoomed in on 35,702 ms) reads
  -- in whole digits: the suffix's three fewer places left every tick
  -- "36k".
  if step / scale < 0.01 then scale, suffix = 1.0, "" end
  local s = step / scale
  local d = 0
  while d < 9 do
    local x = s * 10 ^ d
    if math.abs(x - math.floor(x + 0.5)) < 1e-6 * math.max(1, x) then break end
    d = d + 1
  end
  return string.format("%." .. d .. "f", v / scale) .. suffix
end

-- Label widths in a chart's label face, kept by text under the settings
-- in force — replaced whole when the skin moves, so its face is part of
-- the key: a live axis asks for the same few labels on every tick.
local LABEL: kui.Props = { size = "$kitChartSize", family = "$kitData" }
local widths: {skin.Settings:{string:number}} = setmetatable({}, { __mode = "k" })
local widths_n: {skin.Settings:integer} = setmetatable({}, { __mode = "k" })

local function label_w(c: Ctx, s: string): number
  local memo = widths[c.s]
  if not memo or widths_n[c.s] > 512 then
    memo = {}
    widths[c.s], widths_n[c.s] = memo, 0
  end
  local w = memo[s]
  if not w then
    local m = c.env.measure_text(s, LABEL, nil)
    w = m and math.ceil(m.width) or #s * 6
    memo[s] = w
    widths_n[c.s] = widths_n[c.s] + 1
  end
  return w
end

-- The ticks `step` apart across [x0, x1] and each one's label, as `fmt`
-- says:
--   "number" — the value, with `unit`;
--   "ago"    — x counts back to now (`-15` … `0`): `15 min ago` … `now`;
--   "clock"  — x is Unix seconds: the local time, to the second when the
--              ticks are under a minute apart.
local function tick_labels(x0: number, x1: number, step: number, fmt: string, unit: string): {number}, {string}
  local at: {number} = {}
  local labels: {string} = {}
  local top = math.max(math.abs(x0), math.abs(x1))
  local v = math.ceil(x0 / step - 1e-9) * step
  while math.abs(v) < math.huge and v <= x1 + step * 1e-6 do
    local s: string
    if fmt == "clock" then
      s = os.date(step < 60 and "%H:%M:%S" or "%H:%M", math.floor(v + 0.5)) as string
    elseif fmt == "ago" then
      local back = math.abs(v)
      s = back < step * 1e-6 and "now" or (with_unit(tick_number(back, step, top), unit) .. " ago")
    else
      s = with_unit(tick_number(v, step, top), unit)
    end
    at[#at + 1], labels[#labels + 1] = v, s
    if v + step <= v then break end
    v = v + step
  end
  return at, labels
end

-- The least room between two x labels, and between two ticks, in px: a
-- tick is a place to read off, not a ruler's mark (thirty two-digit
-- labels across a wide plot fit, and cost a node and a line each).
local X_GAP = 12
local X_TICK = 50
local MIN_FINITE = -1.7976931348623157e308

-- Keep adjacent integer timestamps distinct. Only fall back to floating
-- subtraction if the signed result wrapped around.
local function distance(x: number, origin: number, halve?: boolean): number
  if halve then return x * 0.5 - origin * 0.5 end
  -- Ordinary ranges fit in either representation without rebasing.
  if x > -(2^52) and x < 2^52 and origin > -(2^52) and origin < 2^52 then return x - origin end
  -- An integral double would otherwise round a neighbouring i64 origin.
  x, origin = math.tointeger(x) or x, math.tointeger(origin) or origin
  -- A double just beyond the i64 range has no integer representation.
  -- Rebase near the limit on the same exact multiple as SeriesX.
  if origin is integer and not (x is integer) and math.abs(origin * 1.0) >= 2^52 then
    local base = origin & ~1023
    return (x - base) - (origin - base)
  elseif x is integer and not (origin is integer) and math.abs(x * 1.0) >= 2^52 then
    local base = x & ~1023
    return (x - base) - (origin - base)
  end
  local delta = x - origin
  if (origin > 0 and delta > x) or (origin < 0 and delta < x) then
    return x * 1.0 - origin
  end
  return delta
end

-- The ticks across [x0, x1] in a plot `w` wide as close together as their
-- labels allow — each label measured, and two neighbours' ticks at least
-- their half widths and a gap apart — with each label and its width. The
-- step was a guess (a tick every 90 px, each label 80 px wide), which
-- dropped or squeezed labels long before they would have touched.
local function x_ticks(c: Ctx, x0: number, x1: number, w: number, fmt: string, unit: string): {number}, {string}, {number}
  local span = distance(x1, x0)
  local clock = fmt == "clock"
  -- A first guess from the last label at a loose step, one step finer,
  -- so the search starts under the answer and climbs to it.
  local loose = span / math.max(2, math.floor(w / 90))
  local guess_step = clock and clock_step(loose, true) or nice(loose)
  local _, guess = tick_labels(x1 - guess_step, x1, guess_step, fmt, unit)
  local est = guess[#guess] and label_w(c, guess[#guess]) or 40
  -- Divide before multiplying. Even a valid i64 span can wrap when
  -- multiplied by the width of a single label.
  local raw = span / math.max(w, 1) * math.max(est + X_GAP, X_TICK)
  local step: number
  if clock then
    step = CLOCK_STEPS[#CLOCK_STEPS]
    for _, st in ipairs(CLOCK_STEPS) do
      if st >= raw then step = st; break end
    end
    step = clock_step(step, true)
  else
    step = nicer(nice(raw), true)
  end
  local at, labels: {number}, {string} = {}, {}
  local lw: {number} = {}
  for _ = 1, 24 do
    local px = step / span * w
    local fits = px >= X_TICK
    if fits then
      at, labels = tick_labels(x0, x1, step, fmt, unit)
      lw = {}
      for i, s in ipairs(labels) do
        lw[i] = label_w(c, s)
        if i > 1 and px < (lw[i - 1] + lw[i]) / 2 + X_GAP then fits = false; break end
      end
      if fits then break end
    end
    step = clock and clock_step(step, false) or nicer(step, false)
  end
  if #labels == 0 then at, labels = tick_labels(x0, x1, step, fmt, unit) end
  for i = #lw + 1, #labels do lw[i] = label_w(c, labels[i]) end
  return at, labels, lw
end

-- The points of ys[from..to] against xs scaled into w×h, at most two a
-- pixel: each pixel bucket's least and greatest, in order.
-- One loop, no closure, no call and no arithmetic on x a row: it runs on
-- every tick of a live chart, once per series, over every row in view.
-- A bucket is two px; a row is in the current one while its raw x is
-- under the bucket's raw right edge, and the bucket keeps the rows of its
-- least and greatest y, placed when it is left.
local function points(xs: {number}, ys: {number}, from: integer, to: integer, x0: number, x1: number,
                      y0: number, y1: number, w: number, h: number): {{number}}
  local out: {{number}} = {}
  if to < from then return out end
  local sx = w / math.max(x1 - x0, 1e-12)
  local sy = h / math.max(y1 - y0, 1e-12)
  -- A value's y on screen is base - v * sy.
  local base = h + y0 * sy
  local step = 2 / sx
  local n = 0
  local i = from
  while i <= to do
    -- A new bucket at row i: the one its x falls in.
    local x = xs[i]
    local edge = x0 + ((x - x0) // step + 1) * step
    local y = ys[i] or 0
    local lo, hi, lo_i, hi_i = y, y, i, i
    i = i + 1
    while i <= to do
      local xi = xs[i]
      if xi >= edge then break end
      local yi = ys[i] or 0
      if yi < lo then
        lo, lo_i = yi, i
      elseif yi > hi then
        hi, hi_i = yi, i
      end
      i = i + 1
    end
    -- The bucket left: its least and greatest, in x order.
    local a_i, a_y, b_i, b_y = lo_i, lo, hi_i, hi
    if lo_i > hi_i then a_i, a_y, b_i, b_y = hi_i, hi, lo_i, lo end
    n = n + 1
    out[n] = { (xs[a_i] - x0) * sx, base - a_y * sy }
    if b_i ~= a_i then
      n = n + 1
      out[n] = { (xs[b_i] - x0) * sx, base - b_y * sy }
    end
  end
  return out
end

-- One canvas, one fill per continuous run. The slide reveals a
-- sample to the left of the plot, so extend the canvas by that much
-- and place the samples back at their original positions. The plot
-- still clips both the stroke and the area during a glide.
local function area(plot: kui.Props, runs: {kui.SeriesRun}, w: number, foot: number, fill: kui.Color, opacity: number, slide: number, above: number)
  local layer = drawing(function(p: kui.Recorder)
    for _, pts in ipairs(runs) do
      p:area(pts, foot + above, fill, slide, above)
    end
  end)
  plot[#plot + 1] = canvas {
    width = w + slide, height = foot + above, float = { anchor = "parent", dx = -slide, dy = -above },
    layers = { layer }, opacity = opacity, role = "none",
  }
end

-- Padding and tick rounding must never turn finite samples into infinite
-- bounds. At a floating-point limit we can still expand the other end.
local function expanded(lo: number, hi: number, lower: number, upper: number): number, number
  if lower > -math.huge and hi - lower < math.huge then lo = math.min(lo, lower) end
  if upper < math.huge and upper - lo < math.huge then hi = math.max(hi, upper) end
  return lo, hi
end

local function nonempty_range(lo: number, hi: number): number, number
  if lo > hi then return 0, 1 end
  if lo == hi then
    local pad = math.max(1.0, math.abs(lo * 1.0) * 1e-15)
    return expanded(lo, hi, lo - pad, hi + pad)
  end
  return lo, hi
end

-- As in the native projection, opposite finite extremes can span more
-- than a double. Halve both sides of the ratio before subtracting.
local function fraction(v: number, lo: number, hi: number): number
  if hi - lo == math.huge then
    return (v * 0.5 - lo * 0.5) / (hi * 0.5 - lo * 0.5)
  end
  return (v - lo) / (hi - lo)
end

local function range_of(ys: {number}, from: integer, to: integer): number, number
  local lo, hi = math.huge, -math.huge
  for i = from, to do
    local y = ys[i]
    if y then
      if y < lo then lo = y end
      if y > hi then hi = y end
    end
  end
  return nonempty_range(lo, hi)
end

-- A chart's scale and readout between frames.
local record ChartState
  -- A sparkline's held range, tied to one channel column.
  spark_channel: integer
  spark_field: string
  spark_lo: number
  spark_hi: number
  -- The y glide (C149): the map from a value to y in the plot the lines
  -- are drawn through, `y = ga·v + gb`; the one on screen when the glide
  -- began; when it began; and the glide's count, which keys its box.
  ga: number
  gb: number
  ga0: number
  gb0: number
  t0: number
  ygen: integer
  -- When the current glide box opened, even if its scale jumped.
  glide_opened: number
  over: boolean
  row: integer
  key_row: integer
  -- The slide (a live window's): the newest x the last frame drew, how
  -- far x moved when a sample last landed and when, the pace samples come
  -- at (s), and the slide's count, which keys its keyframe cycle.
  x_last: number
  step_x: number
  t_landed: number
  every: number
  gen: integer
end

-- Keep derived native buffers out of saved state. Forgetting the chart
-- releases the key, and independently panned charts never share a cache.
local reductions: {ChartState:kui.SeriesCache} = setmetatable({}, { __mode = "k" })

function M.sparkline(c: Ctx, p: P): kui.Node
  local w, h = (p.width or 80) as number, (p.height or 18) as number
  local ch, field = p.data as kui.Channel, p.field as string
  local ys = col(ch, field)
  local n = #ys
  local box: kui.Props = { width = w, height = h, label = str(p.field), role = "image" }
  if n >= 2 then
    local st = ctx.state(c, function(): ChartState return {} end)
    local lo, hi = range_of(ys, 1, n)
    local span = hi - lo
    local held_lo, held_hi = st.spark_lo, st.spark_hi
    -- Leave room for new samples so a small change in the extremes does
    -- not move all the other points. Refit when values no longer fit or
    -- when they use less than half the range.
    if st.spark_channel == ch.id and st.spark_field == field and held_lo and held_hi
      and lo >= held_lo and hi <= held_hi and span >= (held_hi - held_lo) / 2 then
      lo, hi = held_lo, held_hi
    else
      local pad = span * 0.1
      lo, hi = expanded(lo, hi, lo - pad, hi + pad)
      st.spark_channel, st.spark_field = ch.id, field
      st.spark_lo, st.spark_hi = lo, hi
    end
    local idx: {number} = {}
    for i = 1, n do idx[i] = i end
    local color = (p.color as kui.Color) or ref(c, "accent")
    box[#box + 1] = line {
      points = points(idx, ys, 1, n, 1, n, lo, hi, w, h - 2),
      width = 1.5,
      color = color,
    }
    -- The readout, as the line chart's: a hover layer while the pointer
    -- is off; bands two px wide once it is on, each a sample's value as
    -- its hint, and a dot on the sample under the pointer.
    if p.readout ~= false then
      local layer: kui.Props = { key = "over", width = w, height = h, hoverable = true,
        float = { anchor = "parent" }, on_hover = act(c, "sparkline.over") }
      if st.over then
        -- Each band names the sample nearest its middle where the line
        -- draws it (sample i at (i - 1) / (n - 1) of the width), bands
        -- naming the same sample one band.
        local bands = math.max(1, math.floor(w / 2))
        local bw = w / bands
        local run_i, run_from = 0, 0
        local function flush(b: integer)
          if run_i > 0 then
            layer[#layer + 1] = column { key = "b" .. run_from, width = (b - run_from) * bw, height = h, hoverable = true,
              tooltip = with_unit(string.format("%.4g", ys[run_i]), str(p.unit)),
              on_hover = act(c, "sparkline.hover", { row = run_i }) }
          end
        end
        for b = 0, bands - 1 do
          local i = 1 + math.floor((b + 0.5) / bands * (n - 1) + 0.5)
          if i ~= run_i then
            flush(b)
            run_i, run_from = i, b
          end
        end
        flush(bands)
        local i = st.row
        if i and ys[i] then
          local px = (i - 1) / math.max(n - 1, 1) * w
          local py = (h - 2) - (ys[i] - lo) / math.max(hi - lo, 1e-12) * (h - 2)
          box[#box + 1] = column { float = { anchor = "parent", dx = px - 3, dy = py - 3 },
            width = 6, height = 6, radius = 3, bg = color, border = { w = 1, color = ref(c, "panel") } }
        end
      end
      box[#box + 1] = row(layer)
    end
  end
  return column(box)
end

-- A number a channel cell holds, nil for none.
local function num(v: any): number
  if v is number then return v end
  return tonumber(v)
end

-- First x >= t, or strictly > t for a closed window's upper edge.
-- The sorted x column never crosses into Lua whole.
local function lower_row(ch: kui.Channel, field: string, lo: integer, hi: integer, t: number, after?: boolean, origin?: number, halve?: boolean): integer
  while lo < hi do
    local mid = (lo + hi) // 2
    local x = num(ch:get(mid, field)) or 0
    if origin then x = distance(x, origin, halve) end
    if x < t or (after and x == t) then lo = mid + 1 else hi = mid end
  end
  return lo
end

-- How long a range takes to glide to the next, in ms.
local GLIDE_MS = 240

-- The fraction of the entering transform still on screen (cubic ease-out).
local function glide_remaining(now: number, start: number): number
  return (1 - math.min(1, math.max(0, (now - start) * 1000 / GLIDE_MS))) ^ 3
end

-- The y range's glide (C149). The lines are drawn for the new range at
-- once, in a box keyed by the glide that enters stretched and moved
-- (`scale_y` and `dy` about the plot's top) to where the range on screen
-- had them, and settles over GLIDE_MS out of a cubic — the core's
-- entrance, on the core's clock, so the frames between run no view (it
-- asked for a frame every frame and ran the view in each). The gridlines
-- and their labels are keyed by value and slide to their new places
-- beside it. The map from a value to y is `y = a·v + b`; the one on
-- screen mid-glide is the eased mix of where the glide began and where it
-- goes, and is where the next one begins. Under reduced motion, with no
-- frame clock (a host that never sets one: `now` stays 0), and for the
-- first range, it jumps.
--
-- Answers the glide box's key; while the glide runs, its entrance; and
-- how far down an area reaches so that its foot stays under the plot's
-- while the box is drawn shorter than the plot.
local function glide(c: Ctx, lo: number, hi: number, h: number): string, {string:number}, number
  local st = ctx.state(c, function(): ChartState return {} end)
  local now = c.env.now or 0
  local a, b = -h / (hi - lo), h + lo / (hi - lo) * h
  st.ygen = st.ygen or 0
  if not st.ga or now <= 0 or ctx.reduced(c) then
    st.ga, st.gb, st.ga0, st.gb0, st.t0 = a, b, a, b, -math.huge
    return "glide" .. st.ygen, nil, h
  end
  if a ~= st.ga or b ~= st.gb then
    local e = 1 - glide_remaining(now, st.t0)
    st.ga0, st.gb0 = st.ga0 + (st.ga - st.ga0) * e, st.gb0 + (st.gb - st.gb0) * e
    st.ga, st.gb, st.t0, st.ygen = a, b, now, st.ygen + 1
    st.glide_opened = now
    -- A range that grew or shrank past twice over jumps: the stroke is
    -- drawn through the stretch, and a line glided from a range a
    -- hundredth of the new one was a smeared band for the whole glide.
    local ratio = st.ga0 / st.ga
    -- Equal spans can still be billions of pixels apart. With no
    -- overlap there is nothing to glide through the plot, and extending
    -- the fill to the old baseline could exceed the drawing bounds.
    local offset = st.gb0 - ratio * st.gb
    if not (ratio >= 0.5 and ratio <= 2 and offset < h and offset + ratio * h > 0) then
      st.ga0, st.gb0, st.t0 = a, b, -math.huge
      return "glide" .. st.ygen, nil, h
    end
  end
  local key = "glide" .. st.ygen
  if (now - st.t0) * 1000 >= GLIDE_MS then return key, nil, h end
  -- From the box at rest (`y = a·v + b`) to where the glide began
  -- (`y = a0·v + b0`): stretched by a0 / a about the top, moved by the
  -- rest. Both ease to none together, so what is drawn between is the
  -- mix of the two maps.
  local sy = st.ga0 / st.ga
  local dy = st.gb0 - sy * st.gb
  local foot = h
  if sy > 0 then foot = math.max(h, (h - dy) / sy) end
  return key, { scale_y = sy, dy = dy }, foot
end

-- Search relative to the axis origin. Adding the pointer offset to
-- an absolute nanosecond timestamp would lose the low bits.
local function nearest_row(ch: kui.Channel, xf: string, lo: integer, hi: integer, origin: number, t: number, halve: boolean): integer
  local r = lower_row(ch, xf, lo, hi, t, false, origin, halve)
  if r >= hi then return hi - 1 end
  if r > lo then
    local before = distance(num(ch:get(r - 1, xf)) or origin, origin, halve)
    local after = distance(num(ch:get(r, xf)) or origin, origin, halve)
    if t - before < after - t then return r - 1 end
  end
  return r
end

-- The readout's text for row `at`: the x, then each series' value.
local function said_of(ch: kui.Channel, xf: string, at: integer, series: {P}, fmt: string, x_unit: string,
                       y_unit: string): string, {string}
  local xv = num(ch:get(at, xf)) or 0
  local title: string
  local integer_x = math.tointeger(xv)
  if fmt == "clock" then
    title = os.date("%H:%M:%S", math.floor(xv + 0.5)) as string
  elseif fmt == "ago" then
    title = math.abs(xv) < 1e-9 and "now" or (with_unit(string.format("%.4g", math.abs(xv)), x_unit) .. " ago")
  elseif integer_x then
    title = with_unit(tostring(integer_x), x_unit)
  else
    -- Enough places for a window zoomed in on a large x: "%.4g" read
    -- 35,702.2 as "3.57e+04".
    title = with_unit(string.format("%.10g", tonumber(string.format("%.4f", xv))), x_unit)
  end
  local said: {string} = { title }
  for _, s in ipairs(series) do
    local v = num(ch:get(at, s.field as string))
    if v and math.abs(v) < math.huge then
      said[#said + 1] = ((s.name or s.field) as string) .. " " .. with_unit(string.format("%.4g", v), y_unit)
    end
  end
  return title, said
end

local function series_color(k: integer, s: P): kui.Color
  return (s.color as kui.Color) or ("$kitSeries" .. ((k - 1) % 6 + 1))
end

function M.line_chart(c: Ctx, p: P): kui.Node
  local ch = p.data as kui.Channel
  local env = c.env
  local h = (p.height or 160) as number
  local series = (p.series or {}) as {P}
  local xf = p.x as string
  local n = ch and #ch or 0
  local r = env.layout_of("plot")
  local w = r and r.w or 400
  -- The x window: everything, or the last `window` of it, found by a
  -- binary search over the channel (rows [from, to), 0-based).
  local from, to = 0, n
  local x0 = n > 0 and (num(ch:get(0, xf)) or 0) or 0
  local x1 = n > 0 and (num(ch:get(n - 1, xf)) or 1) or 1
  if p.window and n > 0 then
    local duration = math.tointeger(p.window as number) or (p.window as number)
    -- Compare the sample's age with the requested window. Subtracting a
    -- fractional duration from a large epoch can round to an earlier row.
    from = lower_row(ch, xf, 0, n, -duration, false, x1)
    x1 = math.tointeger(x1) or x1
    x0 = x1 - duration
    -- Test precision at the left edge. It can still have fractional
    -- ticks when the last sample has crossed the integer-only boundary.
    if duration > 0 and x1 is integer and math.abs(x0 * 1.0) >= 2^52 then
      x0 = x1 - math.floor(duration)
    end
    -- Saturate at the leftmost representable coordinate on underflow.
    if duration > 0 and x0 > x1 then x0 = math.mininteger end
    x0 = math.max(x0, MIN_FINITE)
  end
  -- An explicit window uses the same visible rows for scale, keyboard
  -- and pointer. Interpolation can need a neighbour outside either edge.
  local drawn_to = to
  if (p.x_min ~= nil or p.x_max ~= nil) and n > 0 then
    x0 = (p.x_min or x0) as number
    x1 = (p.x_max or x1) as number
    if p.x_min ~= nil then from = lower_row(ch, xf, 0, n, x0) end
    to = lower_row(ch, xf, from, n, x1, true)
    drawn_to = to
    if to < n and (to == from or num(ch:get(to - 1, xf)) ~= x1) then drawn_to = to + 1 end
  end
  -- A host may send integral bounds as doubles. Keep the same exact
  -- origin for subtraction in hit testing as in the native projection.
  x0, x1 = math.tointeger(x0) or x0, math.tointeger(x1) or x1
  if x1 <= x0 then
    local pad = math.max(1, math.abs(x0 * 1.0) * 2.23e-16)
    if x0 + pad < math.huge then x1 = x0 + pad else x0, x1 = x0 - pad, x0 end
  end
  -- Match the native projection. If the difference overflows, work in
  -- half units for every offset, including binary searches and ticks.
  local span = distance(x1, x0)
  local halve = span == math.huge
  if halve then span = distance(x1, x0, true) end
  -- Use the endpoints when regular tick arithmetic would overflow or
  -- cannot resolve the spacing of integer timestamps.
  local exact_labels = halve or (x0 is integer and x1 is integer and
    span < math.max(math.abs(x0 * 1.0), math.abs(x1 * 1.0)) * 1e-14)
  local st = ctx.state(c, function(): ChartState return {} end)
  -- The glide (a live window's): drawn one sample behind and slid left
  -- between samples, so it scrolls rather than steps. A sample landing
  -- starts a slide of the plot's content from one sample's width right
  -- of its place to its place, over the time samples have been coming
  -- in — a keyframe cycle of the core's, keyed by the sample, so the
  -- frames between samples can replay unless a hover tracks the slide. The
  -- content the slide starts from is what the last one ended on: the
  -- window one sample back. Off under reduced motion, with no frame
  -- clock, and for a window that did not move (a paused feed, a fixed
  -- range). A plot scrolled out of view costs nothing: the core runs no
  -- frame for a cycle on a node it culled.
  local now = env.now or 0
  local slide, slide_ms = 0.0, 0.0
  if p.window and n > 1 and now > 0 then
    if st.x_last and x1 > st.x_last then
      local gap = now - (st.t_landed or now)
      if st.t_landed and gap > 0 and gap < 5 then
        st.every = st.every and st.every * 0.7 + gap * 0.3 or gap
      end
      st.step_x, st.t_landed, st.gen = distance(x1, st.x_last), now, (st.gen or 0) + 1
    elseif st.x_last and x1 < st.x_last then
      st.step_x, st.every, st.t_landed = nil, nil, nil
    end
    st.x_last = x1
    -- The projected lines keep one plot width of overscan. A larger
    -- jump has no overlapping window to slide from, so show it at once.
    if st.step_x and st.step_x <= span and st.every and not ctx.reduced(c) then
      slide = st.step_x / span * w
      -- A little under the measured pace: a sample early by a few ms
      -- would cut the slide short (a jump), where one late holds still.
      slide_ms = st.every * 1000 * 0.95
    else
      -- A sample shown immediately must stay put if the window widens
      -- or reduced motion turns off while the feed is paused.
      st.step_x = nil
    end
  else
    st.x_last, st.step_x, st.every, st.t_landed = nil, nil, nil, nil
  end
  -- What is drawn starts at a row left of everything the plot shows, so
  -- the line and its area both cross the plot's left edge and its clip
  -- cuts them there together (ADR 0074): the row before the window's
  -- first, and while it slides the row before the first one a sample
  -- further back, which the slide uncovers. It started at the first row
  -- at or past the edge, found by comparing floats: x accumulated by 0.1
  -- puts the row meant to sit on the edge a hair before it, so the search
  -- landed a row late, the slide uncovered a sample's width of nothing at
  -- the left, and the end of the line — its round cap past its area's
  -- end — showed there: the area went before the line, and jumped back
  -- with each sample.
  local drawn_from = math.max(0, from - 1)
  local slide_origin = x0
  if slide > 0 then
    slide_origin = math.max(distance(x0, st.step_x), MIN_FINITE)
    drawn_from = math.max(0, lower_row(ch, xf, 0, n, slide_origin) - 1)
  end
  -- The y range excludes the extra rows used to draw across the clip.
  -- Reuse the aligned interior for both the range and the projected lines.
  local buckets = reductions[st]
  if not buckets then
    buckets = series_cache()
    reductions[st] = buckets
  end
  -- Zoomed between two samples, there is a line to show but no sample
  -- to select. Use its two endpoints for a fallback scale in this case.
  local between = from == to and from > 0 and to < n
  local has_lines = (to > from or between) and #series > 0
  local lo, hi = math.huge, -math.huge
  if has_lines then
    local fields: {string} = {}
    for k, s in ipairs(series) do fields[k] = s.field as string end
    local a, b = buckets:update(ch, { x = xf, fields = fields,
      from = between and from - 1 or from, to = between and to + 1 or to,
      drawn_from = drawn_from, drawn_to = drawn_to, width = w })
    if a == a then lo, hi = a, b end
  end
  lo, hi = nonempty_range(lo, hi)
  if lo > 0 and lo < (hi - lo) then lo = 0 end
  -- Four steps, fewer in a short plot: a label a step under the top one
  -- in a lane 52 px tall was drawn over it.
  -- A step below one unit in the last place cannot advance a tick.
  local count = math.max(1, math.min(4, math.floor(h / 24)))
  local raw = (hi - lo) / count
  if raw == math.huge then raw = hi / math.max(2, count) - lo / math.max(2, count) end
  local step = nice(math.max(raw, math.max(math.abs(lo), math.abs(hi)) * 2.23e-16))
  if step == math.huge or step == 0 then step = math.max(math.abs(lo), math.abs(hi)) end
  -- At adjacent representable values the divisions can round to
  -- the same integer. Tick rounding must never shrink the data range.
  lo, hi = expanded(lo, hi, math.floor(lo / step) * step, math.ceil(hi / step) * step)
  -- A pixel of the range, which the lines keep clear of the plot's edges.
  local inset_v = (hi - lo) / math.max(h - 2, 1)
  local line_lo, line_hi = expanded(lo, hi, lo - inset_v, hi + inset_v)
  local y_unit = str(p.y_unit)
  local faint, rule = ref(c, "faint"), ref(c, "rule")
  -- The gutter is as wide as the widest label of the range.
  local gutter = 0.0
  -- What is drawn glides to the new range rather than jumping to it: the
  -- box the lines are in, carried by the core (C149).
  local glide_key, glide_from, foot = glide(c, lo, hi, h)
  -- At the start of a shrinking range the old peak can still be
  -- visible above the new top. Include that part in the fill's clip.
  local above = glide_from and math.max(0, glide_from.dy / glide_from.scale_y) or 0

  -- Its laid-out rect is kept for `layout_of` because it declares
  -- `on_layout`, and a width that moves is an event that redraws it.
  -- It clips: everything drawn in it — the grid, the gliding box with the
  -- sliding one in it and the lines and their areas in that, the ticks,
  -- the hover layer, the crosshair and its dots — is cut at its edges. A
  -- line the y glide has not caught up with yet (it lags the data by up
  -- to 240 ms) is cut at the top or the foot rather than drawn over the
  -- card's head and the window's bar; the sample a slide uncovers at the
  -- left edge comes in from under it, not from the y labels' gutter.
  local plot: kui.Props = { key = "plot", width = "grow", height = h, clip = true,
    on_layout = act(c, "line_chart.layout") }
  -- What slides: the lines, their areas and the x ticks, in a box over the
  -- plot keyed by the sample that started the slide, so each sample
  -- starts its own cycle; still, a plain box. A float anchored to the
  -- plot, so the plot's clip holds it (ADR 0074) — moved by its keyframes
  -- or not. It reaches a sample past the window's left edge while it
  -- slides, and that sample is drawn left of the plot and cut there.
  local function sliding(key: string): kui.Props
    local t: kui.Props = { width = w, height = h, float = { anchor = "parent" } }
    if slide > 0 then
      t.key = key .. st.gen
      t.keyframes = { { at = 0, dx = slide }, { at = 1, dx = 0 } }
      t.transition, t.easing, t.iterations = slide_ms, "linear", 1
    else
      t.key = key
    end
    return t
  end
  local moving = sliding("slide")
  -- A y-only revision opens a new glide box, so the slide inside it
  -- gets a new key too. Start that cycle at the sample's original time
  -- to keep the strokes in phase with the ticks and the pointer.
  if slide > 0 and st.glide_opened and st.glide_opened > st.t_landed then
    moving.delay = -math.min(slide_ms, (st.glide_opened - st.t_landed) * 1000)
  end
  -- The ticks and the keyboard's crosshair slide with the lines but do
  -- not glide with them: a box of their own, sliding in step.
  local marks = sliding("marks")
  -- The box that glides (C149): the sliding one in it, stretched and
  -- moved about the plot's top while a glide runs.
  local gliding: kui.Props = { key = glide_key, width = w, height = h, float = { anchor = "parent" },
    pivot_y = 0 }
  if glide_from then
    gliding.transition, gliding.enter = GLIDE_MS, glide_from
  end
  -- Grid lines and their labels: at the step's multiples in view,
  -- right-aligned against the plot.
  local ys: {number} = {}
  local ylabels: {string} = {}
  do
    local top = math.max(math.abs(lo), math.abs(hi))
    local v = math.ceil(lo / step - 1e-9) * step
    while math.abs(v) < math.huge and v <= hi + step * 1e-6 do
      local s = with_unit(tick_number(v, step, top), y_unit)
      ys[#ys + 1], ylabels[#ylabels + 1] = v, s
      gutter = math.max(gutter, label_w(c, s))
      if v + step <= v then break end
      v = v + step
    end
  end
  -- A gutter the host holds lines the plot up with what is over it.
  gutter = p.gutter ~= nil and p.gutter as number or (math.ceil(gutter) + 2)
  local labels: kui.Props = { key = "gutter", width = gutter, height = h, transition = 160, when = { ctx.still() } }
  -- Each line and label keyed by its value, so a reframe slides the ones
  -- both ranges have to their new places beside the gliding lines, and
  -- fades the others in and out (C149).
  local fade: {string:number} = glide_from and { opacity = 0 } or nil
  for i, v in ipairs(ys) do
    local y = h - fraction(v, lo, hi) * h
    local vk = string.format(step < math.abs(v) * 1e-11 and "%.17g" or "%.12g", v)
    -- A box of no size at the line's height, the line in its space: a
    -- width that eased would ease every resize too.
    plot[#plot + 1] = column { key = "g" .. vk, float = { anchor = "parent", dy = y },
      slide = true, transition = GLIDE_MS, enter = fade, exit = { opacity = 0 }, when = { ctx.still() },
      line { from = { 0, 0 }, to = { w, 0 }, width = 1, color = rule } }
    labels[#labels + 1] = row {
      key = "l" .. vk,
      float = { anchor = "parent", dx = 0, dy = math.max(0, math.min(h - 12, y - 6)) },
      width = "grow", main_align = "end",
      slide = true, transition = GLIDE_MS, enter = fade, exit = { opacity = 0 }, when = { ctx.still() },
      ctx.data(c, ylabels[i], { size = "$kitChartSize", color = ref(c, "faint") }),
    }
  end
  -- The x axis: ticks at round steps as close as their labels allow, each
  -- label as wide as it measures, the end ones kept inside the plot. An
  -- end label that would touch its neighbour gives way to it, unless its
  -- tick is the plot's edge (`now`): then the neighbour does. Sliding,
  -- the ticks reach back a sample too and slide with the line, cut by
  -- the axis' edges rather than kept inside them.
  local fmt = str(p.x_format) or "number"
  local tick_at, tick_label, tick_w: {number}, {string}, {number}
  if exact_labels then
    tick_at = { x0, x1 }
    tick_label = { with_unit(tostring(x0), str(p.x_unit)), with_unit(tostring(x1), str(p.x_unit)) }
    tick_w = { label_w(c, tick_label[1]), label_w(c, tick_label[2]) }
  else
    tick_at, tick_label, tick_w = x_ticks(c, x0, x1, w, fmt, str(p.x_unit))
  end
  if slide > 0 and #tick_at >= 2 and not exact_labels then
    tick_at, tick_label = tick_labels(slide_origin, x1, tick_at[2] - tick_at[1], fmt, str(p.x_unit))
    tick_w = {}
    for i, s in ipairs(tick_label) do tick_w[i] = label_w(c, s) end
  end
  local axis: kui.Props = { width = "grow", height = 14, clip = slide > 0 }
  local axis_moving = sliding("axis")
  -- The marks share a parent with the keyboard crosshair. Keep just the
  -- ticks and the rows below them, leaving the crosshair free to move.
  local ticks: P = { at = tick_at, x0 = x0, x1 = x1, w = w, color = faint }
  marks[1] = memo("ticks", { ticks = ticks, h = h }, function(): kui.Props
    local lines: kui.Props = {}
    for i, tx in ipairs(tick_at) do
      local px = distance(tx, x0, halve) / span * w
      lines[i] = line { from = { px, h - 4 }, to = { px, h }, width = 1, color = faint }
    end
    return lines
  end)
  axis_moving[1] = memo("labels", { ticks = ticks, labels = tick_label, widths = tick_w,
    sliding = slide > 0 }, function(): kui.Props
    local rows: kui.Props = {}
    local placed: {number} = {}
    local shown: {boolean} = {}
    for i, tx in ipairs(tick_at) do
      local px = distance(tx, x0, halve) / span * w
      placed[i] = slide > 0 and px - tick_w[i] / 2 or math.max(0, math.min(w - tick_w[i], px - tick_w[i] / 2))
      shown[i] = true
    end
    local nt = #tick_at
    local function touch(a: integer, b: integer): boolean
      return placed[a] + tick_w[a] + 4 > placed[b]
    end
    if slide == 0 and nt >= 2 and touch(1, 2) then
      local edge = distance(tick_at[1], x0, halve) / span * w < 1
      if edge and nt > 2 then shown[2] = false else shown[1] = false end
    end
    if slide == 0 and nt >= 3 and shown[nt - 1] and touch(nt - 1, nt) then
      local edge = distance(x1, tick_at[nt], halve) / span * w < 1
      if edge then shown[nt - 1] = false else shown[nt] = false end
    end
    for i = 1, nt do
      if shown[i] then
        rows[#rows + 1] = row { key = "x" .. i, width = tick_w[i],
          float = { anchor = "parent", dx = placed[i], dy = 0 },
          text(tick_label[i], { size = "$kitChartSize", family = "$kitData", color = faint, max_lines = 1 }) }
      end
    end
    return rows
  end)
  axis[#axis + 1] = column(axis_moving)
  -- Reuse the native strokes and fill while the pointer moves. The slide
  -- and glide are parents, so their clocks and the readout stay live.
  -- Only the channel identity and revision cross the memo boundary, never
  -- the samples. Token lookups are tracked by the core.
  moving[1] = memo("series", {
    id = ch and ch.id, rev = ch and ch.rev, x = xf, series = series, area = p.area == true,
    first = drawn_from, last = drawn_to, x0 = x0, x1 = x1, lo = lo, hi = hi,
    w = w, h = h, foot = foot, slide = slide, above = above,
  }, function(): kui.Props
    local shapes: kui.Props = {}
    -- A floated canvas opens a layer. Keep the strokes above it, moving
    -- with the very same slide, even when a series has gaps.
    local strokes: kui.Props = shapes
    if p.area == true then strokes = { width = w, height = h, float = { anchor = "parent" } } end
    if not has_lines or drawn_to - drawn_from < 2 then return shapes end
    -- Changing the axes only reprojects the prepared samples.
    local axes: kui.SeriesAxes = { x_min = x0, x_max = x1, height = h,
      y_min = line_lo, y_max = line_hi }
    for k, s in ipairs(series) do
      local color = series_color(k, s)
      local runs = buckets:runs(k, axes)
      if k == 1 and p.area == true and #runs > 0 then
        -- The series' colour faded: a skin's own as its area token, a
        -- host's integer with the alpha folded in, anything else (a token
        -- of the host's) at an opacity.
        local fill: kui.Color = "$kitArea1"
        local opacity: number = nil
        local own = s.color
        if own is integer then
          fill = skin.faded(own, skin.AREA_ALPHA)
        elseif own then
          fill, opacity = color, skin.AREA_ALPHA
        end
        area(shapes, runs, w, foot, fill, opacity, slide, above)
      end
      for _, pts in ipairs(runs) do
        strokes[#strokes + 1] = line { points = pts, width = 1.5, color = color }
      end
    end
    if p.area == true then shapes[#shapes + 1] = column(strokes) end
    return shapes
  end)
  local legend: kui.Props = { gap = 12, cross_align = "center" }
  for k, s in ipairs(series) do
    local color = series_color(k, s)
    legend[#legend + 1] = row { gap = 4, cross_align = "center",
      column { width = 10, height = 2, bg = color },
      ctx.muted(c, (s.name or s.field) as string) }
  end
  -- The readout: one hover layer over the plot. While the pointer is over
  -- it the view reads where (`pointer_in`, C119) on every frame it is
  -- drawn — a pointer move is a frame — and the crosshair stands at the
  -- pointer's x, the readout naming the sample under it as the data
  -- slides past: a still pointer keeps its crosshair still. The sample
  -- is found where the slide has the line at this frame. The 3 px bands
  -- that named rows did this by hovering, and a band that kept its key
  -- while the window slid kept its old row: the crosshair travelled with
  -- the data under a still pointer.
  local readout = p.readout ~= false
  local focusable = p.focusable == true
  local px_at: number = nil
  local track_motion = false
  if (readout or p.on_hover) and to > from then
    local layer: kui.Props = { key = "over", width = "grow", height = h, hoverable = true,
      float = { anchor = "parent" }, on_hover = act(c, "line_chart.over") }
    if st.over then
      local off = 0.0
      if slide > 0 then
        off = slide * (1 - math.min(1, math.max(0, (now - st.t_landed) * 1000 / slide_ms)))
      end
      local first = off > 0 and drawn_from or from
      local at = env.pointer_in("over")
      if at and at.x >= 0 and at.x < at.w and at.y >= 0 and at.y < at.h then
        -- Keyframes move the strokes during replay. The stationary
        -- readout and callback bands need the current offset until the
        -- final sample settles, even if no more pointer events arrive.
        track_motion = off > 0
        px_at = at.x
        st.row = nearest_row(ch, xf, first, to, x0, (at.x - off) / w * span, halve)
      end
      if p.on_hover then
        -- A host that hears the row: bands three px wide, each naming the
        -- row at its middle and keyed by it, so a band that comes to name
        -- another row under a still pointer is a new node there, entered.
        -- Pointer movement changes the readout above, not these targets.
        -- Sliding, panning and publishing a revision each remap the bands.
        layer[1] = memo("hover_bands", {
          id = ch.id, rev = ch.rev, x = xf, first = first, last = to,
          x0 = x0, x1 = x1, w = w, h = h, offset = off, inst = c.inst,
        }, function(): kui.Props
          local targets: kui.Props = {}
          local bands = math.max(1, math.floor(w / 3))
          local bw = w / bands
          local lo_row, run_row, run_from = first, -1, 0
          local function flush(b: integer)
            if run_row >= 0 then
              targets[#targets + 1] = column { key = "b" .. run_row, width = (b - run_from) * bw, height = h,
                hoverable = true, float = { anchor = "parent", dx = run_from * bw },
                on_hover = act(c, "line_chart.hover", { row = run_row }) }
            end
          end
          for b = 0, bands - 1 do
            local row = nearest_row(ch, xf, lo_row, to, x0, ((b + 0.5) * bw - off) / w * span, halve)
            lo_row = row
            if row ~= run_row then
              flush(b)
              run_row, run_from = row, b
            end
          end
          flush(bands)
          return targets
        end)
      end
    end
    plot[#plot + 1] = row(layer)
  end
  if focusable and to > from then
    -- A Tab stop that is a slider over the samples (2026-10-26): the
    -- arrows step the readout a sample, PageUp / PageDown ten, Home and
    -- End to the ends, and a reader hears the readout as its value. A
    -- slider is no key sink, so every other key — a chord the app binds,
    -- Tab — goes on as from any control.
    local at = st.key_row or (to - 1)
    if at < from then at = from end
    if at > to - 1 then at = to - 1 end
    if st.key_row then st.key_row = at end
    local _, said = said_of(ch, xf, at, series, fmt, str(p.x_unit), y_unit)
    plot.role = "slider"
    plot.label = "line chart"
    plot.value_min, plot.value_max, plot.value_step, plot.value_now = from, to - 1, 1, at
    plot.value_text = table.concat(said, ", ")
    plot.on_change = act(c, "line_chart.step")
    plot.on_focus = act(c, "line_chart.focus")
  end
  local pointer_row = (st.over and px_at) and st.row or nil
  local at_row = pointer_row or (focusable and to > from and st.key_row or nil)
  -- The readout box beside the plot rather than in it: a slider is one
  -- row to a screen reader, its children not read, and the box is a
  -- live region.
  local said_box: kui.Node = nil
  if readout and at_row and at_row >= drawn_from and at_row < to then
    local xv = num(ch:get(at_row, xf)) or x0
    -- The crosshair: at the pointer's x, still while the pointer is; at
    -- the keyboard's sample, sliding with it.
    local px = px_at or distance(xv, x0, halve) / span * w
    local layer = px_at and plot or marks
    layer[#layer + 1] = line { from = { px, 0 }, to = { px, h }, width = 1, color = faint }
    local title, said = said_of(ch, xf, at_row, series, fmt, str(p.x_unit), y_unit)
    local box: kui.Props = { key = "readout", gap = 2, pad = { x = 8, y = 6 }, radius = "$kitRadius",
      bg = ref(c, "raised"), border = { w = "$kitHair", color = ref(c, "ink") },
      live = "polite", min_width = "fit",
      ctx.data(c, title, { size = "$kitSizeLabel", color = ref(c, "muted"), max_lines = 1 }) }
    -- Raised over the plot as a float is: the skin's shadow under it.
    ctx.shadow(c, box)
    -- Its width, near enough to say which side it fits on: the labels'
    -- (measured at the axis' size, so scaled up a little) and the swatch,
    -- the gaps and the padding around them.
    local box_w = label_w(c, title)
    local pys: {number} = {}
    -- Only the dot centres follow the line's vertical transform. Keep
    -- the dots round and the readout box outside the stretched layer.
    local sy, dy = 1.0, 0.0
    if glide_from then
      local remaining = glide_remaining(now, st.t0)
      sy, dy = 1 + (glide_from.scale_y - 1) * remaining, glide_from.dy * remaining
      track_motion = true
    end
    for k, s in ipairs(series) do
      local v = num(ch:get(at_row, s.field as string))
      local color = series_color(k, s)
      if v and math.abs(v) < math.huge then
        local py = (h - fraction(v, line_lo, line_hi) * h) * sy + dy
        pys[#pys + 1] = py
        layer[#layer + 1] = column { float = { anchor = "parent", dx = px - 3.5, dy = py - 3.5 },
          width = 7, height = 7, radius = 3.5, bg = color, border = { w = 1, color = ref(c, "panel") } }
        local value = with_unit(string.format("%.4g", v), y_unit)
        local name = (s.name or s.field) as string
        box_w = math.max(box_w, label_w(c, name) + label_w(c, value) + 32)
        box[#box + 1] = row { gap = 6, cross_align = "center",
          column { width = 8, height = 3, bg = color },
          ctx.text(c, name, { size = "$kitSizeLabel", max_lines = 1 }),
          ctx.grow(),
          ctx.data(c, value, { size = "$kitSizeLabel", bold = true, max_lines = 1 }) }
      end
    end
    box.label = table.concat(said, ", ")
    -- Beside the crosshair, right of it unless it would not fit there
    -- (then left), and at the top, the middle or the bottom of the plot,
    -- whichever is furthest from the samples it names, so it keeps off
    -- the lines it reads out.
    box_w = box_w * 1.25 + 16
    local box_h = 12 + 17 * (1 + #pys)
    local right = px + 8 + box_w <= w or px - 8 - box_w < 0
    -- Its left edge, kept inside the plot while the plot is wide enough
    -- for it: a sibling of the plot, it is not cut by the plot's clip,
    -- and it reads whole where the plot is.
    local x = right and px + 8 or px - 8 - box_w
    x = math.max(0, math.min(x, w - box_w))
    local dy, best = 4.0, -1.0
    for _, top in ipairs({ 4.0, (h - box_h) / 2, h - 4 - box_h }) do
      local clear = math.huge
      for _, y in ipairs(pys) do
        clear = math.min(clear, y < top and top - y or (y > top + box_h and y - top - box_h or 0.0))
      end
      if clear > best + 0.5 then dy, best = top, clear end
    end
    -- Beside the plot rather than in it, it is not cut by the plot's clip:
    -- held by the scroller the chart is in, as the plot is.
    box.float = { anchor = "parent", dx = x, dy = math.max(4, math.min(dy, h - 4 - box_h)) }
    said_box = column(box)
  end
  if track_motion then env.request_frame_for("line_chart.readout") end
  -- The gliding box with the sliding one in it, then the ticks, under the
  -- hover layer and the readout, over the grid.
  gliding[1] = column(moving)
  table.insert(plot, #ys + 1, column(gliding))
  table.insert(plot, #ys + 2, column(marks))
  return column {
    width = "grow",
    gap = 4,
    role = focusable and "group" or "image",
    label = "line chart",
    row(legend),
    -- The plot's floats and the readout in tree order (ADR 0053): floats
    -- stack in the order they opened by default, and each sample's slide
    -- opens a box of its own, which went over the readout box opened
    -- before it — the lines showed through the readout as if it were
    -- clear.
    row { width = "grow", gap = 6, column(labels),
      column { width = "grow", height = h, floats_in_order = true, column(plot), said_box } },
    -- The axis under the plot alone: a spacer as wide as the gutter and
    -- the gap, easing with it.
    row { width = "grow", gap = 6,
      column { key = "under", width = gutter, transition = 160, when = { ctx.still() } }, row(axis) },
  }
end

-- Bars standing on a baseline, `values[i]` against `top`, each labelled.
-- With `shown`, each bar carries its value over it.
local function bars(c: Ctx, h: number, values: {number}, names: {string}, kit: string, top: number, ph: number,
                    shown: boolean, unit: string): kui.Node
  if not top then
    top = 0.0
    for _, v in ipairs(values) do if v > top then top = v end end
  end
  if top <= 0 then top = 1 end
  -- Bars a host selects in are one Tab stop, a list of them (ADR 0007):
  -- the arrows walk the bars, Enter or Space picks one, and the bar the
  -- keyboard is on looks as the pointer's does — the hover colour and its
  -- tooltip. Each bar was a stop of its own, ringed apart from the look a
  -- bar under the pointer has.
  local plot: kui.Props = { width = "grow", height = h, gap = 2, cross_align = "end",
    role = kit and "list" or nil, label = kit and "bars" or nil }
  for i, v in ipairs(values) do
    local said = with_unit(short(v), unit)
    local t: kui.Props = {
      key = "b" .. i,
      width = "grow",
      height = math.max(1, v / top * (ph or h)),
      bg = ref(c, "accent"),
      hover_bg = ref(c, "ink"),
      label = (names[i] or "") .. ": " .. said,
      tooltip = (names[i] or "") .. ": " .. said,
    }
    if kit then
      t.role = "listItem"
      t.focusable = true
      t.on_click = act(c, kit, { row = i - 1 })
      t.cursor = "pointer"
      t.focus_bg = ref(c, "ink")
    end
    if shown then
      plot[#plot + 1] = column { key = "c" .. i, width = "grow", min_width = 0, gap = 2, cross_align = "center",
        ctx.data(c, said, { size = "$kitChartSize", color = ref(c, "muted"), max_lines = 1 }),
        column(t) }
    else
      plot[#plot + 1] = column(t)
    end
  end
  return row(plot)
end

-- Bars lying along rows, for labels too long to stand under a bar: the
-- label, the bar, its value; the longest bar takes the room.
local function lying(c: Ctx, values: {number}, names: {string}, kit: string, unit: string, label_w: number): kui.Node
  local top = 0.0
  for _, v in ipairs(values) do if v > top then top = v end end
  if top <= 0 then top = 1 end
  local t: kui.Props = { width = "grow", gap = 4 }
  for i, v in ipairs(values) do
    local said = with_unit(short(v), unit)
    local bar: kui.Props = {
      key = "bar", width = { pct = math.max(0.5, v / top * 100) }, height = 12, bg = ref(c, "accent"),
      hover_bg = ref(c, "ink"),
    }
    local r: kui.Props = {
      key = "b" .. i, width = "grow", height = 18, gap = 8, cross_align = "center",
      label = (names[i] or "") .. ": " .. said, tooltip = (names[i] or "") .. ": " .. said,
      row { width = label_w, min_width = 0, ctx.text(c, names[i] or "", { size = "$kitSizeLabel", max_lines = 1, ellipsis = true }) },
      row { width = "grow", min_width = 0, cross_align = "center", gap = 6, row(bar),
        ctx.data(c, said, { size = "$kitChartSize", color = ref(c, "muted"), max_lines = 1 }) },
    }
    if kit then r.on_click = act(c, kit, { row = i - 1 }); r.cursor = "pointer"; r.hover_bg = ref(c, "hover") end
    t[#t + 1] = row(r)
  end
  return column(t)
end

function M.bar_chart(c: Ctx, p: P): kui.Node
  local ch = p.data as kui.Channel
  local n = ch and #ch or 0
  local values = col(ch, p.value as string)
  local names: {string} = {}
  for i = 0, n - 1 do names[i + 1] = data.cell_text(ch:get(i, p.label as string)) end
  local unit = str(p.unit)
  if p.horizontal == true then
    return column { width = "grow", role = "group", label = "bar chart",
      lying(c, values, names, p.on_select ~= nil and "bar_chart.select" or nil, unit, (p.label_width or 120) as number) }
  end
  local h = (p.height or 160) as number
  -- A value axis: round steps from 0 to past the tallest bar, ruled
  -- across the plot faintly, the bars standing on the ink baseline.
  local top = 0.0
  for _, v in ipairs(values) do if v > top then top = v end end
  local step = nice(math.max(top, 1e-9) / 4)
  local top_tick = math.max(step, math.ceil(top / step - 1e-9) * step)
  local plot_h = h - 16
  -- The value labels' column as wide as the widest of them: a fixed 52 px
  -- for a unit left a gap between "6%" and the first bar wider than a bar.
  local labels: {string} = {}
  local label_w = 0.0
  do
    local v = 0.0
    while v <= top_tick + step / 2 do
      local s = with_unit(short(v), unit)
      labels[#labels + 1] = s
      local m = c.env.measure_text(s, { size = "$kitChartSize", family = "$kitData" } as kui.Props, nil)
      if m and m.width > label_w then label_w = m.width end
      v = v + step
    end
  end
  local scale_w = math.ceil(label_w) + 2
  local scale: kui.Props = { width = scale_w, height = h }
  -- The rules as lines in the plot's own box, drawn before the bars and
  -- so under them (a float would be a layer over them), clipped to the box.
  local plot: kui.Props = { width = "grow", height = h }
  local v = 0.0
  local k = 0
  while v <= top_tick + step / 2 do
    local y = h - v / top_tick * plot_h
    k = k + 1
    scale[#scale + 1] = row {
      float = { anchor = "parent", dx = 0, dy = math.max(0, math.min(h - 12, y - 6)) },
      width = scale_w, main_align = "end",
      ctx.data(c, labels[k], { size = "$kitChartSize", color = ref(c, "faint") }),
    }
    if v > 0 then
      plot[#plot + 1] = line { from = { 0, y }, to = { 8192, y }, width = 1, color = ref(c, "rule") }
    end
    v = v + step
  end
  -- Names under their bars, two lines before an ellipsis: a hyphenated
  -- name breaks at its hyphen rather than being cut to its first word.
  local axis: kui.Props = { width = "grow", gap = 2, cross_align = "start" }
  for i = 1, n do
    axis[#axis + 1] = row { width = "grow", min_width = 0, main_align = "center",
      ctx.muted(c, names[i], { size = "$kitChartSize", max_lines = 2, ellipsis = true, wrap = "word" }) }
  end
  local picks = p.on_select ~= nil and "bar_chart.select" or nil
  plot[#plot + 1] = bars(c, h, values, names, picks, top_tick, plot_h, p.values ~= false, unit)
  return column {
    width = "grow", gap = 4, role = "group", label = "bar chart",
    row { width = "grow", gap = 6, column(scale), column { width = "grow", gap = 0, column(plot), ctx.rule(c, "ink", "$kitHair") } },
    row { width = "grow", pad = { l = scale_w + 6 }, row(axis) },
  }
end

local record Binned
  key: string
  counts: {number}
  names: {string}
  lo: number
  hi: number
end
local binned: {integer:Binned} = {}

function M.histogram(c: Ctx, p: P): kui.Node
  local ch = p.data as kui.Channel
  local nbins = math.max(1, math.floor((p.bins or 24) as number))
  local key = ch and string.format("%d/%d/%s/%d", ch.id, ch.rev, p.field as string, nbins) or ""
  local b = binned[c.inst]
  if not b or b.key ~= key then
    local vs = col(ch, p.field as string)
    local lo, hi = range_of(vs, 1, #vs)
    local counts: {number} = {}
    for i = 1, nbins do counts[i] = 0 end
    local width = (hi - lo) / nbins
    for _, v in ipairs(vs) do
      local k = math.min(nbins, math.floor((v - lo) / width) + 1)
      counts[k] = counts[k] + 1
    end
    local names: {string} = {}
    for i = 1, nbins do
      names[i] = short(lo + (i - 1) * width) .. "–" .. short(lo + i * width)
    end
    b = { key = key, counts = counts, names = names, lo = lo, hi = hi }
    binned[c.inst] = b
  end
  return column {
    width = "grow", gap = 4, role = "group", label = "histogram of " .. tostring(p.field),
    bars(c, (p.height or 120) as number, b.counts, b.names, nil, nil, nil, false, nil),
    ctx.rule(c, "ink", "$kitHair"),
    row { width = "grow",
      ctx.data(c, short(b.lo), { size = "$kitChartSize", color = ref(c, "faint") }),
      ctx.grow(),
      ctx.data(c, short(b.hi), { size = "$kitChartSize", color = ref(c, "faint") }) },
  }
end

function M.event(m: P, kit: string): any
  local st = ctx.peek(m.inst as integer) as ChartState
  if kit == "line_chart.over" or kit == "sparkline.over" then
    local hv = m.hover as P
    if st and hv then
      st.over = hv.phase == "enter"
      if not st.over then st.row = nil end
    end
  elseif kit == "line_chart.hover" or kit == "sparkline.hover" then
    -- Hover events go to the topmost node alone: the layer is left as a
    -- band is entered, and a band left as the next one is entered, the
    -- leave first — so whichever came last says whether it is over.
    local hv = m.hover as P
    if hv and st then st.over = hv.phase == "enter" end
    if hv and hv.phase == "enter" then
      if kit == "sparkline.hover" then
        if st then st.row = m.row as integer end
      else
        return emit("on_hover", { row = m.row })
      end
    end
  elseif kit == "line_chart.focus" then
    local f = m.focus as P
    if st and f and f.phase == "out" then st.key_row = nil end
  elseif kit == "line_chart.step" then
    -- The slider's step: an arrow, a page, Home or End, a press.
    local ch = m.change as P
    if st and ch and ch.value then st.key_row = math.floor(ch.value as number + 0.5) end
  elseif kit == "bar_chart.select" then
    return emit("on_select", { row = m.row })
  end
  return nil
end

return M

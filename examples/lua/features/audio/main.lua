-- kui run examples/lua/features/audio
-- Capture up to three seconds in memory. Stop input before playing it back.
local kit = require("kit.ui")
local audio = kui.audio

local function refresh(m)
  m.note = "Record a short clip, then play it back."
  for _, kind in ipairs({"input", "output"}) do
    local choices = {{value = "default", label = "System default"}}
    local ok, devices = audio.try_devices(kind)
    if ok then
      for _, d in ipairs(devices) do
        choices[#choices + 1] = {value = d.id, label = d.name .. (d.default and " (default)" or "")}
      end
    else m.note = devices end
    m[kind] = {choices = choices, id = "default"}
  end
end

function init()
  local m = {peak = 0, rms = 0, clip = ""}
  refresh(m)
  return m
end

local function stop(note)
  local m = model
  if m.timer then m.timer:cancel() end
  if m.stream then m.stream:close() end
  if m.parts then m.clip = table.concat(m.parts) end
  m.stream, m.timer, m.parts, m.opening = nil, nil, nil, nil
  m.peak, m.rms = 0, 0
  m.note = note or (#m.clip > 0 and ("%.2f seconds in memory"):format(#m.clip / 4 / m.rate) or "Ready")
end

local function tick(m)
  local s = m.stream:status()
  if s.error then return stop(s.error) end
  m.peak, m.rms = s.levels[1].peak, s.levels[1].rms
  if m.parts then
    -- Retain channel one for playback on devices with other channel counts.
    local data = m.stream:read(m.rate * 3 - m.frames)
    local mono = {}
    for i = 1, #data, 4 * s.channels do mono[#mono + 1] = data:sub(i, i + 3) end
    m.parts[#m.parts + 1] = table.concat(mono)
    m.frames = m.frames + #mono
    m.note = ("Recording   %.2f / 3 s     %d Hz     %d frames dropped"):format(
      m.frames / m.rate, m.rate, s.dropped_frames)
    if m.frames >= m.rate * 3 or kui.now() - m.started > 4000 then stop() end
  elseif m.pos <= #m.clip then
    -- Fill only the free space. Advance by the frames actually accepted.
    local block = {}
    for i = m.pos, math.min(#m.clip, m.pos + s.free_frames * 4 - 1), 4 do
      block[#block + 1] = m.clip:sub(i, i + 3):rep(s.channels)
    end
    m.pos = m.pos + 4 * m.stream:write(table.concat(block))
    m.note = ("Playing   %d Hz     %d channels"):format(s.sample_rate, s.channels)
  elseif s.drained then
    stop()
  end
end

function update(msg)
  local m = model
  if msg.kind == "stop" then stop()
  elseif msg.kind == "refresh" then
    stop("Finding devices…")
    local result = {kind = "devices"}
    m.opening = result
    kui.spawn(function()
      refresh(result)
      kui.dispatch(result)
    end)
  elseif msg.kind == "devices" and msg == m.opening then
    m.opening, m.input, m.output, m.note = nil, msg.input, msg.output, msg.note
  elseif msg.kind == "select" then
    stop()
    m[msg.device].id = msg.change.value
  elseif msg.kind == "tick" and m.stream then
    local ok, err = pcall(tick, m)
    if not ok then stop(tostring(err)) end
  elseif msg.kind == "start" and not m.stream and not m.opening then
    local id = m[msg.device].id
    local opts = {}
    if id ~= "default" then opts.device = id end
    local capture = msg.device == "input"
    if not capture then opts.sample_rate = m.rate end
    local open = capture and audio.try_open_input or audio.try_open_output
    local request = {}
    m.opening, m.note = request, "Opening device…"
    kui.spawn(function()
      local ok, result = open(opts)
      kui.dispatch({kind = "opened", request = request, capture = capture, ok = ok, result = result})
    end)
  elseif msg.kind == "opened" then
    -- Stop or a device change can arrive while permission is pending.
    if m.opening ~= msg.request then
      if msg.ok then msg.result:close() end
      return
    end
    m.opening = nil
    if not msg.ok then m.note = msg.result return end
    m.stream = msg.result
    if msg.capture then
      m.parts, m.frames, m.rate, m.started = {}, 0, m.stream:status().sample_rate, kui.now()
    else m.pos = 1 end
    m.timer = kui.timer.every(25, function() kui.dispatch({kind = "tick"}) end)
    update({kind = "tick"})
  end
end

function on_exit() stop() end

local function picker(kind, label)
  local d = model[kind]
  return kit.select({key = kind, label = label, options = d.choices, value = d.id,
    on_change = {kind = "select", device = kind}})
end

local function meter(label, value)
  local db = 20 * math.log(math.max(0.001, value), 10)
  return kit.progress({key = label, value = math.min(1, 1 + db / 60),
    label = ("%s    %.1f dBFS"):format(label, db)})
end

function view()
  local m = model
  local busy = m.stream ~= nil or m.opening ~= nil
  return column {width = "grow", height = "grow", bg = "$kitBg", pad = 24, gap = 14,
    kit.settings({skin = "ledger"}),
    row {width = "grow", cross_align = "center",
      text("Sound check", {bold = true, size = 22, color = "$kitFg"}),
      row {width = "grow"},
      kit.button({label = "Refresh devices", on_press = {kind = "refresh"}})},
    picker("input", "Microphone"), picker("output", "Playback"),
    row {gap = 8,
      kit.button({label = "Record 3 seconds", variant = "primary", disabled = busy,
        on_press = {kind = "start", device = "input"}}),
      kit.button({label = "Play clip", disabled = busy or #m.clip == 0,
        on_press = {kind = "start", device = "output"}}),
      kit.button({label = "Stop", disabled = not busy, on_press = {kind = "stop"}})},
    meter("Peak", m.peak), meter("RMS", m.rms),
    text(m.note, {size = 13, color = "$kitMuted", wrap = "word"}),
  }
end

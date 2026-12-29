-- Prototype. Does an installed guest keep its state and its own next frame
-- when the entire remote document is replaced? This VM lives in the viewer.
local guest, failure, width
local opened, large, reviewing, saving = false, false, false, false
local handles = {}
local frames, last, previous, elapsed = 0, 0, nil, 0
local requested, longest = false, 0

local revoke
local function end_save()
  if revoke then revoke() end
  revoke, saving = nil, false
end

local function start(allow_save)
  local slot
  if allow_save and new_save then slot, revoke = new_save() end
  saving = slot ~= nil
  if new_worker then guest = new_worker(slot) return end
  -- Small portable subset for trusted canvas apps. Guest callbacks live in
  -- their own environment so a guest cannot replace the surface handlers.
  local app = {
    assert=assert, error=error, ipairs=ipairs, pairs=pairs, next=next,
    tostring=tostring, tonumber=tonumber, type=type, select=select,
    math=math, table=table, string=string, utf8=utf8,
    kui={args=kui.args, images=kui.images, storage=slot}, column=column, row=row, text=text,
    drawing=drawing, canvas=canvas,
  }
  start_guest(app)
  assert(type(app.view) == "function", "guest needs view(env)")
  if app.init then app.model = app.init() end
  guest = app
end

local function stop()
  if new_worker and guest then guest.stop() end
  end_save()
  guest, failure, previous = nil, nil, nil
  requested, opened, saving, large = false, false, false, false
  frames, elapsed, last, longest = 0, 0, 0, 0
end
local function fail(err)
  stop()
  failure, opened = true, true
  print("kui surface: " .. tostring(err))
end

function surface_input(now,x,y,w,h)
  if not (new_worker and guest and opened and previous and needs_pointer) then return end
  local pt
  if x>=0 and x<w and y>=0 and y<h then pt={x=x,y=y,w=w,h=h} end
  local ok,err=pcall(guest.input,elapsed+math.max(0,now-previous),pt)
  if not ok then fail(err) end
end

function on_event(msg)
  if msg.surface == "layout" then
    width = msg.layout.w
  elseif msg.surface == "review" and not guest and not unavailable then
    reviewing = true
  elseif msg.surface == "decline" then
    reviewing = false
  elseif reviewing and (msg.surface == "once" or msg.surface == "save") then
    reviewing, opened = false, true
    local ok, err = pcall(start, msg.surface == "save")
    if not ok then fail(err) end
  elseif msg.surface == "stop" then
    stop()
  elseif msg.surface=="restart" and failure then
    stop()
    reviewing=true
  elseif new_worker and guest and saving and msg.surface=="revoke" then
    end_save()
    guest.revoke()
  elseif new_worker and guest and msg.surface=="hang" then guest.fault(1)
  elseif new_worker and guest and msg.surface=="heap" then guest.fault(2)
  elseif msg.surface == "toggle" and guest then
    opened, previous, requested = not opened, nil, false
  elseif msg.surface == "resize" then
    large = not large
  elseif guest and opened and not failure and needs_pointer and msg.event == "click" then
    if not guest.update then return end
    local ok, err = pcall(guest.update, msg)
    if not ok then fail(err) end
  end
end

local function action(label, name, primary)
  return row { key = name, height = 28, pad = {x=12}, radius = 5,
    role = "button", label = label, cursor = "pointer", cross_align = "center",
    bg = primary and "#a0f5dd" or "#393951", hover_bg = primary and "#c4ffed" or "#54546a",
    on_click = {surface = name},
    text(label, {size=13, bold=true, color=primary and "#122924" or "#fcf9f1"}) }
end

local function consent(title)
  local access = {"Draw and animate inside this area"}
  if needs_pointer then access[#access+1] = "Read pointer and clicks here" end
  return column { width="grow", gap=12, pad=20, radius=8, bg="#202038",
    text((wasm_guest and "WASM" or "LUA") .. "   /   SURFACE 1.0   /   " .. (pack_id or "LOCAL FOLDER"),
      {family="mono", color="#a0f5dd", size=12, bold=true}),
    text("Allow " .. title .. " to run?", {color="#fcf9f1", size=23, bold=true}),
    text(table.concat(access, "   ·   "), {color="#fcf9f1", size=14}),
    new_save and text("Optional   ·   Read and write one private 1 KiB save on this device. It stays after Stop.",
      {color="#cdcde1", size=14}) or row {},
    text("Only run apps you trust. Stop ends this session and its access.", {color="#cdcde1", size=13}),
    row { width="grow", gap=10, when={{width={below=460}, dir="column"}},
      action("Play without saves", "once", true),
      new_save and action("Allow saves & play", "save") or row {},
      action("Decline", "decline") } }
end

local function stage(env, p)
  local h = math.floor(math.max(270,math.min((large or p.standalone) and 880 or 470,
    p.standalone and env.viewport_h - 82 or large and env.viewport_h - 174 or env.viewport_h * .51)))
  local w = math.max(1, math.floor(width or env.viewport_w))
  local title = p.id:gsub("-", " ")
  if not guest then
    for id in pairs(handles) do env.remove_image(id) end
    handles = {}
  end
  if unavailable then
    return text(unavailable, {size=14, color="#9e2610"})
  end
  if reviewing then return consent(title) end
  local content
  if opened and guest and not failure then
    -- Pause the local clock while collapsed. The guest uses its own canvas
    -- key for pointer coordinates, even when the enclosing page scrolls.
    local dt = previous and math.max(0, env.now - previous) or 0
    if requested then longest = math.max(longest, dt) end
    elapsed, previous, requested = elapsed + dt, env.now, false
    local frame = {
      viewport_w = w, viewport_h = h, now = elapsed,
      scale = env.scale,
      add_image = function(...)
        local id = env.add_image(...)
        handles[id] = true
        return id
      end,
      update_image = env.update_image,
      remove_image = function(id)
        env.remove_image(id)
        handles[id] = nil
      end,
      request_frame_for = function(reason)
        requested = true
        env.request_frame_for(reason)
      end,
      pointer_in = needs_pointer and function(key)
        local pt = env.pointer_in(key)
        if pt and pt.x >= 0 and pt.x < pt.w and pt.y >= 0 and pt.y < pt.h then return pt end
      end,
    }
    local ok, tree = pcall(guest.view, frame)
    if ok and not new_worker and surface_sample then surface_sample(surface_seq or elapsed,0,0) end
    if ok then
      content = column { key="surface-frame", width="grow", height=h, clip=true,
        on_layout={surface="layout"}, tree }
      frames = frames + 1
      if surface_stats and (frames == 1 or elapsed - last >= 1) then
        print(("kui surface: view %d, %dx%d, %.2fs, %s, max requested gap %.1f ms")
          :format(frames, w, h, elapsed, p.online and "live" or "offline", longest * 1000))
        last, longest = elapsed, 0
      end
    else fail(tree) end
  end
  local link = p.standalone and "On device" or p.online and (p.route or "Host live") or "No host reply"
  local hint = p.standalone and "" or p.route and "Ctrl+8 UDP   Ctrl+4 cut   Ctrl+7 restart" or
    (can_restart and "Ctrl+4 cut   Ctrl+7 restart" or "Ctrl+4 cut")
  local detail = opened and ("%d × %d"):format(w,h) or "Works offline"
  local active = guest or failure
  return column { width="grow", radius=8, clip=true, bg="#202038",
    row { width="grow", height=46, gap=10, pad={x=12}, cross_align="center",
      saving and new_worker and action("Revoke saves", "revoke") or
      env.viewport_w >= 600 and text(saving and "SAVE ON" or (wasm_guest and "WASM" or new_worker and "WORKER" or "LOCAL"),
        {size=12, family="mono", bold=true, color="#a0f5dd"}) or row {},
      env.viewport_w >= 470 and text(link, {size=13, color=p.online and "#e1e1f2" or "#ffcf69"}) or row {},
      env.viewport_w >= (new_worker and opened and (saving and 1140 or 1040) or 875) and text(hint, {size=12, family="mono", color="#b8b8cf"}) or row {},
      row { width="grow" },
      env.viewport_w > (new_worker and opened and 880 or 690) and text(detail, {size=12, family="mono", color="#cbcbe0"}) or row {},
      opened and new_worker and guest and action("Hang", "hang") or row {},
      opened and new_worker and guest and action("Heap limit", "heap") or row {},
      failure and action("Restart", "restart", true) or row {},
      not p.standalone and opened and not failure and action(large and "Compact" or "Expand", "resize") or row {},
      active and action("Stop", "stop") or row {},
      not active and action("Play " .. title, "review", true) or
        (not failure and action(opened and "Hide" or "Show", "toggle") or row {}) },
    opened and failure and text(new_worker and "Worker stopped. Access ended. Restart to review permissions." or "This installed app could not run inside the page.",{color="#ffffff"}) or content }
end

components = { surface = stage }

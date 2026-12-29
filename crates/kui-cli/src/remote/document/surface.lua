-- Prototype. Does an installed guest keep its state and its own next frame
-- when the entire remote document is replaced? This VM lives in the viewer.
local guest, failure, width
local opened, large = false, false
local frames, last, previous, elapsed = 0, 0, nil, 0
local requested, longest = false, 0

local function start()
  -- Small portable subset for trusted canvas apps. Guest callbacks live in
  -- their own environment so a guest cannot replace the surface handlers.
  local app = {
    assert=assert, error=error, ipairs=ipairs, pairs=pairs, next=next,
    tostring=tostring, tonumber=tonumber, type=type, select=select,
    math=math, table=table, string=string, utf8=utf8, print=print,
    kui={args=kui.args, images=kui.images}, column=column, row=row, text=text,
    drawing=drawing, canvas=canvas, sprite_buffer=sprite_buffer, vertex_shader=vertex_shader,
  }
  start_guest(app)
  assert(type(app.view) == "function", "guest needs view(env)")
  if app.init then app.model = app.init() end
  guest = app
end

local function fail(err)
  failure = true
  print("kui surface: " .. tostring(err))
end

function on_event(msg)
  if msg.surface == "layout" then
    width = msg.layout.w
  elseif msg.surface == "toggle" then
    opened = not opened
    previous, requested = nil, false
    if opened and not guest and not failure then
      local ok, err = pcall(start)
      if not ok then fail(err) end
    end
  elseif msg.surface == "resize" then
    large = not large
  elseif guest and opened and not failure and guest.update then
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

local function stage(env, p)
  local h = math.floor(math.max(270,math.min(large and 880 or 470,
    large and env.viewport_h - 174 or env.viewport_h * .51)))
  local w = math.max(1, math.floor(width or env.viewport_w))
  local title = p.id:gsub("-", " ")
  local content
  if opened and guest and not failure then
    -- Pause the local clock while collapsed. The guest uses its own canvas
    -- key for pointer coordinates, even when the enclosing page scrolls.
    local dt = previous and math.max(0, env.now - previous) or 0
    if requested then longest = math.max(longest, dt) end
    elapsed, previous, requested = elapsed + dt, env.now, false
    local frame = {
      viewport_w = w, viewport_h = h, now = elapsed,
      scale = env.scale, add_image = env.add_image, update_image = env.update_image,
      remove_image = env.remove_image,
      request_frame_for = function(reason)
        requested = true
        env.request_frame_for(reason)
      end,
      pointer_in = function(key)
        local pt = env.pointer_in(key)
        if pt and pt.x >= 0 and pt.x < pt.w and pt.y >= 0 and pt.y < pt.h then return pt end
      end,
    }
    local ok, tree = pcall(guest.view, frame)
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
  local detail = opened and ("%d × %d"):format(w,h) or "Works offline"
  local link = p.online and "Host live" or "Host offline"
  local hint = can_restart and "Ctrl+4 cut   Ctrl+7 restart host" or "Ctrl+4 cut"
  return column { width="grow", gap=0, radius=8, clip=true, bg="#202038",
    row { width="grow", height=46, gap=12, pad={x=14}, cross_align="center",
      text("LOCAL", {size=12, family="mono", bold=true, color="#a0f5dd"}),
      env.viewport_w >= 470 and text(link, {size=13, color=p.online and "#e1e1f2" or "#ffcf69"}) or row {},
      env.viewport_w >= 800 and text(hint, {size=12, family="mono", color="#b8b8cf"}) or row {},
      row { width="grow" },
      env.viewport_w > 620 and text(detail, {size=12, family="mono", color="#cbcbe0"}) or row {},
      opened and not failure and action(large and "Compact" or "Expand", "resize") or row {},
      action(opened and "Hide" or (guest and "Show " or "Play ") .. title, "toggle", not opened) },
    opened and failure and text("This installed app could not run inside the page.",{color="#ffffff"}) or content }
end

components = { surface = stage }

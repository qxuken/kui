-- Installed collection provider. The document supplies ordinary layout nodes,
-- field names, and one intent per control. No expression or script evaluation.
local s, serial = nil, 0
local function token()
  serial = serial + 1
  return viewer_id .. "-" .. serial
end

local function page(id)
  return ((id - 1) // s.size) * s.size + 1
end

local function touch(start)
  s.tick = s.tick + 1
  s.used[start] = s.tick
end

local function store(start, rows)
  local n, victim, oldest = 0, nil, math.huge
  s.pages[start] = rows
  touch(start)
  for k, seen in pairs(s.used) do
    n = n + 1
    if k ~= page(s.count) and seen < oldest then victim, oldest = k, seen end
  end
  if n > 6 then s.pages[victim], s.used[victim] = nil, nil end
end

local function get(id)
  local k = page(id)
  return s.pages[k] and s.pages[k][id - k + 1]
end

local function jump(id)
  id = math.min(s.count, math.max(1, id))
  s.target = id
  s.hint = nil
end

-- Only requests and failed form submissions survive a viewer restart.
local function checkpoint()
  if not save_outbox then return end
  local data
  if #s.queue + #s.inserts > 0 then
    data = { key = s.key, queue = s.queue, inserts = s.inserts, sent = s.sent }
  end
  s.disk_error = not pcall(save_outbox, tonumber(s.session), data)
end

local function receive(p)
  assert(type(p.key) == "string" and math.type(p.page_size) == "integer" and p.page_size > 0
    and p.page_size <= 256 and math.type(p.count) == "integer" and p.count >= 0, "Invalid collection bounds")
  if not s or s.session ~= host_session or s.key ~= p.key then
    local old = s
    s = { session = host_session, key = p.key, size = p.page_size, count = p.count,
      used = {}, pages = {}, tick = 0, queue = {}, inserts = {}, inputs = {},
      center = math.max(1, p.count), target = p.count }
    if old and old.key == p.key then
      -- Keep old submissions editable without replaying across sessions.
      s.hint = "Server restarted. Check unsaved changes."
      s.inputs, s.inserts = old.inputs, old.inserts
      for _, item in ipairs(s.inserts) do item.error = "Session ended" end
    elseif load_outbox then
      local ok, data = pcall(load_outbox, tonumber(s.session))
      if ok and data and data.key == p.key then
        s.inserts, s.queue, s.sent = data.inserts, data.queue, data.sent
      end
      s.disk_error = not ok
    end
  end
  if s.stream ~= stream_id then s.stream, s.waiting = stream_id, nil end
  local r = p.reply
  s.count = p.count
  if r.rows then store(r.start, r.rows) end
  if r.row then
    local id = r.row.id
    local k = page(id)
    if s.pages[k] then
      s.pages[k][id - k + 1] = r.row
    elseif id == k and id == s.count then
      store(k, { r.row })
    end
  end
  local head = s.queue[1]
  if head and r.op == head.op then
    s.sent = nil
    table.remove(s.queue, 1)
    if head.kind == "append" then
      for i, item in ipairs(s.inserts) do
        if item.origin == head.op then
          if r.error then item.error = r.error else table.remove(s.inserts, i) end
          break
        end
      end
      if s.follow and not s.target then s.target = s.count end
    elseif r.error then
      s.hint = r.error
    end
    checkpoint()
  end
  if s.waiting == r.op then s.waiting = nil end
end

local function request(env, p, need)
  if not connected or s.waiting then return end
  local req = s.queue[1]
  if not req and need and not s.pages[need] then
    req = { kind = "page", op = token(), start = need }
  end
  if not req then return end
  s.waiting = req.op
  if req.kind == "set" and req.op ~= s.sent then
    s.sent = req.op
    checkpoint()
  end
  forward({ action_id = p.on_collection.action_id, event_slot = "collection", collection = req })
  env.request_frame_for("collection request")
end

-- The last assignment wins locally. The server sees a desired value, never
-- a relative change that might be applied twice after a lost receipt.
local function flag(item, field)
  for i = #s.queue, 1, -1 do
    local q = s.queue[i]
    if q.kind == "set" and q.id == item.id and q.field == field then return q.value, true end
  end
  return item.fields[field], false
end

local function toggle(item, field)
  if not item or not (s.props.flags or {})[field] or type(item.fields[field]) ~= "boolean" then return end
  local desired = not flag(item, field)
  for i = #s.queue, 1, -1 do
    local q = s.queue[i]
    if q.kind == "set" and q.id == item.id and q.field == field and q.op ~= s.sent then
      table.remove(s.queue, i)
      break
    end
  end
  if flag(item, field) ~= desired then
    if #s.queue >= 256 then s.hint = "Outbox full" return end
    table.insert(s.queue, { kind = "set", op = token(), id = item.id, field = field, value = desired })
  end
  checkpoint()
end

local function append()
  local form = s.props.append
  if not form then return end
  if #s.inserts >= 64 or #s.queue >= 256 then s.hint = "Outbox full" return end
  local values = {}
  for field, rules in pairs(form.inputs) do
    local v = s.inputs[field] or ""
    if rules.required and not v:find("%S") then return end
    if rules.max_bytes and #v > rules.max_bytes then s.hint = "Limit exceeded (" .. rules.max_bytes .. " bytes)" return end
    values[field] = v
  end
  local op = token()
  table.insert(s.inserts, { origin = op, values = values })
  table.insert(s.queue, { kind = "append", op = op, values = values })
  checkpoint()
  for field in pairs(values) do s.inputs[field] = "" end
  s.follow, s.mark = true, nil
  jump(s.count)
end

function on_event(msg)
  if not s or not msg.intent then return forward(msg) end
  local action = msg.intent
  if action.kind == "input" then s.inputs[action.field], s.hint = msg.change.text, nil
  elseif action.kind == "append" then append()
  elseif action.kind == "jump" then
    local id = action.index or tonumber((s.inputs[action.field] or ""):match("^%s*(%d+)%s*$"))
    if id == "last" then id = s.count end
    if not id or id < 1 or id > s.count then
      s.hint = "Enter an index from 1 to " .. s.count
    else
      s.mark = id ~= s.count and id or nil
      jump(id)
    end
  elseif action.kind == "toggle" then toggle(get(msg.id), action.field)
  elseif action.kind == "edit" or action.kind == "discard" then
    for i, item in ipairs(s.inserts) do
      if item.origin == msg.origin and item.error then
        if action.kind == "edit" then
          for key in pairs(item.values) do
            if (s.inputs[key] or "") ~= "" then s.hint = "Clear your draft first" return end
          end
          for key, v in pairs(item.values) do s.inputs[key] = v end
        end
        table.remove(s.inserts, i)
        checkpoint()
        break
      end
    end
  end
end

local function copy(t)
  local out = {}
  for k, v in pairs(t) do out[k] = v end
  return out
end

-- A flag may have one associated aggregate. Derive its change from the authoritative value.
local function project(item)
  local c = { id = item.id, origin = item.origin, error = item.error, pending = {} }
  if item.id then
    c.state, c.fields = "confirmed", copy(item.fields)
    for field, opts in pairs(s.props.flags or {}) do
      local v, pending = flag(item, field)
      c.pending[field] = pending
      if v ~= c.fields[field] then
        c.fields[field] = v
        if opts.tally then c.fields[opts.tally] = c.fields[opts.tally] + (v and 1 or -1) end
      end
    end
  else
    c.state = item.error and "failed" or connected and "pending" or "queued"
    c.fields = copy(s.props.append.defaults or {})
    for k, v in pairs(item.values) do c.fields[k] = v end
  end
  return c
end

local function visible(n, c)
  return (not n.min_view or s.viewport >= n.min_view) and (not n.max_view or s.viewport < n.max_view)
    and (not n.show or n.show == c.state) and (not n.pending or (c.pending and c.pending[n.pending]))
end

local function literal(n, c)
  local v
  if n.bind then v = c.fields[n.bind] elseif n.metric then v = c[n.metric] end
  if type(v) ~= "string" and type(v) ~= "number" and type(v) ~= "boolean" then return n.value end
  return (n.prefix or "") .. tostring(v) .. (n.suffix or "")
end

local function render(n, c)
  if not visible(n, c) then return end
  if n.slot == "items" then return s.list end
  if n.editor then
    return edit { key = n.editor, width = "grow", value = s.inputs[n.editor] or "",
      placeholder = n.placeholder, label = n.label, size = n.size, color = n.color, autofocus = n.autofocus,
      on_change = { intent = { kind = "input", field = n.editor } },
      on_submit = n.activate and { intent = n.activate } or nil }
  end
  local t = {}
  for k, v in pairs(n) do
    if type(k) ~= "number" then t[k] = v end
  end
  for _, child in ipairs(n) do t[#t+1] = render(child, c) end
  if n.type == "text" then t.value = literal(n, c) end
  if n.bind_color then t.color = c.fields[n.bind_color] end
  if n.bind_bg then t.bg = c.fields[n.bind_bg] end
  if n.flag and c.fields[n.flag] then
    t.bg, t.color = n.active_bg or t.bg, n.active_color or t.color
  end
  if n.focus_bg and c.id and c.id == s.mark then t.bg = n.focus_bg end
  if n.activate then
    t.on_click = { intent = n.activate, id = c.id, origin = c.origin }
    if n.label and c.id then t.label = n.label .. " " .. c.id end
  end
  return t
end

-- Item templates support fixed-height blocks, wrapping text and stacks.
-- A horizontal stack can have a single flexible content column.
local function measure(env, n, c, width)
  if type(n.height) == "number" then return n.height end
  if n.type == "text" then
    return math.ceil(env.measure_text(literal(n, c), n, math.max(1, width)).height)
  end
  local pad, gap = n.pad or {}, n.gap or 0
  if type(pad) == "number" then pad = { x = pad, y = pad } end
  local x, y = pad.x or 0, pad.y or 0
  local w, h, count = width - 2*x, 0, 0
  for _, child in ipairs(n) do
    if visible(child, c) then
      count = count + 1
      if n.type == "row" and type(child.width) == "number" then w = w - child.width end
    end
  end
  local gaps = math.max(0, count-1) * gap
  for _, child in ipairs(n) do
    if visible(child, c) then
      if n.type == "row" then
        h = math.max(h, measure(env, child, c, type(child.width) == "number" and child.width or w - gaps))
      else
        h = h + measure(env, child, c, w)
      end
    end
  end
  return 2*y + h + (n.type == "row" and 0 or gaps)
end

local function build(item, height)
  local node = render(s.template, project(item))
  node.height = height - s.spacing
  return column { key = item.origin or tostring(item.id), width = "grow", height = height, node }
end

-- Window a contiguous run of cached pages. Only its rows have height
-- metadata. Reuse measurements until width or text changes. On prepend,
-- eviction or resize put the same item back under the reader's eye.
local function window(env, p)
  local key = "collection-items"
  local g = env.scroll_geometry(key)
  local vh = g and g.h or env.viewport_h
  local width = g and g.w or env.viewport_w
  local top = g and g.offset.y or 0
  local need, target = nil, s.target
  if target then
    if target == 0 or get(target) then
      s.center, s.target = math.max(1, target), nil
    else
      need, target = page(target), nil
    end
  end
  local k = page(s.center)
  local lo, hi = k, k
  while s.pages[lo - s.size] do lo = lo - s.size end
  while s.pages[hi + s.size] do hi = hi + s.size end
  local items, offsets, heights, total = {}, {}, {}, 0
  local function include(item)
    local m = s.measured[item]
    if not m or m.width ~= width or m.error ~= item.error or m.viewport ~= s.viewport then
      m = { width = width, error = item.error, viewport = s.viewport,
        height = s.spacing + measure(env, s.template, project(item), width) }
      s.measured[item] = m
    end
    items[#items+1], offsets[#items+1], heights[#items+1] = item, total, m.height
    total = total + m.height
  end
  for start = lo, hi, s.size do
    for _, item in ipairs(s.pages[start] or {}) do include(item) end
  end
  local latest = s.count == 0 or hi == page(s.count)
  if latest then for _, item in ipairs(s.inserts) do include(item) end end

  local dest
  if target then
    dest = target == s.count and total or offsets[target - lo + 1]
  elseif s.previous then
    local old = s.previous
    if old.latest and latest and top >= old.total - old.vh - 2 then
      dest = total
    elseif old.lo ~= lo or old.width ~= width then
      for i, y in ipairs(old.offsets) do
        if y + old.heights[i] > top then
          local current = offsets[old.lo + i - lo]
          if current then dest = current + top - y end
          break
        end
      end
    end
  end
  if dest then
    local y = math.min(math.max(0, total - vh), math.max(0, dest))
    if target or math.abs(top - y) > 0.5 then
      if target then env.set_scroll(key, 0, y) else env.shift_scroll(key, y - top, y - top) end
      top = y
    end
  end
  if not g then env.request_frame_for("collection geometry") end
  s.previous = { lo = lo, width = width, offsets = offsets, heights = heights, total = total, vh = vh, latest = latest }
  s.follow = latest and top >= total - vh - 3

  local rows = { key = key, width = "grow", height = "grow", scroll_y = true }
  local first, last, visible = nil, nil, 0
  for i, item in ipairs(items) do
    local y = offsets[i]
    if y + heights[i] > top - 220 and y < top + vh + 220 then
      if not first and y > 0 then rows[#rows+1] = column { key = "lead", height = y } end
      first, last = first or i, i
      if item.id then
        touch(page(item.id))
        if y <= top + vh / 2 then s.center = item.id end
      end
      rows[#rows+1] = build(item, heights[i])
      visible = visible + 1
    end
  end
  if last and offsets[last] + heights[last] < total then
    rows[#rows+1] = column { key = "tail", height = total - offsets[last] - heights[last] }
  end
  if not need and first and s.count > 0 then
    if first <= 20 and lo > 1 then need = lo - s.size
    elseif last >= #items - 20 and not latest then need = hi + s.size end
  end
  request(env, p, need)
  s.built = visible
  s.loading = need ~= nil
  return column(rows)
end

local function number(n)
  local str = tostring(n)
  while true do
    local next, count = str:gsub("^(-?%d+)(%d%d%d)", "%1,%2")
    if count == 0 then return str end
    str = next
  end
end

function view(env)
  if document.name ~= "kui/collection" then return document end
  local p = document.props
  if not connected and s then s.waiting = nil end
  if not s or s.props ~= p then
    if connected then receive(p) end
    if not s then return column {} end
    s.props, s.template, s.spacing = p, document.children.item[1], p.spacing or 0
    if s.revision ~= p.template_revision or not s.measured then
      s.revision, s.measured = p.template_revision, setmetatable({}, {__mode = "k"})
    end
  end
  if s.viewport ~= env.viewport_w then env.request_frame_for("collection width") end
  s.viewport = env.viewport_w
  s.list = window(env, p)
  local cached = 0
  for _, rows in pairs(s.pages) do cached = cached + #rows end
  local status = s.hint
  if not connected then
    status = "Offline   ·   " .. #s.queue .. " queued   ·   Reconnecting…"
  elseif s.target then
    status = "Fetching #" .. s.target .. "…"
  elseif not status and s.loading then
    status = "Loading…"
  end
  if s.disk_error then status = "Outbox storage unavailable · Keep this window open" end
  return render(document.children.layout[1], {
    state = connected and "online" or "offline", count = number(s.count), queued = #s.queue,
    cached = cached, drawn = s.built, center = number(s.center), status = status, fields = {},
  })
end

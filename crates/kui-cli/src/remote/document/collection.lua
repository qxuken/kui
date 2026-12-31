-- One selected source, many local views. Only data crosses the wire.
-- s is the active view. Network receipts always resolve their own target.
local d, s, serial = nil, nil, 0
local function token()
  serial = serial + 1
  return viewer_id .. "-" .. serial
end

local function page(v, id)
  return ((math.max(1, id) - 1) // v.size) * v.size + 1
end

local function touch(v, start)
  v.tick = v.tick + 1
  v.used[start] = v.tick
end

local function store(v, start, rows)
  local n, victim, oldest = 0, nil, math.huge
  v.pages[start] = rows
  touch(v, start)
  for k, seen in pairs(v.used) do
    n = n + 1
    if k ~= page(v, v.count) and seen < oldest then victim, oldest = k, seen end
  end
  if n > 6 then v.pages[victim], v.used[victim] = nil, nil end
end

local function get(v, id)
  local k = page(v, id)
  return v.pages[k] and v.pages[k][id - k + 1]
end

local function jump(id)
  s.target, s.hint = math.min(s.count, math.max(1, id)), nil
end

-- A single ordered outbox, with explicit addresses on every operation.
local function checkpoint()
  if not save_outbox or d.unreadable then return end
  local saved = {}
  for key, v in pairs(d.views) do
    if #v.inserts > 0 or next(v.errors) then
      saved[key] = { inserts = v.inserts, errors = v.errors }
    end
  end
  local data
  if #d.queue > 0 or next(saved) then
    data = { key = d.key, queue = d.queue, views = saved, sent = d.sent }
  end
  d.disk_error = not pcall(save_outbox, d.session, data)
end

local function dense(list, limit)
  if type(list) ~= "table" or #list > limit then return false end
  local n = 0
  for i in pairs(list) do
    if math.type(i) ~= "integer" or i < 1 or i > #list then return false end
    n = n + 1
  end
  return n == #list
end

local function fields(values)
  if type(values) ~= "table" then return false end
  for key, value in pairs(values) do
    if type(key) ~= "string" or type(value) ~= "string" then return false end
  end
  return true
end

-- A missing ID could match an untagged page reply and erase an uncertain
-- operation. Check the complete saved queue before accepting any receipt.
local function valid_outbox(data, p)
  if type(data) ~= "table" or data.key ~= p.key or type(data.views) ~= "table"
    or not dense(data.queue, 256) then return false end
  local seen, pending = {}, {}
  for _, req in ipairs(data.queue) do
    if type(req) ~= "table"
      or not d.views[req.source] or type(req.op) ~= "string" or req.op == "" or seen[req.op] then
      return false
    end
    if req.kind == "set" then
      if math.type(req.id) ~= "integer" or req.id < 1 or type(req.field) ~= "string"
        or (req.base ~= nil and math.type(req.base) ~= "integer")
        or (type(req.value) ~= "string" and type(req.value) ~= "boolean") then return false end
    elseif req.kind == "append" then
      if not p.append or not fields(req.values) then return false end
      pending[req.op] = req
    else return false end
    seen[req.op] = true
  end
  for key, saved in pairs(data.views) do
    if not d.views[key] or type(saved) ~= "table" or not dense(saved.inserts, 64)
      or type(saved.errors) ~= "table" then return false end
    local origins = {}
    for _, item in ipairs(saved.inserts) do
      if not p.append or type(item) ~= "table" or item.id ~= nil or type(item.origin) ~= "string"
        or item.origin == "" or origins[item.origin] or not fields(item.values) then return false end
      origins[item.origin] = true
      if item.error == nil then
        local req = pending[item.origin]
        if not req or req.source ~= key then return false end
        for k,v in pairs(req.values) do if item.values[k] ~= v then return false end end
        for k,v in pairs(item.values) do if req.values[k] ~= v then return false end end
        pending[item.origin] = nil
      elseif type(item.error) ~= "string" then return false end
    end
    for id, failure in pairs(saved.errors) do
      if type(id) ~= "string" or not id:match("^[1-9]%d*$") or type(failure) ~= "table"
        or type(failure.message) ~= "string" or type(failure.value) ~= "string" then return false end
    end
  end
  return not next(pending) and (data.sent == nil or (data.queue[1] and data.queue[1].op == data.sent))
end

local function open(p)
  local old = d
  d = { session = p.journal or host_session, key = p.key, queue = {}, views = {} }
  for _, src in ipairs(p.sources or { {key = p.key} }) do
    local count = p.counts and p.counts[src.key] or p.count
    local v = { key = src.key, size = p.page_size, count = count, used = {}, pages = {}, tick = 0,
      inputs = {}, inserts = {}, errors = {}, center = math.max(1, count), target = count }
    assert(not d.views[src.key], "Duplicate source")
    d.views[src.key] = v
    local before = old and old.key == p.key and old.views[src.key]
    if before then
      v.inputs, v.inserts = before.inputs, before.inserts
      for _, item in ipairs(v.inserts) do item.error = "Session ended" end
      v.hint = "Session changed. Review unsaved work."
    end
  end
  s = assert(d.views[p.initial or p.key], "Missing selection")
  if load_outbox then
    -- Never replace an unreadable or incompatible file with a fresh queue.
    -- Validate all source names before restoring any part of the outbox.
    local ok, data = pcall(load_outbox, d.session)
    if not ok then d.unreadable = true return end
    if data ~= nil then
      if not valid_outbox(data, p) then d.unreadable = true return end
      for key, saved in pairs(data.views) do
        local v = d.views[key]
        v.inserts, v.errors = saved.inserts, saved.errors
      end
      d.queue, d.sent = data.queue, data.sent
    end
  end
end

local function install(v, item)
  local k = page(v, item.id)
  if v.pages[k] then
    v.pages[k][item.id - k + 1] = item
  elseif item.id == k and k == v.count then
    store(v, k, {item})
  end
end

local function receive(p, reply)
  assert(type(p.key) == "string" and math.type(p.page_size) == "integer" and p.page_size > 0
    and p.page_size <= 256, "Invalid collection bounds")
  if not d or d.session ~= (p.journal or host_session) or d.key ~= p.key then open(p) end
  if d.stream ~= stream_id then
    d.stream, d.waiting, d.watch, d.interest, d.subscribing = stream_id, nil, nil, nil, nil
    d.recover = p.shared and d.sent
    if d.resuming then
      d.watch, d.interest = d.resuming.watch.op, d.resuming.signature
      if d.resuming.fresh then d.recover = nil end
      d.resuming = nil
    end
  end
  local r = reply or p.reply
  if r.head then d.head,d.rollback=r.head,r.rollback end
  local v = assert(d.views[r.source or p.key], "Unknown reply source")
  if r.clock then
    if d.watch ~= r.op then return end
    d.subscribing = nil
  end
  local old_count = v.count
  v.count = p.counts and p.counts[v.key] or p.count
  if r.rows then
    store(v, r.start, r.rows)
    v.clock = v.clock or r.version
  end
  if r.row then install(v, r.row) end
  if r.clock then
    for _, part in ipairs(r.pages or {}) do store(v, part.start, part.rows) end
    for _, item in ipairs(r.changes or {}) do install(v, item) end
    v.clock = r.clock
  end
  if old_count < v.count and v.follow and not v.target then v.target = v.count end
  if r.missing and r.op == d.recover then
    -- Only an authoritative negative lookup permits replay of the same ID.
    d.waiting, d.recover = nil, nil
    return
  end
  local head = d.queue[1]
  if head and r.op and head.source == v.key and r.op == head.op then
    if r.rollback then return end
    if p.shared and not r.receipt and r.unknown~="expired" then return end
    if r.unknown=="expired" then v.result=r.error end
    if r.receipt and r.receipt.op and r.receipt.op ~= head.op then return end
    if r.receipt then
      local recovered = d.recover == r.op
      v.result = (recovered and "Recovered · " or "Last receipt · ") .. r.receipt.decision ..
        (r.receipt.id and (" #" .. r.receipt.id .. " · r" .. r.receipt.revision) or "")
      if r.mismatch then v.result = r.error end
    end
    d.sent, d.recover = nil, nil
    table.remove(d.queue, 1)
    if v.waiting_edit == head.op then v.waiting_edit = nil end
    if head.kind == "append" then
      for i, item in ipairs(v.inserts) do
        if item.origin == head.op then
          if r.error then item.error = r.error else table.remove(v.inserts, i) end
          break
        end
      end
      if v.follow or (v.target and not v.previous) then v.target = v.count end
    else
      -- Removal can change predicted fields or reveal review controls even
      -- when an expired receipt supplies no replacement row.
      local item = get(v, head.id)
      if item and v.measured then v.measured[item] = nil end
      if r.error then
        v.hint = r.error
        if head.base then v.errors[tostring(head.id)] = { message = r.error, value = head.value } end
      end
    end
    checkpoint()
  end
  if d.waiting == r.op then d.waiting = nil end
end

-- Interest is replaceable. Its ID is a generation, separate from the
-- serialized outbox. Coalesce rapid selections while a watch is pending.
-- Send at most the head write together with the current subscription.
-- A sent entry is uncertain, so look up its immutable decision first.
function collection_resume()
  if not d or not d.props or not d.props.journal or not d.queue[1] then return end
  local req, starts = d.queue[1], {}
  for start in pairs(s.pages) do starts[#starts+1] = start end
  table.sort(starts)
  local watch = { kind = "watch", source = s.key, starts = starts, since = s.clock or 0, op = token() }
  if #starts == 0 then watch.starts = { page(s, s.count) } end
  d.resuming = { watch = watch, signature = s.key .. ":" .. table.concat(starts, ","), fresh = not d.sent }
  if d.sent then req = { kind = "recover", source = req.source, op = req.op }
  else
    d.sent = req.op
    checkpoint()
    if d.disk_error then d.sent, d.resuming = nil, nil return end
  end
  return {epoch = d.session, pending = req, watch = watch}
end

local function subscribe(env, p)
  if not connected or not p.shared or d.subscribing or not next(s.pages) then return end
  local starts = {}
  for start in pairs(s.pages) do starts[#starts+1] = start end
  table.sort(starts)
  local signature = s.key .. ":" .. table.concat(starts, ",")
  if d.interest == signature then return end
  d.watch, d.interest, d.subscribing = token(), signature, true
  local req = { kind = "watch", source = s.key, starts = starts, since = s.clock or 0, op = d.watch }
  forward({ action_id = p.on_collection.action_id, event_slot = "collection", collection = req })
  env.request_frame_for("collection subscription")
end

local function request(env, p, need)
  if not connected or d.waiting or d.rollback then return end
  local function read(v, start)
    return { kind = "page", source = v.key, op = token(), start = start }
  end
  local req = d.queue[1]
  if need and not s.pages[need] and (not req or (s.target and not d.sent)) then
    req = read(s, need)
  end
  if not req then
    for _, src in ipairs(p.sources or {}) do
      local v = d.views[src.key]
      if src.preload and v.count > 0 and not next(v.pages) then req = read(v, page(v, v.count)) break end
    end
  end
  if not req then return end
  if d.recover and req.op == d.recover then
    req = { kind = "recover", source = req.source, op = req.op }
  end
  d.waiting = req.op
  if req.kind ~= "page" and req.op ~= d.sent then
    d.sent = req.op
    checkpoint()
    if d.disk_error then d.sent, d.waiting = nil, nil return end
  end
  forward({ action_id = p.on_collection.action_id, event_slot = "collection", collection = req })
  env.request_frame_for("collection request")
end

local function assigned(item, field)
  for i = #d.queue, 1, -1 do
    local q = d.queue[i]
    if q.source == s.key and q.kind == "set" and q.id == item.id and q.field == field then
      -- The reattached snapshot may already contain a later writer's revision.
      if q.op == d.recover and q.base and item.revision > q.base then return item.fields[field], true, q.op end
      return q.value, true, q.op
    end
  end
  return item.fields[field], false
end

local function operation_id()
  local random=(new_operation or token)()
  return d.head and (d.head.."."..random) or random
end

local function assign(item, field, desired, base)
  if not item or type(item.fields[field]) ~= type(desired) then return end
  for i = #d.queue, 1, -1 do
    local q = d.queue[i]
    if q.source == s.key and q.kind == "set" and q.id == item.id and q.field == field and q.op ~= d.sent then
      table.remove(d.queue, i)
      break
    end
  end
  if assigned(item, field) ~= desired then
    if #d.queue >= 256 then s.hint = "Outbox full" return end
    table.insert(d.queue, { kind = "set", source = s.key, op = operation_id(), id = item.id,
      field = field, value = desired, base = base })
  end
  s.measured[item], s.result = nil, nil
  if base then s.errors[tostring(item.id)] = nil end
  checkpoint()
  return true
end

local function submit()
  local form = d.props.append
  if not form then return end
  local edit = s.editing
  if edit then
    local field, value = edit.field, edit.value
    if not value:find("%S") or #value > (form.inputs[field].max_bytes or math.huge) then
      s.hint = "Check the length of your edit" return
    end
    if assign(get(s, edit.item.id) or edit.item, field, value, edit.base) then
      s.editing, s.hint = nil, nil
    end
    return
  end
  if #s.inserts >= 64 or #d.queue >= 256 then s.hint = "Outbox full" return end
  local values = {}
  for field, rules in pairs(form.inputs) do
    local v = s.inputs[field] or ""
    if rules.required and not v:find("%S") then return end
    if rules.max_bytes and #v > rules.max_bytes then s.hint = "Limit exceeded (" .. rules.max_bytes .. " bytes)" return end
    values[field] = v
  end
  local op = operation_id()
  table.insert(s.inserts, { origin = op, values = values })
  table.insert(d.queue, { kind = "append", op = op, source = s.key, values = values })
  checkpoint()
  for field in pairs(values) do s.inputs[field] = "" end
  s.follow, s.mark, s.result = true, nil, nil
  jump(s.count)
end

function on_event(msg)
  if not s or not msg.intent then return forward(msg) end
  if msg.source and msg.source ~= s.key then return end
  local action = msg.intent
  s.waiting_edit = nil
  if d.unreadable and (action.kind == "append" or action.kind == "toggle"
    or action.kind == "discard" or action.kind == "edit") then return end
  if action.kind == "input" then
    if s.editing and action.field == s.editing.field then s.editing.value = msg.change.text
    else s.inputs[action.field] = msg.change.text end
    s.hint = nil
  elseif action.kind == "select" then
    local next_view = d.views[action.key]
    if next_view and next_view ~= s then
      s = next_view
      s.restore = true
    end
  elseif action.kind == "append" then submit()
  elseif action.kind == "cancel" then s.editing, s.hint = nil, nil
  elseif action.kind == "edit" and msg.id then
    local item = get(s, msg.id)
    if not item or not (d.props.editable or {})[action.field] then return end
    if s.editing then s.hint = "Finish the current edit first" return end
    local value, pending, op = assigned(item, action.field)
    if pending then s.waiting_edit, s.hint = op, nil return end
    local failed = s.errors[tostring(item.id)]
    s.editing = { field = action.field, item = item, base = item.revision, value = failed and failed.value or value }
    s.hint = nil
  elseif action.kind == "jump" then
    local id = action.index or tonumber((s.inputs[action.field] or ""):match("^%s*(%d+)%s*$"))
    if id == "last" then id = s.count end
    if not id or id < 1 or id > s.count then
      s.hint = "Enter an index from 1 to " .. s.count
    else
      s.mark = id ~= s.count and id or nil
      jump(id)
    end
  elseif action.kind == "toggle" then
    local item = get(s, msg.id)
    if item and (d.props.flags or {})[action.field] then assign(item, action.field, not assigned(item, action.field)) end
  elseif action.kind == "discard" and msg.id then
    local item = get(s, msg.id)
    if item then s.measured[item] = nil end
    if s.editing and s.editing.item.id == msg.id then s.editing = nil end
    s.errors[tostring(msg.id)], s.hint, s.result = nil, nil, nil
    checkpoint()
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
    for field in pairs(d.props.editable or {}) do
      c.fields[field], c.pending[field] = assigned(item, field)
    end
    local failure = s.errors[tostring(item.id)]
    c.error = failure and failure.message
    c.attempt = failure and failure.value
    for field, opts in pairs(d.props.flags or {}) do
      local v, pending = assigned(item, field)
      c.pending[field] = pending
      if v ~= c.fields[field] then
        c.fields[field] = v
        if opts.tally then c.fields[opts.tally] = c.fields[opts.tally] + (v and 1 or -1) end
      end
    end
  else
    c.state = item.error and "failed" or connected and "pending" or "queued"
    c.fields = copy(d.props.append.defaults or {})
    for k, v in pairs(item.values) do c.fields[k] = v end
  end
  return c
end

local function visible(n, c)
  if n.conflict ~= nil and n.conflict ~= (c.attempt ~= nil) then return false end
  if n.scope and not n.scope[s.key] then return false end
  if n.form and n.form ~= (s.editing and "edit" or "new") then return false end
  if n.activate and n.activate.kind == "select" and n.activate.field and not d.views[c.fields[n.activate.field]] then return false end
  return (not n.min_view or s.viewport >= n.min_view) and (not n.max_view or s.viewport < n.max_view)
    and (not n.show or n.show == c.state) and (not n.pending or (c.pending and c.pending[n.pending]))
end

local function literal(n, c)
  local v
  if n.metric == "badge" then
    local src = d.views[n.source]
    if src then
      for _, op in ipairs(d.queue) do if op.source == src.key then return "Queued" end end
      if src.editing or next(src.errors) then return "Edit" end
      for field in pairs(d.props.append and d.props.append.inputs or {}) do
        if (src.inputs[field] or "") ~= "" then return "Draft" end
      end
      return next(src.pages) and "•" or "↓"
    end
  end
  if n.bind then v = c.fields[n.bind] elseif n.metric then v = c[n.metric] end
  if type(v) ~= "string" and type(v) ~= "number" and type(v) ~= "boolean" then return n.value end
  return (n.prefix or "") .. tostring(v) .. (n.suffix or "")
end

local function render(n, c)
  if not visible(n, c) then return end
  if n.slot == "items" then return s.list end
  if n.editor then
    local a = s.editing and s.editing.field == n.editor and s.editing
    local placeholder = c.fields[n.bind_placeholder] or n.placeholder
    local id = s.key .. "/" .. n.editor .. (a and "/" .. a.item.id or "")
    return edit { key = id, width = "grow", value = a and a.value or s.inputs[n.editor] or "",
      placeholder = placeholder, label = n.label or placeholder, size = n.size, color = n.color, autofocus = n.autofocus,
      on_change = { source = s.key, intent = { kind = "input", field = n.editor } },
      on_submit = n.activate and { source = s.key, intent = n.activate } or nil }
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
    local intent = n.activate
    if intent.kind == "select" then
      local key = intent.key or c.fields[intent.field]
      intent = {kind = "select", key = key}
      if key == s.key then t.bg = n.active_bg or t.bg end
    end
    t.on_click = { source = s.key, intent = intent, id = c.id, origin = c.origin }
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
  -- An expired decision can leave a confirmed row and an outbox entry
  -- with the same origin. Keep the latter available for review.
  local key = item.error and not item.id and ("review/" .. item.origin) or item.origin or tostring(item.id)
  return column { key = key, width = "grow", height = height, node }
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
    if target == 0 or get(s, target) then
      s.center, s.target = math.max(1, target), nil
    else
      need, target = page(s, target), nil
    end
  end
  local k = page(s, s.center)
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
  local latest = s.count == 0 or hi == page(s, s.count)
  if latest then
    local seen = {}
    for _, item in ipairs(items) do if item.origin then seen[item.origin] = true end end
    for _, item in ipairs(s.inserts) do
      if item.error or not seen[item.origin] then include(item) end
    end
  end

  local dest
  if target then
    dest = target == s.count and total or offsets[target - lo + 1]
  elseif s.restore then
    dest = s.follow and latest and total or s.offset or 0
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
    if target or s.restore or math.abs(top - y) > 0.5 then
      if target or s.restore then env.set_scroll(key, 0, y) else env.shift_scroll(key, y - top, y - top) end
      top = y
    end
  end
  if not g then env.request_frame_for("collection geometry") end
  s.offset, s.restore = top, false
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
        touch(s, page(s, item.id))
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
  subscribe(env, p)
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

function collection_apply()
  if document.name ~= "kui/collection" then return end
  local p = document.props
  if not connected and d then d.waiting = nil end
  if connected and (not d or d.props ~= p) then
    receive(p)
    if p.reply.catchup then receive(p, p.reply.catchup) end
    d.props = p
    for _, v in pairs(d.views) do
      v.template, v.spacing = document.children.item[1], p.spacing or 0
      if v.revision ~= p.template_revision or not v.measured then
        v.revision, v.measured = p.template_revision, setmetatable({}, {__mode = "k"})
      end
      v.fields = {}
    end
    for _, src in ipairs(p.sources or {}) do d.views[src.key].fields = src.fields or {} end
  end
end

function view(env)
  if document.name ~= "kui/collection" then return document end
  collection_apply()
  local p = document.props
  if not s then return column {} end
  if s.viewport ~= env.viewport_w then env.request_frame_for("collection width") end
  s.viewport = env.viewport_w
  s.list = window(env, p)
  local cached = 0
  for _, rows in pairs(s.pages) do cached = cached + #rows end
  local hint = s.hint or (s.waiting_edit and "Waiting for the previous edit")
  local status = hint or (not s.editing and s.result or nil)
  if not connected then
    status = (s.target and "Unavailable offline" or "Offline") .. "   ·   " .. #d.queue .. " queued   ·   " .. (hint or "Reconnecting…")
  elseif s.target then
    status = "Fetching #" .. s.target .. "…"
  elseif not status and s.loading then
    status = "Loading…"
  end
  if d.rollback then status = "Database rollback · Writes paused · Outbox saved" end
  if d.disk_error then status = "Outbox storage unavailable · Keep this window open" end
  if d.unreadable then status = "Outbox unreadable · Writes paused · Check the file and restart" end
  return render(document.children.layout[1], {
    state = connected and "online" or "offline", count = number(s.count), queued = #d.queue,
    cached = cached, drawn = s.built, center = number(s.center), status = status, fields = s.fields,
    editing = s.editing and s.editing.item.id, client = p.client, clock = s.clock or 0,
  })
end

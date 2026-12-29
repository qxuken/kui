-- Installed document provider. No strings from the peer are evaluated.
-- A session has one timeline, an LRU of archive pages and a FIFO of local
-- operations. The page numbers are one-based, like the server's message IDs.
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

-- Persist operation IDs, bodies and failures, never measured card geometry.
local function checkpoint()
  if not save_outbox then return end
  local data
  if #s.queue + #s.posts > 0 then
    data = { queue = s.queue, posts = {}, sent = s.sent }
    for i, item in ipairs(s.posts) do
      data.posts[i] = { origin = item.origin, text = item.text, author = item.author, error = item.error }
    end
  end
  local ok = pcall(save_outbox, tonumber(s.session), data)
  s.disk_error = not ok
end

local function receive(p)
  if not s or s.session ~= host_session then
    local old = s
    s = { session = host_session, size = p.page_size, count = p.count, used = {}, pages = {}, tick = 0,
      queue = {}, posts = {}, draft = old and old.draft or "", number = "", center = p.count }
    if old then
      -- Never silently submit old work into a replacement room.
      s.hint = "Server restarted. Check unsent messages."
      s.posts = old.posts
      for _, post in ipairs(s.posts) do post.error = "Session ended" end
    elseif load_outbox then
      local ok, data = pcall(load_outbox, tonumber(s.session))
      if ok and data then s.posts, s.queue, s.sent = data.posts, data.queue, data.sent end
      s.disk_error = not ok
    end
    s.target = p.count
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
      -- Only a fresh tail can be a complete one-row page. A reaction
      -- receipt for an evicted page must not hide the other 63 rows.
      store(k, { r.row })
    end
  end
  -- A fresh connection can deliver the result of an operation whose
  -- original receipt was lost. Consume it only if it matches our FIFO.
  local head = s.queue[1]
  if head and r.op == head.op then
    s.sent = nil
    table.remove(s.queue, 1)
    if head.kind == "send" then
      for i, post in ipairs(s.posts) do
        if post.origin == head.op then
          if r.error then post.error = r.error else table.remove(s.posts, i) end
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
  -- A sent assignment may already be committed even if its receipt is
  -- lost. Preserve it so a subsequent inverse operation cannot vanish.
  if req.kind == "react" and req.op ~= s.sent then
    s.sent = req.op
    checkpoint()
  end
  forward({ action_id = p.on_timeline.action_id, event_slot = "timeline", timeline = req })
  env.request_frame_for("timeline request")
end

local function reacted(item, index)
  local active, pending = item.mine[index], false
  for _, q in ipairs(s.queue) do
    if q.kind == "react" and q.id == item.id and q.icon == s.props.icons[index] then
      active, pending = q.active, true
    end
  end
  local n = item.counts[index] + (active and 1 or 0) - (item.mine[index] and 1 or 0)
  return active, n, pending
end

local function submit()
  local body = s.draft:match("^%s*(.-)%s*$")
  if body == "" then return end
  if #body > 2000 then s.hint = "Message exceeds 2,000 bytes" return end
  if #s.posts >= 64 then s.hint = "Outbox full" return end
  local op = token()
  table.insert(s.posts, { origin = op, author = s.props.me, text = body })
  table.insert(s.queue, { kind = "send", op = op, text = body })
  checkpoint()
  s.draft, s.follow, s.mark = "", true, nil
  jump(s.count)
end

function on_event(msg)
  if not s or not msg.local_action then return forward(msg) end
  local k = msg.local_action
  if k == "draft" then s.draft, s.hint = msg.change.text, nil
  elseif k == "number" then s.number, s.hint = msg.change.text, nil
  elseif k == "send" then submit()
  elseif k == "jump" then
    local id = msg.id or tonumber(s.number:match("^%s*(%d+)%s*$"))
    if not id or id < 1 or id > s.count then
      s.hint = "Enter an ID from 1 to " .. s.count
    else
      s.mark = id ~= s.count and id or nil
      jump(id)
    end
  elseif k == "react" then
    local item = get(msg.id)
    if not item then return end
    local active = reacted(item, msg.index)
    local icon = s.props.icons[msg.index]
    -- Coalesce unsent changes. Leave an in-flight assignment intact.
    for i = #s.queue, 1, -1 do
      local q = s.queue[i]
      if q.kind == "react" and q.id == msg.id and q.icon == icon and q.op ~= s.sent then
        table.remove(s.queue, i)
        break
      end
    end
    if reacted(item, msg.index) == active then
      if #s.queue >= 256 then s.hint = "Outbox full" return end
      table.insert(s.queue, { kind = "react", op = token(), id = msg.id, icon = icon, active = not active })
    end
    checkpoint()
  elseif k == "edit" or k == "discard" then
    for i, post in ipairs(s.posts) do
      if post.origin == msg.op and post.error then
        if k == "edit" then
          if s.draft ~= "" then s.hint = "Clear your draft first" return end
          s.draft = post.text
        end
        table.remove(s.posts, i)
        checkpoint()
        break
      end
    end
  end
end

local ink, dim, soft, lilac = "#f0f1fa", "#a3a8bf", "#8288a5", "#b5a7ff"
local surface, panel, accent = "#191b25", "#222531", "#7561ec"
local function label(value, size, color, bold)
  return text(value, { size = size or 14, color = color or ink, bold = bold, max_lines = 1, ellipsis = true })
end
local function gap() return row { width = "grow" } end
local function button(title, msg, selected)
  return row { role = "button", label = title, height = 30, radius = 7, cross_align = "center",
    pad = { x = 12 }, bg = selected and accent or "#303344", hover_bg = selected and "#8775fc" or "#42455d",
    cursor = "pointer", on_click = msg, label(title, 13, ink, true) }
end

-- The server supplies fixed-height rows and wrapping text blocks once.
-- Resolve four known fields. Values are always literal text, including
-- message bodies which happen to look like template syntax.
local function value(spec, item, person)
  if spec.bind == "author" then return person.name end
  if spec.bind == "time" then return item.time or "Now" end
  if spec.bind == "number" then return item.id and ("#" .. item.id) or "Local" end
  if spec.bind == "text" then return item.text end
  return spec.value
end

local function fill(spec, item, person)
  local t = {}
  for k, v in pairs(spec) do
    if type(k) == "number" then t[k] = fill(v, item, person)
    elseif k ~= "bind" and k ~= "author_color" then t[k] = v end
  end
  if spec.type == "text" then
    t.value = value(spec, item, person)
    if spec.author_color then t.color = person.color end
  end
  return t
end

local function measure(env, item, width)
  -- Outer gap, vertical padding and the reaction strip.
  local h = 8 + 24 + 25
  for _, spec in ipairs(s.template) do
    h = h + 6
    if spec.type == "text" then
      h = h + math.ceil(env.measure_text(value(spec, item, s.props.people[item.author]), spec, width - 76).height)
    else
      h = h + spec.height
    end
  end
  return h + 3
end

local function card(p, item, height)
  local person = p.people[item.author]
  local tags = { height = 25, gap = 6, cross_align = "center" }
  if item.id then
    for j, icon in ipairs(p.icons) do
      local active, count, pending = reacted(item, j)
      tags[#tags + 1] = row { key = "react-" .. j, role = "button", label = icon .. " on " .. item.id,
        height = 24, pad = { x = 9 }, radius = 7, gap = 6, cross_align = "center", cursor = "pointer",
        bg = active and "#493e82" or "#303444", hover_bg = active and "#574b94" or "#40455a",
        on_click = { local_action = "react", id = item.id, index = j },
        label(icon, 14, active and "#efeaff" or lilac, true),
        label(tostring(count), 12, active and ink or dim, true),
        pending and label("·", 13, "#ffc685", true) or nil }
    end
  elseif item.error then
    tags[1] = label(item.error, 13, "#ff9d97", true)
    tags[2] = button("Edit", { local_action = "edit", op = item.origin })
    tags[3] = button("Discard", { local_action = "discard", op = item.origin })
  else
    tags[1] = label(connected and "Sending…" or "Queued offline", 12, "#ffcd90", true)
  end
  local content = { width = "grow", gap = 6 }
  for i, spec in ipairs(s.template) do content[i] = fill(spec, item, person) end
  content[#content + 1] = row(tags)
  return column { key = item.origin or tostring(item.id), width = "grow", height = height,
    row { width = "grow", height = height - 8, bg = item.id and item.id == s.mark and "#37315b"
        or item.author == p.me and "#2a2841" or panel,
      radius = 10, gap = 12, pad = { x = 14, y = 12 },
      row { width = 36, height = 36, radius = 18, main_align = "center", cross_align = "center",
        bg = person.color, label(person.avatar, 13, "#1a1b29", true) },
      column(content) } }
end

-- Window a contiguous run of cached pages. Only its rows have height
-- metadata. Reuse measurements until width or text changes. On prepend,
-- eviction or resize put the same message back under the reader's eye.
local function history(env, p, width)
  local key = "history"
  local g = env.scroll_geometry(key)
  local vh = g and g.h or env.viewport_h - 170
  local top = g and g.offset.y or 0
  local need, target = nil, s.target
  if target then
    if get(target) then
      s.center, s.target = target, nil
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
    if item.width ~= width then
      item.width = width
      item.height = measure(env, item, width)
    end
    items[#items+1], offsets[#items+1], heights[#items+1] = item, total, item.height
    total = total + item.height
  end
  for start = lo, hi, s.size do
    for _, item in ipairs(s.pages[start] or {}) do include(item) end
  end
  local latest = hi == page(s.count)
  if latest then for _, post in ipairs(s.posts) do include(post) end end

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
  if not g then env.request_frame_for("initial timeline geometry") end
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
      rows[#rows+1] = card(p, item, heights[i])
      visible = visible + 1
    end
  end
  if last and offsets[last] + heights[last] < total then
    rows[#rows+1] = column { key = "tail", height = total - offsets[last] - heights[last] }
  end
  if not need and first then
    if first <= 20 and lo > 1 then need = lo - s.size
    elseif last >= #items - 20 and not latest then need = hi + s.size end
  end
  request(env, p, need)
  s.built = visible
  s.loading = need ~= nil
  if not first then
    rows[1] = label(connected and "Fetching history…" or "History unavailable offline", 14, dim)
  end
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

local function field(key, value, placeholder, change, submit, focus)
  return edit { key = key, width = "grow", value = value, placeholder = placeholder,
    label = placeholder, size = 15, color = ink, autofocus = focus,
    on_change = { local_action = change }, on_submit = { local_action = submit } }
end

local function sidebar(p)
  local marks = {}
  for _, b in ipairs(p.bookmarks) do
    marks[#marks+1] = row { key = "jump" .. b.id, width = "grow", height = 32, radius = 6,
      hover_bg = "#282b39", pad = { x = 8 }, cross_align = "center", gap = 9,
      cursor = "pointer", role = "button", label = b.title, on_click = { local_action = "jump", id = b.id },
      label("›", 18, lilac, true), label(b.title, 14, dim) }
  end
  local cached = 0
  for _, page_rows in pairs(s.pages) do cached = cached + #page_rows end
  return column { width = 228, height = "grow", bg = "#11131c", pad = { x = 16, y = 20 }, gap = 14,
    row { height = 34, gap = 11, cross_align = "center",
      row { width = 33, height = 33, main_align = "center", cross_align = "center", bg = accent,
        radius = 10, label(p.workspace:sub(1,1), 18, ink, true) }, label(p.workspace, 19, ink, true) },
    column { height = 4 },
    row { width = "grow", height = 36, bg = "#302c4b", pad = { x = 12 }, gap = 9, radius = 7, cross_align = "center",
      label("#", 18, lilac), label(p.channel, 15, ink, true) },
    label(number(s.count) .. " messages", 13, dim),
    column { height = 6 },
    label("HISTORY", 11, soft, true),
    column { width = "grow", table.unpack(marks) },
    row { width = "grow", gap = 5, cross_align = "center", height = 38, pad = { x = 5 },
      radius = 8, bg = panel,
      field("number", s.number, "Message ID", "number", "jump", false),
      button("Go", { local_action = "jump" }) },
    column { height = "grow" },
    label("LOCAL VIEW", 11, soft, true),
    label(cached .. " cached   /   " .. s.built .. " drawn", 13, dim),
    label("F3   Network profile", 13, dim),
    label("F4   Disconnect", 13, dim),
    row { width = "grow", height = 1, bg = "#303241" },
    label(connected and "Connected" or "Offline · reconnecting", 14, connected and "#78dab6" or "#ffcb87", true),
    label("Outbox   " .. #s.queue, 13, dim) }
end

function view(env)
  if document.name ~= "kui/timeline" then return document end
  local p = document.props
  if not connected and s then s.waiting = nil end
  if not s or s.props ~= p then
    if connected then receive(p) end
    if not s then return column {} end
    s.props = p
    s.template = document.children.card
  end
  local wide = env.viewport_w >= 770
  local width = math.max(180, env.viewport_w - (wide and 228 or 0) - 36)
  local feed = history(env, p, width)
  local status = s.hint
  if not connected then
    status = "Offline   ·   " .. #s.queue .. " queued   ·   Reconnecting…"
  elseif s.target then
    status = "Fetching message #" .. s.target .. "…"
  elseif not status and s.loading then
    status = "Fetching history…"
  end
  if s.disk_error then status = "Outbox storage unavailable · Keep this window open" end
  return row { width = "grow", height = "grow", bg = surface,
    wide and sidebar(p) or nil,
    column { width = "grow", height = "grow", pad = { x = 18 }, gap = 8,
      row { width = "grow", height = 60, gap = 10, cross_align = "center",
        label("#", 22, lilac, true), label(p.channel, 20, ink, true),
        wide and width > 610 and label(p.topic, 13, dim) or nil, gap(),
        not wide and row { width = 105, field("number", s.number, "Message ID", "number", "jump", false) } or nil,
        not wide and button("Go", { local_action = "jump" }) or nil,
        button("Latest", { local_action = "jump", id = p.count }) },
      feed,
      row { width = "grow", height = 50, pad = { x = 10 }, gap = 10, radius = 10, bg = "#303344",
        cross_align = "center",
        field("composer", s.draft, "Message #" .. p.channel, "draft", "send", true),
        button("Send", { local_action = "send" }, true) },
      row { width = "grow", height = 26, cross_align = "center",
        label(status or ("Viewing #" .. number(s.center)), 12, status and "#ffcb87" or dim),
        gap(), label("Enter to send", 12, soft) }
    } }
end

-- Server half of the collection experiment. Never materialize the archive.
-- Message numbers are stable, one-based and contiguous in this room.
local archive, page_size = 1000000, 64
local people = {
  { name = "Mina Park", avatar = "MP", color = "#7dd7ce" },
  { name = "Felix Grant", avatar = "FG", color = "#afadff" },
  { name = "Jo Rivera", avatar = "JR", color = "#ffc38b" },
  { name = "Ada Ellis", avatar = "AE", color = "#f7a9cf" },
  { name = "Theo Chen", avatar = "TC", color = "#93caff" },
  { name = "You", avatar = "YO", color = "#cbf48c" },
}
local flags = { "heart", "star", "upvote" }
local render = require("view")
local subjects = { "launch poster", "wordmark", "mobile layout", "cover image", "color palette",
  "type scale", "icon set", "home page", "photo grid", "navigation", "station map", "event page" }
local phrases = {
  "I left two notes on the %s. Could we try a version with a bit more breathing room?",
  "The %s is ready for review.",
  "Good call. I’ll make the change before standup.",
  "Does anyone have the original file for the %s? The export in the shared folder still has the old logo on it.",
  "I’m comparing the %s on a couple of older screens this afternoon. The contrast looks good on my laptop, but the two darkest shades are almost identical on the projector. I’ll share some photos here after the test.",
  "Just pushed the %s to staging.\nNext up is a quick pass on the spacing.\nI’ll be around for questions.",
  "Nice work!",
  "The %s looks much better at this size. Can we keep this one?",
  "I can pick that up tomorrow.",
  "We have two directions for the %s now. I like the first for print and the second for small screens. Let’s put both in front of the team before we decide.",
}
local highlights = {
  [1] = "Welcome to Nightshift! This is the very first message in our studio archive.",
  [500000] = "Half a million messages. That’s a lot of design reviews.",
  [999996] = "The last set of prints just arrived. The blues are much closer to the proof this time.",
  [999997] = "Any chance of a photo? I’m curious how the fine lines held up on the smaller format.",
  [999998] = "They came out beautifully. We tested three stocks and the uncoated one won everyone over.\nI’ll bring the samples to the studio tomorrow morning.",
  [999999] = "I’ll put the kettle on!",
  [1000000] = "One million messages in the archive. What are we making next?",
}

-- A small directory of named collections. Each has its own ID space.
local directory = {
  { key = "studio", server = "Nightshift", title = "# studio", topic = "Design, print and works in progress",
    count = archive, samples = highlights },
  { key = "print", server = "Nightshift", title = "# print", topic = "Press checks and paper stock",
    count = 12, preload = true, samples = { [11] = "Which weight for the invites?", [12] = "Let’s order samples of both weights." } },
  { key = "lounge", server = "Nightshift", title = "# lounge", topic = "Off the clock",
    count = 25, samples = { [25] = "Coffee on the terrace at four?" } },
  { key = "proofs", server = "Nightshift", title = "Print proofs", parent = "studio", root = 999998,
    count = 3, preload = true, samples = { "Can you show the uncoated stock?", "I’ll bring that one to the review.",
      "Let's compare it side by side with the coated sheet." } },
  { key = "paper", server = "Nightshift", title = "Paper samples", parent = "print", root = 12,
    count = 2, samples = { "I have 250 and 300 gsm.", "Great. Please include a folded one too." } },
  { key = "general", server = "Orbit", title = "# general", topic = "Team updates and planning",
    count = 10, preload = true, samples = { [9] = "Our new home page just shipped.", [10] = "Ready for tomorrow’s demo?" } },
  { key = "launch", server = "Orbit", title = "# launch", topic = "Launch day coordination",
    count = 36, samples = { [36] = "Final launch checklist is in review." } },
  { key = "demo", server = "Orbit", title = "Demo plan", parent = "general", root = 10,
    count = 2, samples = { "I’ll cover navigation and offline mode.", "I can show how we resolve edits." } },
}

local function message(m, id)
  local seed = (id * 48271 + 37) % 2147483647
  local saved, change = m.posts[id], m.edits[id]
  local body = change and change.body or saved and saved.text or m.spec.samples[id] or
    string.format(phrases[seed % #phrases + 1], subjects[(seed // 113) % #subjects + 1])
  local counts = saved and { 0, 0, 0 } or { seed % 8, (seed // 17) % 5, (seed // 127) % 3 }
  local mine = m.reactions[id] or { false, false, false }
  local person = people[saved and #people or (seed // 19) % 5 + 1]
  local fields = { body = body, author = person.name, initials = person.avatar, tint = person.color,
    surface = saved and "#2a2841" or "#222531", edited = change and "edited" or "",
    time = os.date("%d %b  %H:%M", saved and saved.at or m.epoch - (m.spec.count - id) * 90) }
  for i, field in ipairs(flags) do
    fields[field], fields[field .. "s"] = mine[i], counts[i] + (mine[i] and 1 or 0)
  end
  fields.thread = m.links[id]
  return { id = id, origin = saved and saved.op, revision = change and change.revision or 0, fields = fields }
end

local function page(m, start)
  local rows = {}
  for id = start, math.min(m.count, start + page_size - 1) do
    rows[#rows + 1] = message(m, id)
  end
  return { start = start, rows = rows }
end

function init()
  local m = { rooms = {}, sources = {} }
  for _, room in ipairs(directory) do
    local parent = m.rooms[room.parent]
    if parent then parent.links[room.root] = room.key end
    m.rooms[room.key] = { spec = room, count = room.count, epoch = os.time(), links = {},
      posts = {}, accepted = {}, reactions = {}, edits = {} }
    table.insert(m.sources, { key = room.key, preload = room.preload,
      fields = { server = room.server, title = room.title, parent = room.parent,
        topic = room.topic or ("Thread in " .. parent.spec.title .. "   ·   #" .. room.root),
        placeholder = "Message " .. room.title } })
  end
  m.reply = page(m.rooms.studio, archive - page_size + 1)
  m.reply.source = "studio"
  return m
end

local function validate(body)
  if body == "/reject" then return "Rejected by the demo server" end
  if #body > 2000 or not body:find("%S") then return "Use 1–2,000 bytes of text" end
end

local function apply(m, req)
  if not m or #req.op > 80 then return end
  if req.kind == "page" and req.start > 0 and req.start <= m.count
      and (req.start - 1) % page_size == 0 then
    return page(m, req.start)
  end
  -- A receipt may have been lost. Never reapply an old edit over a newer one.
  local accepted = m.accepted[req.op]
  if accepted then return { row = message(m, accepted) } end
  if req.kind == "append" then
    local body = req.values.body or ""
    local err = validate(body)
    if err then return { error = err } end
    m.count = m.count + 1
    m.accepted[req.op] = m.count
    m.posts[m.count] = { op = req.op, text = body, at = os.time() }
    return { row = message(m, m.count) }
  end
  if req.kind ~= "set" or req.id < 1 or req.id > m.count then return end
  local id = req.id
  if req.field == "body" and type(req.value) == "string" then
    -- This demo explicitly allows editing any received row. Identity stays server-owned.
    local current = message(m, id)
    local err = validate(req.value)
    if req.base ~= current.revision then err = "Changed elsewhere. Review your edit." end
    if err then return { row = current, error = err } end
    m.edits[id] = { revision = current.revision + 1, body = req.value }
  elseif type(req.value) == "boolean" then
    local mine = m.reactions[id] or { false, false, false }
    local index
    for i, field in ipairs(flags) do if field == req.field then index = i end end
    if not index then return end
    mine[index], m.reactions[id] = req.value, mine
  else return end
  m.accepted[req.op] = id
  return { row = message(m, id) }
end

function update(msg)
  local req = msg.collection
  if not req then return end
  local key = req.source or "studio"
  local reply = apply(model.rooms[key], req) or { error = "Unknown collection or operation" }
  reply.op, reply.source = req.op, key
  model.reply = reply
end

function view()
  return render(model, people[#people], flags, archive, page_size)
end

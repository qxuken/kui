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

local function message(m, id, actor)
  local seed = (id * 48271 + 37) % 2147483647
  local saved, change = m.posts[id], m.edits[id]
  local body = change and change.body or saved and saved.text or m.spec.samples[id] or
    string.format(phrases[seed % #phrases + 1], subjects[(seed // 113) % #subjects + 1])
  local counts = saved and { 0, 0, 0 } or { seed % 8, (seed // 17) % 5, (seed // 127) % 3 }
  local votes = m.reactions[id] or {}
  for _, choice in pairs(votes) do
    for i, active in ipairs(choice) do if active then counts[i] = counts[i] + 1 end end
  end
  local mine = votes[actor] or { false, false, false }
  local person = people[(seed // 19) % 5 + 1]
  if saved then
    person = saved.actor == actor and people[#people] or
      { name = saved.actor, avatar = saved.actor:sub(1, 2), color = "#9bd6ff" }
  end
  local fields = { body = body, author = person.name, initials = person.avatar, tint = person.color,
    surface = saved and saved.actor == actor and "#2a2841" or "#222531", edited = change and ("r" .. change.revision .. " · " .. change.actor) or "r0",
    time = os.date("%d %b  %H:%M", saved and saved.at or m.epoch - (m.spec.count - id) * 90) }
  for i, field in ipairs(flags) do
    fields[field], fields[field .. "s"] = mine[i], counts[i]
  end
  fields.thread = m.links[id]
  return { id = id, origin = saved and saved.op, revision = change and change.revision or 0, fields = fields }
end

local function page(m, start, actor)
  local rows = {}
  for id = start, math.min(m.count, start + page_size - 1) do
    rows[#rows + 1] = message(m, id, actor)
  end
  return { start = start, rows = rows, version = m.clock }
end

local journal = kui and kui.operations and kui.operations.epoch and kui.operations
local restore
function init()
  local m = { rooms = {}, sources = {} }
  for _, room in ipairs(directory) do
    local parent = m.rooms[room.parent]
    if parent then parent.links[room.root] = room.key end
    m.rooms[room.key] = { spec = room, count = room.count, epoch = os.time(), links = {},
      posts = {}, receipts = {}, reactions = {}, edits = {}, clock = 0, history = {} }
    table.insert(m.sources, { key = room.key, preload = room.preload,
      fields = { server = room.server, title = room.title, parent = room.parent,
        topic = room.topic or ("Thread in " .. parent.spec.title .. "   ·   #" .. room.root),
        placeholder = "Message " .. room.title } })
  end
  restore(m)
  m.reply = page(m.rooms.studio, (m.rooms.studio.count-1)//page_size*page_size+1, "Local")
  m.reply.source = "studio"
  return m
end

local function validate(body)
  if body == "/reject" then return "Rejected by the demo server" end
  if #body > 2000 or not body:find("%S") then return "Use 1–2,000 bytes of text" end
end

local function write(m, actor, req)
  if req.kind == "append" then
    local body = req.values.body or ""
    local err = validate(body)
    if err then return nil, err end
    m.count = m.count + 1
    m.posts[m.count] = { op = req.op, text = body, at = os.time(), actor = actor }
    return m.count
  end
  local id = req.id
  if req.kind ~= "set" or id < 1 or id > m.count then return nil, "Unknown row" end
  if req.field == "body" and type(req.value) == "string" then
    -- The demo lets both writers replace any body. Votes never invalidate a body.
    local current = m.edits[id] and m.edits[id].revision or 0
    if req.base ~= current then return id, "Changed elsewhere" end
    local err = validate(req.value)
    if err then return id, err end
    m.edits[id] = { revision = current + 1, body = req.value, actor = actor }
  elseif type(req.value) == "boolean" then
    local index
    for i, field in ipairs(flags) do if field == req.field then index = i end end
    if not index then return id, "Unknown flag" end
    local votes = m.reactions[id] or {}
    local mine = votes[actor] or { false, false, false }
    mine[index] = req.value
    votes[actor], m.reactions[id] = mine, votes
  else return id, "Unknown field" end
  return id
end

local function start_of(id)
  return ((id-1) // page_size) * page_size + 1
end

-- Resume a peer's cached windows from their last installed cursor. Rebuild
-- just those pages if the changed-ID ring no longer covers the gap.
local retention = 128
local function watch(m, actor, req)
  if #req.starts > 6 then return { error = "Too many windows" } end
  local wanted = { [start_of(m.count)] = true }
  for _, start in ipairs(req.starts) do
    if start > 0 and start <= m.count and start_of(start) == start then wanted[start] = true end
  end
  local r = { clock = m.clock }
  if req.since > m.clock or m.clock - req.since > retention then
    r.pages = {}
    for start in pairs(wanted) do table.insert(r.pages, page(m, start, actor)) end
  elseif req.since < m.clock then
    local changed = {}
    for seq = req.since + 1, m.clock do
      local id = m.history[seq % retention]
      if id and wanted[start_of(id)] then changed[id] = true end
    end
    local ids = {}
    for id in pairs(changed) do table.insert(ids, id) end
    table.sort(ids)
    r.changes = {}
    for _, id in ipairs(ids) do table.insert(r.changes, message(m, id, actor)) end
  end
  return r
end

-- The journal is authoritative. Compute the decision against a small overlay
-- first, so a failed append cannot leak an uncommitted row or reaction.
local function draft(m, actor, req)
  local votes = {}
  if req.id then
    local choices = {}
    for who, old in pairs(m.reactions[req.id] or {}) do
      choices[who] = who == actor and {table.unpack(old)} or old
    end
    votes[req.id] = choices
  end
  return { count = m.count, posts = {}, reactions = votes,
    edits = setmetatable({}, {__index=m.edits}) }
end

local function equivalent(a,b)
  return a.kind == b.kind and a.id == b.id and a.field == b.field and a.value == b.value
    and a.base == b.base and (a.values or {}).body == (b.values or {}).body
end

local function outcome(m, actor, req, replay)
  local ledger = m.receipts[actor] or {}
  m.receipts[actor] = ledger
  local prior = ledger[req.op]
  local scope = "chat/" .. m.spec.key
  if journal and not replay then
    local head,floor,rollback = journal.position()
    if rollback then return {unknown="rollback"} end
    local intent,decision = journal.find(scope,actor,req.op)
    if decision then
      prior = {intent=kui.json.decode(intent),receipt=kui.json.decode(decision)}
    else
      -- An ID is stamped once, before first send. Legacy IDs predate pruning.
      local issued = tonumber(req.op:match("^(%d+)%.") or "0")
      if issued < floor or issued > head then
        return {unknown="expired",error="Receipt expired. Check before resending."}
      end
    end
  end
  local receipt = prior and prior.receipt
  local changed = false
  if prior and req.kind ~= "recover" and not equivalent(prior.intent, req) then
    return {error="Operation ID reused with different input", mismatch=true, receipt=prior.receipt}
  end
  if not receipt then
    if req.kind == "recover" then return { missing = true, status="unseen" } end
    local staged = draft(m,actor,req)
    local id, err = write(staged, actor, req)
    receipt = replay or { op=req.op, actor=actor, scope=scope, at=os.time(), id=id,
      decision=err and "rejected" or "accepted", error=err, clock=m.clock+(err and 0 or 1),
      revision=id and staged.edits[id] and staged.edits[id].revision or 0 }
    if replay then
      assert(receipt.id == id and receipt.error == err and receipt.clock == m.clock+(err and 0 or 1),
        "journal replay diverged")
    end
    if journal then
      -- Persist the resulting row separately from the short-lived decision.
      local row
      if not err then
        if staged.posts[id] then staged.posts[id].at = receipt.at end
        row = kui.json.encode({ source=m.spec.key, id=id, clock=receipt.clock,
          post=staged.posts[id] or m.posts[id], edit=staged.edits[id],
          reactions=staged.reactions[id] or m.reactions[id] })
      end
      local decision
      if not replay then decision=kui.json.encode(receipt) end
      journal.append(scope,actor,req.op,kui.json.encode(req),decision,id,row)
    end
    if not err then
      changed = true
      if req.kind == "append" then
        staged.posts[id].at = receipt.at
        m.posts[id],m.count = staged.posts[id],id
      elseif req.field == "body" then m.edits[id] = staged.edits[id]
      else m.reactions[id] = staged.reactions[id] end
      m.clock = receipt.clock
      m.history[m.clock % retention] = id
    end
    if not journal then ledger[req.op] = {intent=req,receipt=receipt} end
  end
  return {receipt=receipt, changed=changed, error=receipt.error,
    row=receipt.id and message(m,receipt.id,actor)}
end

restore = function(m)
  if not journal then return end
  m.journal = journal.epoch
  for _,event in ipairs(journal.events) do
    local source = event.scope:match("^chat/(.+)$")
    if source then
      local req = kui.json.decode(event.intent)
      assert(req.op == event.op)
      outcome(assert(m.rooms[source]),event.actor,req,kui.json.decode(event.receipt))
    end
  end
  journal.events = nil
  for _,room in pairs(m.rooms) do room.history={} end
  for _,data in ipairs(journal.start()) do
    local row=kui.json.decode(data)
    local room=assert(m.rooms[row.source])
    local id=row.id
    room.posts[id],room.edits[id],room.reactions[id]=row.post,row.edit,row.reactions
    room.count,room.clock=math.max(room.count,id),math.max(room.clock,row.clock)
    -- Only the last change per row matters when refreshing a page.
    local index=row.clock % retention
    if not room.history[index] or room.history[index].clock<row.clock then
      room.history[index]={clock=row.clock,id=id}
    end
  end
  for _,room in pairs(m.rooms) do
    for index,entry in pairs(room.history) do
      room.history[index]=entry.clock>room.clock-retention and entry.id or nil
    end
  end
end

-- Called on the runner thread. The adapter supplies the connection's demo
-- identity separately from the validated request and routes replies privately.
function collection_exchange(actor, req)
  local key = req.source or "studio"
  local m, r = model.rooms[key]
  if not m or (req.op and #req.op > 80) then
    r = { error = "Unknown collection or operation" }
  elseif req.kind == "initial" then
    r = page(m, start_of(m.count), actor)
  elseif req.kind == "watch" then
    r = watch(m, actor, req)
  elseif req.kind == "page" then
    if req.start > 0 and req.start <= m.count and start_of(req.start) == req.start then
      r = page(m, req.start, actor)
    else r = { error = "Unknown page" } end
  else
    r = outcome(m, actor, req)
  end
  if journal then
    r.head,r.floor,r.rollback=journal.position()
  end
  r.op, r.source, r.client, r.count, r.counts = req.op, key, actor, model.rooms.studio.count, {}
  for k, room in pairs(model.rooms) do r.counts[k] = room.count end
  return r
end

function update(msg)
  if msg.collection then model.reply = collection_exchange("Local", msg.collection) end
end

function view()
  return render(model, people[#people], flags, archive, page_size)
end

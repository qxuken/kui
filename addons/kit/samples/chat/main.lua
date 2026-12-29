-- Server half of the timeline experiment. Never materialize the archive.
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
local icons = { "♥", "★", "+" }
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

local function message(m, id)
  local seed = (id * 48271 + 37) % 2147483647
  local saved = m.posts[id]
  local body = saved and saved.text or highlights[id] or
    string.format(phrases[seed % #phrases + 1], subjects[(seed // 113) % #subjects + 1])
  local counts = saved and { 0, 0, 0 } or { seed % 8, (seed // 17) % 5, (seed // 127) % 3 }
  local mine = m.reactions[id] or { false, false, false }
  for i, active in ipairs(mine) do if active then counts[i] = counts[i] + 1 end end
  return { id = id, text = body, author = saved and #people or (seed // 19) % 5 + 1,
    time = os.date("%d %b  %H:%M", saved and saved.at or m.epoch - (archive - id) * 90),
    counts = counts, mine = mine, origin = saved and saved.op }
end

local function page(m, start)
  local rows = {}
  for id = start, math.min(m.count, start + page_size - 1) do
    rows[#rows + 1] = message(m, id)
  end
  return { start = start, rows = rows }
end

function init()
  local m = { count = archive, epoch = os.time(), posts = {}, accepted = {}, reactions = {} }
  m.reply = page(m, archive - page_size + 1)
  return m
end

function update(msg)
  local m, req = model, msg.timeline
  if not req or #req.op > 80 then return end
  local reply
  if req.kind == "page" and req.start > 0 and req.start <= m.count
      and (req.start - 1) % page_size == 0 then
    reply = page(m, req.start)
  elseif req.kind == "send" then
    -- A cut may lose the receipt after the append has committed.
    local id = m.accepted[req.op]
    if not id then
      if req.text == "/reject" then
        reply = { error = "Rejected by the demo server" }
      elseif #req.text > 2000 or not req.text:find("%S") then
        reply = { error = "Use 1–2,000 bytes of text" }
      else
        id = m.count + 1
        m.count = id
        m.accepted[req.op] = id
        m.posts[id] = { op = req.op, text = req.text, at = os.time() }
      end
    end
    if id then reply = { row = message(m, id) } end
  elseif req.kind == "react" and req.id >= 1 and req.id <= m.count then
    for i, icon in ipairs(icons) do
      if req.icon == icon then
        local mine = m.reactions[req.id] or { false, false, false }
        mine[i] = req.active -- assignment makes retries idempotent
        m.reactions[req.id] = mine
        reply = { row = message(m, req.id) }
      end
    end
  end
  m.reply = reply or { error = "Unknown message or reaction" }
  m.reply.op = req.op
end

function view()
  return component("kui/timeline", {
    key = "studio", workspace = "Nightshift", channel = "studio", topic = "Design, print and works in progress",
    count = model.count, page_size = page_size, people = people, me = #people, icons = icons,
    bookmarks = { { title = "First message", id = 1 }, { title = "Halfway", id = 500000 },
      { title = "One million", id = archive } },
    reply = model.reply, on_timeline = { kind = "timeline" },
  }, {
    -- One declarative card for both local inserts and confirmed rows.
    -- Field names are data lookups, never expressions or code.
    card = {
      row { width = "grow", height = 18, cross_align = "center", gap = 10,
        text("", { bind = "author", author_color = true, size = 14, bold = true }),
        text("", { bind = "time", size = 12, color = "#a3a8bf" }),
        row { width = "grow" },
        text("", { bind = "number", size = 12, color = "#8288a5" }),
      },
      text("", { bind = "text", size = 15, color = "#dde0eb", wrap = "word" }),
    }
  })
end

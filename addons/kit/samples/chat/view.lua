-- Only the host knows what a message looks like and which fields are votes.
local ink, dim, soft, lilac = "#f0f1fa", "#a3a8bf", "#8288a5", "#b5a7ff"
local panel, accent = "#222531", "#7561ec"
local send, go = { kind = "append" }, { kind = "jump", field = "number" }
local function label(value, size, color, bold, opts)
  local t = opts or {}
  t.size, t.color, t.bold, t.max_lines, t.ellipsis = size or 14, color or ink, bold, 1, true
  return text(value, t)
end
local function gap() return row { width = "grow" } end
local function button(title, intent, primary, form)
  return row { form = form, role = "button", label = title, height = 30, radius = 7, cross_align = "center",
    pad = { x = 12 }, bg = primary and accent or "#303344", hover_bg = primary and "#8775fc" or "#42455d",
    cursor = "pointer", activate = intent, label(title, 13, ink, true) }
end

local function card(flags)
  local icons = { "♥", "★", "+" }
  local votes = { conflict = false, show = "confirmed", height = 26, gap = 6, cross_align = "center" }
  for i, field in ipairs(flags) do
    votes[i] = row { key = field, role = "button", label = icons[i] .. " on", height = 24,
      pad = { x = 9 }, radius = 7, gap = 6, cross_align = "center", cursor = "pointer",
      bg = "#303444", flag = field, active_bg = "#493e82", hover_bg = "#40455a",
      activate = { kind = "toggle", field = field },
      label(icons[i], 14, lilac, true, { flag = field, active_color = ink }),
      label("", 12, dim, true, { bind = field .. "s", flag = field, active_color = ink }),
      label("·", 13, "#ffc685", true, { pending = field }) }
  end
  return row { width = "grow", bind_bg = "surface", focus_bg = "#37315b",
    radius = 10, gap = 12, pad = { x = 14, y = 12 },
    row { width = 36, height = 36, radius = 18, main_align = "center", cross_align = "center",
      bind_bg = "tint", label("", 13, "#1a1b29", true, { bind = "initials" }) },
    column { width = "grow", gap = 6,
      row { width = "grow", height = 18, cross_align = "center", gap = 10,
        label("", 14, ink, true, { bind = "author", bind_color = "tint" }),
        label("", 12, dim, false, { bind = "time" }),
        label("", 11, soft, false, { bind = "edited" }),
        label("Saving…", 11, "#ffcb87", false, { pending = "body" }), gap(),
        label("Local", 12, soft, false, { metric = "id", prefix = "#" }) },
      text("", { bind = "body", size = 15, color = "#dde0eb", wrap = "word" }),
      text("", { metric = "attempt", prefix = "Your edit   ·   ", conflict = true, size = 14,
        color = "#ffcb87", wrap = "word" }),
      row { height = 30, gap = 6, cross_align = "center",
        row(votes),
        row { conflict = true, gap = 6, height = 30, cross_align = "center",
          button("Review", { kind = "edit", field = "body" }, true),
          button("Keep theirs", { kind = "discard" }) },
        row { show = "confirmed", conflict = false, height = 30, gap = 6, cross_align = "center",
          button("Edit", { kind = "edit", field = "body" }),
          button("Thread", { kind = "select", field = "thread" }),
          label("", 12, "#ff9d97", false, { metric = "error" }) },
        label("Sending…", 12, "#ffcd90", true, { show = "pending" }),
        label("Queued offline", 12, "#ffcd90", true, { show = "queued" }),
        row { show = "failed", height = 30, gap = 6, cross_align = "center",
          label("", 13, "#ff9d97", true, { metric = "error" }),
          button("Edit", { kind = "edit" }), button("Discard", { kind = "discard" }) } } } }
end

local function search(compact)
  return row { width = compact and 180 or "grow", gap = 5, cross_align = "center", height = 38,
    max_view = compact and 770 or nil, pad = { x = 5 }, radius = 8, bg = panel,
    row { editor = "number", placeholder = "Message ID", label = "Message ID", size = 15, color = ink, activate = go },
    button("Go", go) }
end
local function bookmark(title, index)
  return row { width = "grow", height = 32, radius = 6, hover_bg = "#282b39", pad = { x = 8 }, gap = 9,
    cross_align = "center", cursor = "pointer", role = "button", label = title,
    activate = { kind = "jump", index = index }, label("›", 18, lilac, true), label(title, 14, dim) }
end
local function destination(src)
  local name = src.fields.title
  return row { width = "grow", height = 31, gap = 8, cross_align = "center", pad = { x = 10 },
    role = "button", label = name, cursor = "pointer", radius = 7, hover_bg = "#292b3c",
    active_bg = "#353251", activate = { kind = "select", key = src.key },
    label(name, 14, ink, false), gap(),
    label("", 12, lilac, true, { metric = "badge", source = src.key }) }
end

local function section(m, name)
  local scope, channels, threads = {}, { width = "grow", gap = 2 }, { width = "grow", gap = 2 }
  for _, src in ipairs(m.sources) do
    if src.fields.server == name then
      scope[src.key] = true
      local list = src.fields.parent and threads or channels
      list[#list+1] = destination(src)
    end
  end
  return column { scope = scope, width = "grow", gap = 8,
    label(name:upper() .. "   /   CHANNELS", 11, soft, true),
    column(channels), column { height = 2 }, label("THREADS", 11, soft, true), column(threads) }
end

local function sidebar(m, archive)
  return column { min_view = 740, width = 246, height = "grow", bg = "#11131c", pad = { x = 15, y = 16 }, gap = 10,
    row { height = 30, gap = 9, cross_align = "center", label("Servers", 18, ink, true),
      gap(), label("", 13, lilac, true, { metric = "queued", prefix = "Outbox   " }) },
    row { height = 34, gap = 7, cross_align = "center",
      button("Nightshift", { kind = "select", key = "studio" }),
      button("Orbit", { kind = "select", key = "general" }) },
    section(m, "Nightshift"), section(m, "Orbit"),
    row { width = "grow", height = 1, bg = "#303241" },
    label("", 13, dim, false, { metric = "count", suffix = " messages" }),
    column { width = "grow", scope = { studio = true },
      bookmark("First message", 1), bookmark("Halfway", archive // 2), bookmark("One million", archive) },
    search(false), column { height = "grow" },
    label("•   Cached     ↓   Fetch on open", 12, soft),
    row { gap = 5, label("", 13, dim, false, { metric = "cached", suffix = " cached  /" }),
      label("", 13, dim, false, { metric = "drawn", suffix = " drawn" }) },
    label("F3   Network     F4   Disconnect", 13, dim),
    label("Connected", 14, "#78dab6", true, { show = "online" }),
    label("Offline · reconnecting", 14, "#ffcb87", true, { show = "offline" }) }
end

local function compact(m)
  local links = { max_view = 740, width = "grow", height = 38, gap = 6, scroll_x = true }
  for _, src in ipairs(m.sources) do
    local b = button(src.fields.title, {kind = "select", key = src.key})
    b.active_bg = accent
    links[#links+1] = b
  end
  return row(links)
end

local function layout(m, archive)
  return row { width = "grow", height = "grow", bg = "#191b25", sidebar(m, archive),
    column { width = "grow", height = "grow", pad = { x = 18 }, gap = 8,
      row { width = "grow", height = 52, gap = 10, cross_align = "center",
        button("Back", { kind = "select", field = "parent" }),
        label("", 19, ink, true, { bind = "title" }),
        label("", 13, dim, false, { bind = "topic", min_view = 1040 }),
        gap(), label("", 14, lilac, true, { metric = "client" }),
        label("", 12, soft, false, { metric = "clock", prefix = "v" }), button("Latest", { kind = "jump", index = "last" }) },
      compact(m),
      column { slot = "items" },
      row { width = "grow", height = 50, pad = { x = 10 }, gap = 10, radius = 10, bg = "#303344",
        cross_align = "center",
        label("", 13, lilac, true, { metric = "editing", prefix = "Editing #", form = "edit" }),
        row { editor = "body", bind_placeholder = "placeholder",
          size = 15, color = ink, autofocus = true, activate = send },
        button("Cancel", { kind = "cancel" }, false, "edit"),
        button("Save", send, true, "edit"), button("Send", send, true, "new") },
      row { width = "grow", height = 26, gap = 12, cross_align = "center",
        label("", 12, "#ffcb87", false, { metric = "status" }),
        label("", 12, soft, false, { metric = "center", prefix = "Viewing #", show = "online" }),
        gap(), label("Enter to save", 12, soft, false, { form = "edit" }),
        label("Enter to send", 12, soft, false, { form = "new" }) } } }
end

return function(m, me, flags, archive, page_size)
  local toggles, counts = {}, {}
  for _, name in ipairs(flags) do toggles[name] = { tally = name .. "s" } end
  for key, room in pairs(m.rooms) do counts[key] = room.count end
  return component("kui/collection", {
    shared = true, journal = m.journal, key = "nightshift", initial = "studio", sources = m.sources, counts = counts,
    count = counts.studio, page_size = page_size, spacing = 8, editable = { body = true },
    flags = toggles, append = { inputs = { body = { required = true, max_bytes = 2000 } },
      defaults = { author = me.name, initials = me.avatar, tint = me.color, time = "Now", surface = "#2a2841" } },
    reply = m.reply, on_collection = { kind = "studio" },
  }, { layout = { layout(m, archive) }, item = { card(flags) } })
end

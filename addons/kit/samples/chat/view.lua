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
local function button(title, intent, primary)
  return row { role = "button", label = title, height = 30, radius = 7, cross_align = "center",
    pad = { x = 12 }, bg = primary and accent or "#303344", hover_bg = primary and "#8775fc" or "#42455d",
    cursor = "pointer", activate = intent, label(title, 13, ink, true) }
end

local function card(flags)
  local icons = { "♥", "★", "+" }
  local votes = { show = "confirmed", height = 26, gap = 6, cross_align = "center" }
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
        label("", 12, dim, false, { bind = "time" }), gap(),
        label("Local", 12, soft, false, { metric = "id", prefix = "#" }) },
      text("", { bind = "body", size = 15, color = "#dde0eb", wrap = "word" }),
      row { height = 30, gap = 6, cross_align = "center",
        row(votes),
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
local function sidebar(archive)
  return column { min_view = 770, width = 228, height = "grow", bg = "#11131c", pad = { x = 16, y = 20 }, gap = 14,
    row { height = 34, gap = 11, cross_align = "center",
      row { width = 33, height = 33, radius = 10, bg = accent, main_align = "center", cross_align = "center",
        label("N", 18, ink, true) }, label("Nightshift", 19, ink, true) },
    column { height = 4 },
    row { width = "grow", height = 36, bg = "#302c4b", pad = { x = 12 }, gap = 9, radius = 7, cross_align = "center",
      label("#", 18, lilac), label("studio", 15, ink, true) },
    label("", 13, dim, false, { metric = "count", suffix = " messages" }),
    column { height = 6 }, label("HISTORY", 11, soft, true),
    column { width = "grow", bookmark("First message", 1), bookmark("Halfway", archive // 2),
      bookmark("One million", archive) }, search(false), column { height = "grow" },
    label("LOCAL VIEW", 11, soft, true),
    row { gap = 5, label("", 13, dim, false, { metric = "cached", suffix = " cached  /" }),
      label("", 13, dim, false, { metric = "drawn", suffix = " drawn" }) },
    label("F3   Network profile", 13, dim), label("F4   Disconnect", 13, dim),
    row { width = "grow", height = 1, bg = "#303241" },
    label("Connected", 14, "#78dab6", true, { show = "online" }),
    label("Offline · reconnecting", 14, "#ffcb87", true, { show = "offline" }),
    label("", 13, dim, false, { metric = "queued", prefix = "Outbox   " }) }
end
local function layout(archive)
  return row { width = "grow", height = "grow", bg = "#191b25", sidebar(archive),
    column { width = "grow", height = "grow", pad = { x = 18 }, gap = 8,
      row { width = "grow", height = 60, gap = 10, cross_align = "center",
        label("#", 22, lilac, true), label("studio", 20, ink, true),
        label("Design, print and works in progress", 13, dim, false, { min_view = 875 }),
        gap(), search(true), button("Latest", { kind = "jump", index = "last" }) },
      column { slot = "items" },
      row { width = "grow", height = 50, pad = { x = 10 }, gap = 10, radius = 10, bg = "#303344",
        cross_align = "center",
        row { editor = "body", placeholder = "Message #studio", label = "Message #studio",
          size = 15, color = ink, autofocus = true, activate = send }, button("Send", send, true) },
      row { width = "grow", height = 26, gap = 12, cross_align = "center",
        label("", 12, "#ffcb87", false, { metric = "status" }),
        label("", 12, soft, false, { metric = "center", prefix = "Viewing #", show = "online" }),
        gap(), label("Enter to send", 12, soft) } } }
end

return function(m, me, flags, archive, page_size)
  local toggles = {}
  for _, name in ipairs(flags) do toggles[name] = { tally = name .. "s" } end
  return component("kui/collection", {
    key = "studio", count = m.count, page_size = page_size, spacing = 8,
    flags = toggles, append = { inputs = { body = { required = true, max_bytes = 2000 } },
      defaults = { author = me.name, initials = me.avatar, tint = me.color, time = "Now", surface = "#2a2841" } },
    reply = m.reply, on_collection = { kind = "studio" },
  }, { layout = { layout(archive) }, item = { card(flags) } })
end

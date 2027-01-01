local kit = require("kit.ui")
local ink, muted, line = "#182934", "#5f707b", "#e0e7e9"
local green, navy, mint = "#00765e", "#122831", "#72ebbc"

local function label(s, size, color, bold, mono)
  return text(s, { family = mono and "$kitData" or "$kitUi", size = size or 14,
    color = color or ink, bold = bold, max_lines = 1, ellipsis = true })
end
local function gap() return row { width = "grow" } end
local function rule() return row { width = "grow", height = 1, bg = line } end

-- Only these setters are safe to replay. A scan or a file open is a command.
local function setting(key)
  return { kind = "set", key = key, remote_draft = true }
end

local function segments(m, key, name, values, suffix)
  local options = {}
  for _, v in ipairs(values) do
    options[#options + 1] = { value = v, label = v .. suffix }
  end
  return row { width = "grow", cross_align = "center", height = 34,
    label(name), gap(),
    kit.segmented({ key = key, label = name, options = options, value = m[key], on_change = setting(key) }) }
end

local function settings(m)
  return column { key = "settings", width = "grow", height = 344, radius = 10,
    bg = "#ffffff", pad = 18, gap = 11, border = { w = 1, color = line },
    row { width = "grow", height = 30, cross_align = "center",
      label("File monitor", 18, ink, true), gap(),
      kit.switch({ key = "enabled", label = "Auto scan", on = m.enabled, on_toggle = setting("enabled") }) },
    rule(),
    row { width = "grow", height = 32, cross_align = "center",
      label("Server name"), gap(),
      kit.text_field({ key = "name", value = m.name, width = 192, mono = true, label = "Server name",
        hide_label = true, on_change = setting("name") }) },
    segments(m, "interval", "Scan every", { "1", "3", "5" }, " s"),
    segments(m, "batch", "Files per scan", { "1", "2", "4", "8" }, ""),
    label(m.error or "Try 8 files to see the host reject a change.", 13, m.error and "#ae3925" or muted, m.error ~= nil),
    column { height = "grow" },
    column { width = "grow", pad = 11, gap = 5, bg = "#edf7f3", radius = 6,
      label("ON SERVER     /     REV " .. m.revision, 11, green, true, true),
      label((m.enabled and "Running" or "Paused") .. "   ·   " .. m.interval .. " s   ·   " .. m.batch ..
        (m.batch == "1" and " file" or " files") .. "   ·   " .. m.name, 13, ink, true) },
  }
end

local function browse(dir, file)
  return { kind = "browse", dir = dir, file = file }
end

local function files(m)
  local list = {}
  local parent = m.dir:match("^(.-)[^/]+/$") or ""
  if m.file then
    list[1] = column { width = "grow", pad = 12, bg = "#f4f7f8", radius = 6,
      text(m.preview, { size = 13, color = ink, family = "$kitData", wrap = "word", selectable = true }) }
  else
    for _, entry in ipairs(m.entries) do
      local name = entry.name
      list[#list + 1] = row { key = m.dir .. name, width = "grow", height = 39,
        role = "button", label = name, hover_bg = "#eaf3f2", cursor = "pointer",
        cross_align = "center", pad = { x = 8 }, gap = 10, radius = 5,
        on_click = entry.dir and browse(m.dir .. name .. "/") or browse(m.dir, name),
        row { width = 42, height = 20, bg = entry.dir and "#d9f4e9" or "#e8edef",
          radius = 4, main_align = "center", cross_align = "center",
          label(entry.dir and "DIR" or (name:match("%.(.+)$") or "FILE"):upper(), 11, entry.dir and green or muted, true, true) },
        label(name, 14, ink, entry.dir), gap(),
        label(entry.dir and "›" or entry.bytes .. " B", entry.dir and 19 or 12, muted, false, true) }
    end
  end
  return column { key = "files", width = "grow", height = 344, bg = "#ffffff", radius = 10,
    border = { w = 1, color = line }, pad = 18, gap = 11,
    row { width = "grow", height = 30, cross_align = "center", gap = 10,
      label("Server files", 18, ink, true), gap(),
      label("Read only", 12, muted),
      kit.button({ key = "refresh", label = "Refresh", variant = "ghost", on_press = browse(m.dir, m.file) }) },
    rule(),
    row { width = "grow", height = 30, cross_align = "center", gap = 10,
      kit.button({ key = "up", label = "Up", disabled = m.dir == "" and not m.file,
        on_press = browse(m.file and m.dir or parent) }),
      label("/" .. m.dir .. (m.file or ""), 13, green, true, true) },
    column { key = "dir:" .. m.dir .. (m.file or ""), width = "grow", height = "grow",
      scroll_y = true, gap = 1, table.unpack(list) },
    label(m.file and "File preview" or #m.entries .. " entries", 12, muted) }
end

local colors = { SET = "#ffcf82", READ = mint, DENY = "#ff9987", OPEN = "#99caff", BOOT = "#ccadff" }
local function logs(m)
  local rows = {}
  for i, e in ipairs(m.events) do
    rows[i] = row { key = "log-" .. e.id, width = "grow", height = 25, cross_align = "center", gap = 16,
      label(e.time, 12, "#90aab5", false, true), label(e.tag, 12, colors[e.tag], true, true),
      label(e.line, 13, "#e0ecf0", false, true) }
  end
  return column { key = "logs", width = "grow", height = "grow", min_height = 158,
    bg = navy, radius = 10, pad = { x = 20, y = 14 }, gap = 10,
    row { width = "grow", cross_align = "center", gap = 12,
      label("Activity log", 17, "#ffffff", true), label("Newest first", 12, "#a1b9c1"), gap(),
      label(m.serial .. " events", 12, "#a1b9c1", false, true) },
    row { height = 1, width = "grow", bg = "#334a53" },
    column { key = "events", width = "grow", height = "grow", scroll_y = true, table.unpack(rows) } }
end

return function(m)
  return column { width = "grow", height = "grow", bg = "#eef2f4", window_title = "Harbor",
    kit.settings({ skin = "neutral", appearance = "light", roles = { accent = "#00765e" } }),
    row { width = "grow", height = 60, cross_align = "center", bg = navy, gap = 16, pad = { x = 22 },
      label("Harbor", 22, mint, true), label("/", 18, "#76919b"),
      label(m.name ~= "" and m.name or "Unnamed server", 16, "#ffffff", true, true),
      label(m.enabled and "Monitoring" or "Paused", 13, m.enabled and mint or "#ffcf82", true),
      gap(), label(m.scans .. (m.scans == 1 and " scan" or " scans"), 13, "#c7dce1", false, true),
      kit.button({ key = "scan", label = "Scan now", on_press = { kind = "scan" } }) },
    column { width = "grow", height = "grow", scroll_y = true, pad = 16, gap = 14,
      row { width = "grow", gap = 14,
        when = { { width = { below = 810, band = 10 }, dir = "column" } },
        settings(m), files(m) },
      logs(m) },
    row { width = "grow", height = 32, bg = "#ffffff", cross_align = "center", pad = { x = 20 }, gap = 22,
      label("F3   Network", 12, muted, true), label("F4   Disconnect", 12, muted, true),
      label("F5   Toggle prediction", 12, muted, true), gap(),
      label("Temporary workspace", 12, muted) } }
end

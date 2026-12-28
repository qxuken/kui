-- The runner's layout scratchpad. Input is data. The preview calls the
-- primitives directly, and the exported program contains quoted labels.
local kit = require("kit.ui")

local M = {}

function M.new()
  return { axis = "row", gap = 12, minimum = 180, labels = "Mercury\nVenus\nEarth\nMars\nJupiter\nSaturn" }
end

local function items(p)
  if #p.labels > 1024 then return nil, "Use at most 1,024 bytes of text." end
  local labels = {}
  for line in p.labels:gmatch("[^\r\n]+") do
    labels[#labels + 1] = line
  end
  if #labels == 0 or #labels > 12 then return nil, "Enter between 1 and 12 nonempty lines." end
  return labels
end

-- The preview and source share the layout, dimensions and strings. Only
-- these two constructors and integer properties can appear as Lua syntax.
local function example(p)
  local labels, err = items(p)
  if not labels then return nil, err end
  local horizontal = p.axis == "row"
  local layout = { width = "grow", gap = p.gap, pad = 12, bg = 0xe8effaff, radius = 10 }
  local options = string.format('width = "grow", gap = %d, pad = 12, bg = 0xe8effaff, radius = 10', p.gap)
  if horizontal then
    layout.min_column, layout.cross_gap = p.minimum, p.gap
    options = options .. string.format(',\n    min_column = %d, cross_gap = %d', p.minimum, p.gap)
  end
  local quoted = {}
  for i, label in ipairs(labels) do
    quoted[i] = string.format("%q", label)
    layout[i] = column { width = "grow", pad = 12, bg = 0x21487aff, radius = 6,
      text(label, { size = 15, color = 0xffffffff, wrap = "glyph" }) }
  end
  local source = string.format([[local labels = { %s }

function view()
  local boxes = {
    %s,
  }
  for i, label in ipairs(labels) do
    boxes[i] = column { width = "grow", pad = 12, bg = 0x21487aff, radius = 6,
      text(label, { size = 15, color = 0xffffffff, wrap = "glyph" }) }
  end
  return %s(boxes)
end
]], table.concat(quoted, ", "), options, horizontal and "row" or "column")
  return source, horizontal and row(layout) or column(layout)
end

-- The folder chooser answers asynchronously. Keep exactly the revision
-- the user saw on Save. An unsolicited files event must never write a file.
local function choose(p)
  if p.pending then return end
  local source, err = example(p)
  if not source then p.status = err; return end
  p.pending, p.status = source, nil
  kui.next_frame(function(env)
    if not env.request_files({ mode = "folder", title = "Choose a folder for main.lua",
      tag = { kind = "play.folder" } }) then
      p.pending, p.status = nil, "A file dialog is already open."
    end
  end)
end

local function save(p, folder)
  local source = p.pending
  if not source then return end
  p.pending = nil
  if not folder or folder == "" then p.status = "Save cancelled."; return end
  local path = folder .. "/main.lua"
  local ok, created = kui.fs.try_create(path, source)
  if not ok then p.status = "Could not save main.lua. " .. tostring(created)
  elseif not created then p.status = "This folder already contains main.lua. Choose another folder."
  else p.status = "Saved " .. path .. ". Run kui run from that folder." end
end

function M.update(m, msg)
  local p = m.play
  if not p then return end
  local k = msg.kind
  if k == "play.axis" then p.axis = msg.change.value
  elseif k == "play.gap" then p.gap = math.floor(msg.change.value + 0.5)
  elseif k == "play.minimum" then p.minimum = math.floor(msg.change.value + 0.5)
  elseif k == "play.labels" then p.labels = msg.change.text
  elseif k == "play.reset" and not p.pending then m.play = M.new()
  elseif k == "play.save" then choose(p); return
  elseif k == "play.folder" and msg.files then save(p, msg.files.paths[1]); return
  else return end
  p.status = nil
end

local function note(s, color)
  return text(s, { size = "$kitSize", color = color or "$kitMuted", family = "$kitUi", wrap = "word" })
end

function M.view(m)
  local p = m.play
  local source, preview = example(p)
  local horizontal = p.axis == "row"
  return kit.panel({ title = "Layout playground",
    subtitle = "Edit the labels and spacing. Resize the window to see how the boxes fit.",
    }, {
    row { width = "grow", gap = 20, cross_gap = 12, wrap_children = true,
      column { width = "grow", min_width = 280, gap = 10,
        kit.segmented({ value = p.axis, on_change = { kind = "play.axis" },
          options = { { value = "row", label = "Row" }, { value = "column", label = "Column" } } }),
        kit.slider({ label = "Gap", value = p.gap, min = 0, max = 40, step = 1, value_label = p.gap .. " px",
          on_change = { kind = "play.gap" } }),
        horizontal and kit.slider({ label = "Minimum column width", value = p.minimum, min = 80, max = 360,
          step = 10, value_label = p.minimum .. " px", on_change = { kind = "play.minimum" } }) or nil,
      },
      column { width = "grow", min_width = 280, gap = 6,
        kit.text_area({ label = "Scratchpad", value = p.labels, rows = 4, tab_moves_focus = true,
          on_change = { kind = "play.labels" } }),
        note("One text label per line, up to 12. Blank lines are skipped."),
      },
    },
    column { width = "grow", gap = 10,
      note(horizontal and "A row fits as many equal columns as min_column allows. Use gap between columns and cross_gap between rows."
        or "A column stacks children vertically. Use gap between boxes. Each box grows to the available width."),
      source and preview or note(preview, "$kitDanger"),
    },
    actions = {
      kit.button({ label = "Reset", variant = "ghost", disabled = p.pending ~= nil, on_press = { kind = "play.reset" } }),
      kit.button({ label = "Save main.lua…", variant = "primary", disabled = not source or p.pending ~= nil,
        on_press = { kind = "play.save" } }),
    },
    footer = { column { width = "grow", gap = 8, pad = 10,
      note(p.status or "Choose a folder to save a standalone example. Existing files are kept."),
      source and kit.code({ label = "main.lua", language = "lua", text = source, copy = true,
        wrap = true, max_lines = 16 }) or nil,
    } },
  })
end

return M

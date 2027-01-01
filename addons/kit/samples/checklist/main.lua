-- Same collection provider as Nightshift. Fixed-height rows, two inputs,
-- an independent boolean and a small, single-page dataset.
local limit = 64

function init()
  local rows = {}
  for i, title in ipairs({ "Confirm the build number", "Run the test suite", "Check release notes",
      "Verify the download", "Publish the announcement" }) do
    rows[i] = { id = i, fields = { task = title, owner = i % 2 == 1 and "Min" or "Leo", done = i <= 2 } }
  end
  return { rows = rows, accepted = {}, reply = { start = 1, rows = rows } }
end

function update(msg)
  local r, m = msg.collection, model
  if not r or (r.source and r.source ~= "preflight") then return end
  local reply
  if r.kind == "page" and r.start == 1 then
    reply = { start = 1, rows = m.rows }
  elseif r.kind == "append" then
    local row = m.accepted[r.op]
    local task, owner = r.values.task or "", r.values.owner or ""
    if not row and #m.rows < limit and task:find("%S") and #task <= 100 and #owner <= 24 then
      row = { id = #m.rows + 1, origin = r.op, fields = { task = task, owner = owner, done = false } }
      m.rows[row.id], m.accepted[r.op] = row, row
    end
    if row then reply = { row = row } end
  elseif r.kind == "set" and r.field == "done" and type(r.value) == "boolean" and m.rows[r.id] then
    m.rows[r.id].fields.done = r.value
    reply = { row = m.rows[r.id] }
  end
  m.reply = reply or { error = "Cannot add this task" }
  m.reply.op = r.op
end

local add = { kind = "append" }
local function button(title, intent)
  return row { role = "button", label = title, radius = 6, height = 30, pad = { x = 12 }, cross_align = "center",
    cursor = "pointer", bg = "#13644e", hover_bg = "#227b61", activate = intent,
    text(title, { size = 13, bold = true, color = "#ffffff" }) }
end
local function input_box(field, label, width)
  return row { width = width, height = 38, bg = "#ffffff", pad = { x = 10 }, radius = 7, cross_align = "center",
    row { editor = field, label = label, placeholder = label, size = 15, autofocus = field == "task",
      activate = add, color = "#163634" } }
end
function view()
  local item = row { width = "grow", height = 52, bg = "#ffffff", flag = "done", active_bg = "#dcefe4",
    radius = 9, gap = 12, cross_align = "center", pad = { x = 14 },
    row { show = "confirmed", role = "button", label = "Toggle task", cursor = "pointer",
      width = 25, height = 25, radius = 6, main_align = "center", cross_align = "center",
      activate = { kind = "toggle", field = "done" }, bg = "#e8edea", flag = "done", active_bg = "#13644e",
      text("✓", { size = 16, bold = true, color = "#e8edea", flag = "done", active_color = "#ffffff" }) },
    column { width = "grow", text("", { bind = "task", size = 15, color = "#193732", max_lines = 1, ellipsis = true }) },
    text("", { bind = "owner", color = "#58726a", size = 13 }),
    text("Saving…", { show = "pending", color = "#976115" }),
    text("Queued", { show = "queued", color = "#976115" }),
    text("•", { pending = "done", color = "#976115" }),
    row { show = "failed", gap = 5, cross_align = "center",
      text("", { metric = "error", color = "#a04330" }), button("Edit", { kind = "edit" }),
      button("Discard", { kind = "discard" }) } }
  local layout = column { width = "grow", height = "grow", bg = "#eff3ef", pad = { x = 26, y = 20 }, gap = 14,
    row { width = "grow", height = 42, cross_align = "center",
      text("Release checklist", { size = 24, bold = true, color = "#163634" }), row { width = "grow" },
      text("", { metric = "count", suffix = " tasks", color = "#58726a" }) },
    row { width = "grow", gap = 10, cross_align = "center",
      input_box("task", "New task", "grow"), input_box("owner", "Owner", 120), button("Add task", add) },
    column { slot = "items" },
    row { width = "grow", height = 24, cross_align = "center",
      text("", { metric = "status", color = "#976115" }), row { width = "grow" },
      text("F4   Disconnect", { size = 13, color = "#58726a" }) } }
  return component("kui/collection", {
    key = "preflight", count = #model.rows, page_size = limit, spacing = 6,
    flags = { done = {} }, append = { inputs = { task = { required = true, max_bytes = 100 },
      owner = { max_bytes = 24 } }, defaults = { done = false } },
    reply = model.reply, on_collection = { kind = "tasks" },
  }, { layout = { layout }, item = { item } })
end

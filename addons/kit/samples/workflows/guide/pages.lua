-- Shared by the two controllers. A page is plain data, including the
-- initial field value and any deadline. No host settings change here.
local ask = require("kit.ask")
local pages = {}

local function button(id, label)
  return { id = id, label = label }
end

local function field(title, detail, label, value, problem)
  return {
    dismiss = "Stop setup", title = title, detail = detail, field = label, value = value, problem = problem,
  }
end

function pages.name(value, problem)
  return field("What should we call this device?", "Choose a short name. In this demo, Studio is taken.",
    "Setup device name", value, problem)
end

function pages.validate_name(value)
  local name = value:match("^%s*(.-)%s*$")
  if #name < 2 or #name > 24 or not name:match("^[A-Za-z0-9 %-]+$") then
    return nil, "Use 2–24 characters from A–Z, a–z, 0–9, spaces or hyphens."
  end
  return name
end

function pages.checking(name)
  return {
    dismiss = "Stop setup", title = "Is this device name available?", detail = "Checking device name “" .. name .. "” in the demo list…",
    delay = 700, choices = {},
  }
end

function pages.name_conflict(name)
  if name:lower() == "studio" then return "Studio is already in use. Choose another name." end
end

function pages.mode(name)
  local device = name and name:find("%S") and name or "this device"
  return {
    dismiss = "Stop setup", title = "How should this device sync?",
    detail = "For " .. device .. ", sync changes in both directions or keep an upload-only backup.",
    choices = { button("two-way", "Sync both ways…"), button("upload", "Back up only…") },
  }
end

function pages.conflicts(apply_now)
  local suffix = apply_now and "" or "…"
  return {
    dismiss = "Stop setup", title = "How should we resolve conflicting edits?",
    detail = "What should happen if the same file changes on two devices?",
    choices = { button("keep-both", "Keep both" .. suffix), button("ask", "Ask me" .. suffix) },
  }
end

function pages.limit(value, problem, apply_now)
  local spec = field("How fast should backups upload?", "Choose a limit in KB/s from 1 to 10,000. Use 0 for unlimited.",
    "Backup limit", value, problem)
  spec.mono = true
  spec.min, spec.max, spec.error = 0, 10000, "Enter a whole number from 0 to 10,000."
  if apply_now then spec.submit = "Apply" end
  return spec
end

function pages.validate_limit(value)
  return ask.parse_number(pages.limit(""), value)
end

function pages.review(changes)
  local detail
  if changes.mode == "upload" then
    detail = changes.upload_limit == 0 and "Backup only, unlimited uploads."
      or "Backup only, up to " .. tostring(changes.upload_limit):gsub("^(%d+)(%d%d%d)$", "%1,%2") .. " KB/s."
  else
    detail = changes.conflicts == "ask" and "Two-way sync. Ask about conflicting edits."
      or "Two-way sync. Keep both copies of conflicting files."
  end
  return {
    dismiss = "Stop setup", title = "Use these settings?", detail = changes.device_name .. " — " .. detail .. " Save separately to keep these changes.",
    choices = { button("change", "Change sync…"), button("apply", "Use settings…") },
  }
end

function pages.grace()
  return {
    dismiss = "Stop setup", title = "Apply these settings to the draft?",
    detail = "Settings apply automatically after 3 seconds. Go back to review or stop setup to discard them.",
    delay = 3000, choices = { button("back", "Go back…"), button("now", "Apply now") },
  }
end

return pages

-- Loaded under "workflows" beside Kit. The two apps own the data and effects.
local ask = require("kit.ask")
local setup = require("guide.subflows")
local driver = require("guide.driver")

local function copy(notes)
  local scope = "current"
  local count = notes.visible_count
  if count then
    scope = ask.choice {
      title = "Which notes should we copy?", dismiss = "Skip copy",
      detail = "Choose which notes to put on the clipboard.",
      choices = {
        { id = "current", label = "Copy current…" },
        { id = "visible", label = count == "1" and "Copy visible…" or "Copy all " .. count .. "…" },
      },
    }
  end
  local subject = scope == "current" and "the open note"
    or count == "1" and "the visible note" or "all " .. count .. " visible notes"
  local format = ask.choice {
    title = "Which format should we copy?", dismiss = "Skip copy",
    detail = "Copy " .. subject .. " including checklist items.",
    choices = {
      { id = "plain", label = "Copy text" },
      { id = "markdown", label = "Copy Markdown" },
    },
  }
  return { scope = scope, format = format, revision = notes.revision }
end

local function restore(draft)
  local scope = "all"
  if draft.changed > 0 and draft.changed < draft.total then
    scope = ask.choice {
      title = "Which settings should we reset?", dismiss = "Keep settings",
      detail = "Choose which settings to restore to their defaults.",
      choices = {
        { id = "section", label = "Reset " .. draft.label .. "…" },
        { id = "all", label = "Reset all…" },
      },
    }
  end
  local count = scope == "all" and draft.total or draft.changed
  local title = scope == "all" and "Reset all settings?" or "Reset " .. draft.label .. " settings?"
  local summary = string.format("%d setting%s will change. The file stays untouched until you save.",
    count, count == 1 and "" or "s")
  if not ask.confirm { title = title, detail = summary, decline = "Keep settings", accept = "Reset" } then
    return
  end
  return { scope = scope, revision = draft.revision }
end

components = {
  copy = ask.action(copy),
  restore = ask.action(restore),
  guide_coroutine = ask.action(require("guide.coroutine")),
  guide_explicit = driver.action,
  guide_sync = ask.action(function(input)
    local changes = setup.sync(input.name, true)
    changes.device_name = input.name
    return { revision = input.revision, changes = changes }
  end),
}

-- Only the explicit state machine needs to forward events and unmounts.
on_event = driver.on_event
on_unmount = driver.forget

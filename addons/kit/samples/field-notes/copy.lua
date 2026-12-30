-- The extension chooses a scope and format. Only the host sees the notes.
local function format_note(note, markdown)
  local lines = { (markdown and "# " or "") .. note.title, "", note.body }
  if #note.items > 0 then lines[#lines + 1] = "" end
  for _, item in ipairs(note.items) do
    local mark = item.done and "[x] " or "[ ] "
    lines[#lines + 1] = (markdown and "- " or "") .. mark .. item.text
  end
  return table.concat(lines, "\n")
end

local copy = {}

function copy.count(n)
  local grouped = tostring(n):reverse():gsub("(%d%d%d)", "%1,"):reverse()
  return (grouped:gsub("^,", ""))
end

function copy.apply(m, request)
  if request.revision ~= m.notes_revision then return end
  if request.scope ~= "current" and request.scope ~= "visible" then return end
  if request.format ~= "plain" and request.format ~= "markdown" then return end
  local notes = request.scope == "visible" and visible(m) or { (find(m, m.selected)) }
  local parts = {}
  for i, note in ipairs(notes) do
    parts[i] = format_note(note, request.format == "markdown")
  end
  if #parts == 0 then return end
  local content = table.concat(parts, "\n\n")
  kui.next_frame(function(env) env.set_clipboard(content) end)
  m.toast = { message = #parts == 1 and "Copied one note." or "Copied " .. copy.count(#parts) .. " notes.", tone = "ok" }
end

return copy

local pages = require("guide.pages")

local function show(s, step, page)
  s.step = step
  return page
end

local function step(s, answer)
  if not s.step then
    s.revision = answer.revision
    return show(s, "name", pages.name(""))
  elseif s.step == "name" then
    local name, problem = pages.validate_name(answer)
    if not name then return pages.name(answer, problem) end
    s.name, s.entered = name, answer
    return show(s, "checking", pages.checking(name))
  elseif s.step == "checking" then
    local problem = pages.name_conflict(s.name)
    if problem then return show(s, "name", pages.name(s.entered, problem)) end
    return show(s, "mode", pages.mode(s.name))
  elseif s.step == "mode" then
    s.changes = { device_name = s.name, mode = answer }
    if answer == "upload" then return show(s, "limit", pages.limit("")) end
    return show(s, "conflicts", pages.conflicts())
  elseif s.step == "limit" then
    local limit, problem = pages.validate_limit(answer)
    if not limit then return pages.limit(answer, problem) end
    s.changes.upload_limit = limit
    return show(s, "review", pages.review(s.changes))
  elseif s.step == "conflicts" then
    s.changes.conflicts = answer
    return show(s, "review", pages.review(s.changes))
  elseif s.step == "review" then
    if answer == "change" then return show(s, "mode", pages.mode(s.name)) end
    return show(s, "grace", pages.grace())
  elseif s.step == "grace" then
    if answer == "back" then return show(s, "review", pages.review(s.changes)) end
    return nil, { revision = s.revision, changes = s.changes }
  end
  error("unknown setup step")
end

return { step = step }

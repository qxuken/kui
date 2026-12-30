local ask = require("kit.ask")
local pages = require("guide.pages")
local setup = {}

function setup.device()
  local spec = pages.name("")
  function spec.validate(text)
    local name, problem = pages.validate_name(text)
    if problem then return problem end
    ask.progress(pages.checking(name))
    return pages.name_conflict(name), name
  end
  return ask.input(spec)
end

function setup.sync(name, apply_now)
  local mode = ask.choice(pages.mode(name))
  if mode == "upload" then
    return { mode = mode, upload_limit = ask.number(pages.limit("", nil, apply_now)) }
  end
  return { mode = mode, conflicts = ask.choice(pages.conflicts(apply_now)) }
end

function setup.review(changes)
  while ask.choice(pages.review(changes)) == "apply" do
    if ask.countdown(pages.grace()) ~= "back" then return true end
  end
  return false
end

return setup

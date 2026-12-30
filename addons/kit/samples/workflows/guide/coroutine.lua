local setup = require("guide.subflows")

return function(input)
  local name = setup.device()
  local changes
  repeat
    changes = setup.sync(name)
    changes.device_name = name
  until setup.review(changes)
  return { revision = input.revision, changes = changes }
end

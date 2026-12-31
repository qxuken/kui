-- lua addons/kit/tests/disabled-inputs.lua
-- Inspect the generated controls before the native DSL consumes the nodes.
package.path = "addons/kit/lua/?.lua;" .. package.path
function row(t) return t end
function column(t) return t end
function text(s, t) return t end
local ctx = require("ctx")
local controls = require("inputs")
require("icons").node = function() return {} end

for i, name in ipairs({ "select", "slider", "radio_group", "segmented" }) do
  local c = { inst = i, env = {}, s = { skin = { radius = 3 } } }
  local props = { value = 1, options = {
    { label = "A", value = 1 }, { label = "B", value = 2, disabled = true },
  } }
  -- A link cut while the popup is visible must close it, even after resume.
  if name == "select" then ctx.state(c, function() return { open = true } end) end
  for _, offline in ipairs({ true, false }) do
    props.disabled = offline
    local node = controls[name](c, props)
    if name == "select" then assert(node.expanded == "collapsed") end
    if name == "radio_group" or name == "segmented" then
      assert(node[2].disabled)
      node = node[1]
    end
    assert(node.disabled == offline, name)
    if offline then assert(node.opacity == "$disabledOpacity", name) end
  end
end

function children(slot) return { slot = slot } end
local layout = require("layout")
for _, axis in ipairs({ "row", "column" }) do
  for _, offline in ipairs({ true, false }) do
    local split = layout.split({ inst = 5, s = { skin = {} } }, { axis = axis, disabled = offline })
    assert(not split[1].disabled and not split[3].disabled)
    for _, key in ipairs({ "hover_bg", "cursor", "on_drag" }) do
      assert((split[2][key] == nil) == offline, key)
    end
  end
end

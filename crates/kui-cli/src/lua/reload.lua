-- Watch only. A required module sees the real globals, just like the
-- entry. Save reachable Lua tables in place so closures holding aliases
-- still see the original model and modules if either chunk fails.
-- Private host functions see through protected Lua metatables.
local getmeta, setmeta = ...
local globals, default_event, rawequal = _G, on_event, rawequal
local next, rawset, type, pcall, error = next, rawset, type, pcall, error
local function reachable(save)
  local copies, pending, metas = {}, {}, {}
  local function visit(t)
    if type(t) == "table" and not copies[t] then
      copies[t] = save and {} or true
      pending[#pending+1] = t
    end
  end
  visit(globals)
  while #pending > 0 do
    local t = pending[#pending]
    pending[#pending] = nil
    local copy = copies[t]
    local mt = getmeta(t)
    if save then metas[t] = mt end
    visit(mt)
    for k,v in next,t do
      if save then copy[k] = v end
      visit(k)
      visit(v)
    end
  end
  return copies, metas
end

local function snapshot()
  local copies, metas = reachable(true)
  return function()
    for t,copy in next,copies do
      if not rawequal(getmeta(t), metas[t]) then setmeta(t, metas[t]) end
      for k in next,t do if copy[k] == nil then rawset(t,k,nil) end end
      for k,v in next,copy do rawset(t,k,v) end
    end
  end
end

local begin = kui.__begin_reload
return function(chunk, baseline, initialize)
  local restore = snapshot()
  local finish = begin()
  local ok, err = pcall(function()
    local keep = {}
    for _,key in ipairs(baseline) do keep[key] = true end
    for key in next,package.loaded do
      if not keep[key] then package.loaded[key] = nil end
    end
    view, update, init, on_exit, on_event = nil, nil, nil, nil, default_event
    -- Declarations belong to the incoming script. The snapshot restores
    -- them on rollback, just as it restores view and on_event.
    components, contributes, on_unmount = nil, nil, nil
    chunk()
    initialize()
  end)
  if not ok then restore() end
  finish(ok, reachable)
  if not ok then error(err,0) end
end

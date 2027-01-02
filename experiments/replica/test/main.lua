local replica = require("local_replica")
local dir = kui.fs.temp_dir{prefix="replica-"}
local function open(scope)
  return replica.open(dir.."/counter.db",scope or "counter/a",{value=0})
end
local r = open()
assert(not pcall(function()
  r:update(function(_,tx) tx:enqueue({1,2}) end)
end))
assert(#r:batch(1024)==0)
local ids = {}
r:update(function(state,tx)
  for i=1,2 do ids[i]=tx:enqueue({add=1}) end
  state.visible=2
end)
assert(ids[1]~=ids[2])
local stale=open()
assert(not pcall(function() r:update(function() r:batch(1024) end) end))
assert(not pcall(function() r:update(function(_,tx) tx:discard(ids[1]) end) end))
local batch=r:batch(1024)
assert(#batch==2 and not pcall(open,"counter/b"))
assert(not pcall(function() stale:update(function(s) s.value=100 end) end))
assert(not pcall(function() r:update(function(_,tx) tx:discard(ids[1]) end) end))
-- Both committed. Drop the reply and skip the intermediate watch value.
local receipts, value={},0
local function apply(ops)
  for _,op in ipairs(ops) do
    if not receipts[op.id] then value=value+op.add receipts[op.id]=true end
  end
end
apply(batch)
batch[1].add=999
r=open()
local retry=r:batch(1024)
assert(retry[1].id==ids[1] and retry[1].add==1 and retry[2].id==ids[2])
apply(retry)
assert(value==2)
assert(not pcall(function()
  r:update(function(s,tx) s.value=9 tx:settle(ids[1]) error("abort") end)
end))
assert(open():read().value==0 and #open():batch(1024)==2)
r:update(function(s,tx)
  for _,op in ipairs(retry) do tx:settle(op.id) end
  s.value=value
end)
assert(open():read().value==2 and #open():batch(1024)==0)
print("PASS two increments, duplicate delivery, atomic rollback, scope and stale writer")
function init() kui.exit(0) return {} end
function view() return text("done") end

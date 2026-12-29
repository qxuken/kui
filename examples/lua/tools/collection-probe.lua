-- Run from the repository root with Lua 5.5. Local stand-ins for geometry
-- and text measurement exclude Core layout, painting and network latency.
-- Timings cover only Lua selection and view construction in the warm cache.
dofile("crates/kui-lua/src/prelude.lua")
package.path = "addons/kit/samples/chat/?.lua;" .. package.path
dofile("addons/kit/samples/chat/main.lua")
model = init()
local host = view
local requests = {}
viewer_id, connected, stream_id, host_session = "demo", true, 1, "1"
local function noop() end
local scroll = {w=818,h=605,offset={y=0}}
local env = {viewport_w=1100,viewport_h=780,scroll_geometry=function() return scroll end,
  measure_text=function() return {height=20} end, request_frame_for=noop,
  set_scroll=function(_,_,y) scroll.offset.y=y end, shift_scroll=function(_,y) scroll.offset.y = scroll.offset.y+y end}
function forward(msg) table.insert(requests,msg.collection) end
dofile("crates/kui-cli/src/remote/document/collection.lua")
local function publish()
  document = host()
  return view(env)
end
publish()
while #requests>0 do
  local req = table.remove(requests,1)
  update({collection=req})
  publish()
end
local function switch(key)
  on_event({intent={kind="select",key=key}})
  return view(env)
end
local selected={"general","print","proofs","studio"}
local function contains(node, body)
  if node.value == body then return true end
  for _, child in ipairs(node) do
    if contains(child, body) then return true end
  end
end
for _, k in ipairs(selected) do
  local spec = model.rooms[k].spec
  assert(contains(switch(k), spec.samples[spec.count]))
end
assert(#requests==0)
local samples={}
for i=1,2000 do
  local start=os.clock()
  local layout=switch(selected[(i-1)%4+1])
  samples[i]=(os.clock()-start)*1000000
  assert(layout.type=="row")
end
table.sort(samples)
print(("2000 warm switches, %d requests, p50 %.0f us, p95 %.0f us, p99 %.0f us")
  :format(#requests, samples[1000], samples[1900], samples[1980]))
assert(#requests==0)
connected=false
switch("print")
for i=1,20 do
  on_event({intent={kind="input",field="body"},change={text="test "..i}})
  on_event({intent={kind="append"}})
end
switch("launch")
connected=true
stream_id=2
publish()
assert(#requests==1 and requests[1].source=="launch" and requests[1].kind=="page")
for i=1,21 do
  local req=table.remove(requests,1)
  update({collection=req})
  publish()
end
print("print count",model.rooms.print.count,"launch count",model.rooms.launch.count,"remaining requests",#requests)
assert(model.rooms.print.count==32 and model.rooms.launch.count==36 and #requests==0)

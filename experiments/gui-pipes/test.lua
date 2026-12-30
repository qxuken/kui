local P,M=require("pipe"),require("brush")
local function cut(epoch)
  local c={contract=P.contract,issuer="demo",dataset="things",epoch=epoch,window="tail32",
    revision="9007199254740993",coverage="partial",path="events",rows={}}
  for i,key in ipairs({"01","1","A","b","c","d","e","f","g","h"}) do
    c.rows[i]={id=key,ms=0,label="Item "..i,category="sample",bytes=i-1}
  end
  c.rows[2].bytes=nil
  return c
end
local function reject(change)
  local c=cut("x")
  change(c)
  assert(not pcall(P.validate,c))
end
reject(function(c)c.rows[2].id="01" end)
reject(function(c)c.rows[1].ms=1 end)
reject(function(c)c.rows[2].bytes="42" end)
reject(function(c)c.rows[1].unit="KiB" end)
reject(function(c)c.rows[2].label="\xff" end)
reject(function(c)c.revision=42 end)
reject(function(c)c.coverage="complete" end)
reject(function(c)c.contract="ops.example/occurrences@2" end)
reject(function(c)c.rows[33]=c.rows[1] end)
local m=M.new()
local a,b=cut("x"),cut("y")
M.step(m,{kind="input",cut=a})
assert(#m.output.rows==8 and m.output.rows[1].id=="A")
local function toggle(c,i)
  return M.step(m,{kind="toggle",key=P.key(c,c.rows[i]),id=c.rows[i].id})
end
assert(toggle(a,1))
assert(not M.step(m,{kind="input",cut=b}))
assert(m.output.epoch=="x" and #m.output.rows==9 and m.output.rows[1].bytes==0)
local pinned=m.output
M.step(m,{kind="clear"})
assert(#m.output.rows==0)
M.step(m,{kind="recent"})
assert(m.output.epoch=="y" and not toggle(a,2))
M.step(m,{kind="input"})
assert(not m.output)
M.step(m,{kind="recall",cut=pinned})
assert(m.output.path=="events/fixed:9007199254740993")
assert(toggle(a,1) and #m.output.rows==8)
M.step(m,{kind="stop"})
assert(not m.output)
print("PASS  validation, identity, eviction, empty, disconnect, reuse, stop")

local start=os.setlocale(nil,"collate")
for _,name in ipairs({"C","en_US.UTF-8"}) do
  if os.setlocale(name,"collate") then
    local c=cut("x")
    c.rows[3].id="Z"
    P.validate(c)
    c.rows[4].id="A"
    assert(not pcall(P.validate,c))
  end
end
os.setlocale(start,"collate")
local old={kind="toggle",id="01",key=P.key(a,a.rows[1]),serial=m.serial}
M.step(m,{kind="input",cut=a})
M.step(m,{kind="recent"})
local before=m.output
assert(not M.step(m,old) and m.output==before and m.mode=="recent")
for _=1,100 do
  assert(M.step(m,{kind="recall",cut=m.output}))
  assert(m.output.path==before.path)
end
local deep=cut("x")
deep.path=string.rep("x",384)
assert(M.step(m,{kind="recall",cut=deep}))
before=m.output
assert(not toggle(deep,1) and m.output==before and m.note and m.ids[P.key(deep,deep.rows[1])])
print("PASS  locale order, stale action, 100 recalls, depth refusal")

local live=M.new()
M.step(live,{kind="input",cut=a})
assert(M.step(live,{kind="input",cut=deep}))
assert(not live.output and live.stream=="unavailable" and live.serial==2)
assert(M.step(live,{kind="input",cut=b}) and live.output.epoch=="y")
local reads=0
kui={fs={stat=function() return {file=true,size=131073} end,read=function() reads=reads+1 end}}
local value,reason=require("bridge").read("large",true)
assert(not value and reason=="unavailable" and reads==0)
print("PASS  retire failed replacement, recover and reject oversized file before read")

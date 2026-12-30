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
assert(m.output.path=="events/fixed:9007199254740993/saved:2")
assert(toggle(a,1) and #m.output.rows==8)
M.step(m,{kind="stop"})
assert(not m.output)
print("PASS  validation, identity, eviction, empty, disconnect, reuse, stop")

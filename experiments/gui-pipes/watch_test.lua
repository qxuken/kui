package.path="../pulse/?.lua;"..package.path
local W=require("watch")
local P=require("pipe")
local C=require("holdout.panel")
local clock,acks,opened=0,0,0
local opt={link=2,grant={scope={issuer="lab",dataset="samples",epoch="A",["until"]=900000}}}
local net={encode=function(x) return x end,decode=function(x) return x end,now=function() return clock end}
function net.open(args)
  opened=opened+1
  local s={generation=args.generation}
  function s:take() local r=self.slot self.slot=nil return r end
  function s:ack(ticket) assert(not self.closed) acks=acks+1 return true end
  function s:close() self.closed=true end
  return s
end
local m=W.new(net,opt,C,require("inspect"))
local function send(kind,key)
  return m.update{kind=kind,generation=key or m.generation}
end
local function value(rev)
  return {contract=P.contract,issuer="lab",dataset="samples",epoch="A",revision=rev or "1",
    coverage="partial",window="tail32",path="origin",rows={
     {id="a",label="zero",ms=0,bytes=0,category="c"},
     {id="b",label="unknown",ms=1,category="c"},
     {id="c",label="known",ms=2,bytes=1,category="c"}}}
end
local function wire(c)
  if not c then return end
  return require("occurrence_wire").encode(net,c,c)
end
local function deliver(cut,n,status)
  m.socket.slot={status=status or "replace",ticket=m.ticket+1,ordinal=n or 1,payload=wire(cut),expires=clock+5000}
  return send("watch_ready")
end
local function hidden(reason)
  assert(m.status==reason and not m.check() and not m.socket and not m.data, m.status)
end
hidden("preview")
assert(opened==0)
send("allow")
local old=m.socket
deliver(value())
local stale={kind="panel",generation=m.generation,version=m.version,event={kind="budget",percent=100}}
assert(#m.data.picks.rows==1 and m.data.picks.rows[1].bytes==0)
m.update(stale)
assert(#m.data.picks.rows==2)
send("cut")
hidden("offline")
clock=2999 send("clock") hidden("offline")
clock=3000 send("clock")
assert(old.closed and m.socket~=old and opened==2)
local c=value()
c.rows[1].label="different"
m.socket.slot={status="replace",ticket=1,ordinal=1,payload=wire(c),expires=8000}
send("watch_ready",old.generation)
send("stop",old.generation)
assert(m.socket.slot and not m.data)
send("watch_ready")
m.update(stale)
assert(m.data.panel.percent==50 and m.data.picks.rows[1].label=="different")
clock=4000 deliver(nil,1,"confirm")
assert(m.deadline==9000 and acks==3)
local empty=value("2")
empty.rows={}
deliver(empty,42)
assert(#m.data.picks.rows==0 and m.skipped==40)
clock=9000
m.check()
hidden("expired")
send("stop")
clock=10000 send("clock")
hidden("stopped")
send("allow")
clock=clock+5000
deliver(value())
hidden("expired")
assert(acks==4)
clock=m.retry send("clock")
c=value() c.epoch="other"
deliver(c)
hidden("invalid")
send("allow") hidden("invalid")
for _,bad in ipairs({"duplicate","replay","identity","projection","row","bad-confirm"}) do
  m=W.new(net,opt,C,require("inspect"))
  send("allow")
  deliver(value())
  c=value("2")
  if bad=="identity" then c.issuer="other"
  elseif bad=="projection" then c.path=("x"):rep(384)
  elseif bad=="row" then c.rows[2].bytes=-2
  elseif bad=="duplicate" then c.revision="1" end
  deliver(c,bad=="replay" and 1 or 2,bad=="bad-confirm" and "confirm" or "replace")
  hidden("invalid")
end
local function start(panel,inspector)
  m=W.new(net,opt,panel or C,inspector or require("inspect"))
  send("allow")
  deliver(value())
end
start()
clock=m.deadline
send("stop")
hidden("stopped")
local stopped=m.approval
send("allow")
m.update{kind="stop",approval=stopped}
assert(m.socket)
local current=m.approval
send("cut") clock=m.retry send("clock")
m.update{kind="stop",approval=current}
hidden("stopped")
local function panel(render) return setmetatable({view=render},{__index=C}) end
local function inspector(render) return {init=function() return {} end,view=render} end
local calls=0
start(panel(function() clock=clock+5000 end),inspector(function() calls=calls+1 end))
assert(not m.panels() and calls==0)
hidden("expired")
start(panel(function() return {} end),inspector(function() clock=clock+5000 end))
assert(not m.panels())
hidden("expired")
start(panel(function() error("oops") end))
m.panels()
hidden("panel_error")
send("allow")
for i=1,8 do
  deliver(nil,1,"lost")
  local lower=750*2^math.min(i-1,4)
  assert(m.retry-clock>=lower and m.retry-clock<=lower+250)
  clock=m.retry send("clock")
end
deliver(nil,1,"invalid")
hidden("invalid")
assert(not m.retry)
local provider=require("new-source.source")
local group=require("by_specimen").transform
local function moment(n)
  for _,r in ipairs(group(provider.sample(n,0))) do if r.id=="A001" then return r.ms end end
end
assert(moment(1) and moment(4)>moment(1))
clock=900000 send("clock") hidden("ended")
print("Binding, expiry, stale actions, rendering, selection, timing and withdrawal checks passed")

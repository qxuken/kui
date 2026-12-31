-- Run with lua session_test.lua from this directory.
local Session=require("session")
local function fixture(callback)
  local now,acks=0,0
  local s={registration=function() return 9 end,close=function()end}
  function s:take() local row=self.row self.row=nil return row end
  function s:terminal() return self.status end
  function s:ack() acks=acks+1 return not self.fail end
  local net={now=function() return now end,open=function() return s end}
  local function clock(t) now=t end
  local w=Session.new(net,{allow=true,grant={scope={["until"]=10000}}},function()
    if callback then callback(s,clock) end
    return false
  end)
  local function delivery(ticket)
    s.row={status=ticket==1 and "replace" or "confirm",ticket=ticket,ordinal=1,expires=5000}
    w.update({kind="watch_ready",registration=9,generation=w.generation})
    return acks
  end
  return w,s,clock,delivery
end
for _,status in ipairs{"denied","incompatible","withdrawn","invalid"} do
  local w,s,clock=fixture()
  clock(5000)
  s.status=status
  assert(w.check()==nil and w.status==status and not w.retry)
  local a,_,_,send=fixture(function(sock,t) sock.status=status t(5000) end)
  assert(send(1)==0 and a.status==status and not a.retry and a.data==nil)
end
local w,s,t,send=fixture()
assert(send(1)==1 and w.check()==false and send(2)==2)
w.ack_failed()
assert(w.status=="lost" and w.retry)
t(10000)
assert(w.check()==nil and w.status=="ended" and not w.retry)
local a,b,_,deliver=fixture()
deliver(1)
b.status="denied"
a.ack_failed()
assert(a.status=="denied" and not a.retry)
print("session tests passed")

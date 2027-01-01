-- Same host, real TLS clients with independently enrolled keys.
local net=assert(kui.__watch)
local Session=require("session")
local function random() return kui.base64.encode(kui.crypto.random(32),{url=true}) end
local function grant(i)
  return {secret=random(),scope={issuer="auth-check",dataset="meter"..i,epoch=random(),
    meaning="count@1",recipient="viewer",["until"]=net.now()+60000}}
end
local function attach(m,pool,i)
  local r={opens=0,seen=0}
  local function open(opt,der)
    assert(der==m.cert)
    r.opens=r.opens+1
    return pool:open(opt)
  end
  r.w=Session.new({now=net.now,open=open},
    {grant=m.grants[i],addr=m.addr,der=m.cert,link=0,allow=true},function(bytes)
      r.seen=r.seen+1
      local source,n=string.unpack(">I4I4",bytes)
      assert(source==i and n>0)
      return n
    end)
  table.insert(m.readers,r)
  return r
end
function init()
  local m={grants={grant(1),grant(2)},readers={},seq=1}
  local a,b,c=net.identity(),net.identity(),net.identity()
  m.ad=a:certificate()
  local entry={der=m.ad,sources={1,2},until_ms=net.now()+30000}
  assert(not pcall(net.listen_authenticated,m.grants,0,nil))
  assert(not pcall(net.listen_authenticated,m.grants,0,{}))
  assert(not pcall(net.listen_authenticated,m.grants,0,{entry,entry}))
  assert(not pcall(net.listen_authenticated,m.grants,0,{{der=m.ad,sources={3},until_ms=entry.until_ms}}))
  m.limit=net.now()+3000
  local peers={entry,{der=b:certificate(),sources={1},until_ms=entry.until_ms},
    {der=c:certificate(),sources={2},until_ms=m.limit}}
  m.server,m.pubs,m.addr,m.cert=net.listen_authenticated(m.grants,0,peers)
  for i,p in ipairs(m.pubs) do p:publish(string.pack(">I4I4",i,1)) end
  m.a=a:pool(m.addr,m.cert,0)
  m.b=b:pool(m.addr,m.cert,0)
  m.c=c:pool(m.addr,m.cert,0)
  m.a1=attach(m,m.a,1)
  m.a2=attach(m,m.a,2)
  m.b1=attach(m,m.b,1)
  m.b2=attach(m,m.b,2)
  m.c2=attach(m,m.c,2)
  m.plain=attach(m,net.pool(m.addr,m.cert,0),1)
  m.other=attach(m,net.identity():pool(m.addr,m.cert,0),1)
  m.wrong=attach(m,a:pool(m.addr,b:certificate(),0),1)
  m.phase=1
  return m
end
local timer=kui.timer.every(50,function() kui.dispatch({kind="clock"}) end)
function update(msg)
  local m=model
  for _,r in ipairs(m.readers) do r.w.update(msg) end
  if msg.kind~="clock" then return end
  assert(net.now()<m.limit+6000,"timeout at auth phase "..m.phase)
  m.seq=m.seq+1
  for i,p in ipairs(m.pubs) do p:publish(string.pack(">I4I4",i,m.seq)) end
  for _,r in ipairs{m.plain,m.other,m.wrong,m.b2} do assert(r.seen==0) end
  if m.phase==1 and m.a1.w.data and m.a2.w.data and m.b1.w.data and m.c2.w.data
    and m.b2.w.status=="denied" and m.plain.w.status~="opening" and m.other.w.status~="opening" and m.wrong.w.status~="opening" then
    assert(m.server:accepted()==3 and m.c2.w.deadline==m.limit)
    assert(m.server:end_session(m.ad) and not m.server:end_session(m.ad))
    m.before=m.b1.w.data
    m.phase=2
  elseif m.phase==2 and m.a1.w.status=="denied" and m.a2.w.status=="denied" and m.b1.w.data>m.before then
    assert(not m.a1.w.data and not m.a2.w.data and m.b1.opens==1)
    m.a:cut()
    m.retry=attach(m,m.a,1)
    m.phase=3
  elseif m.phase==3 and m.retry.w.status=="denied" then
    assert(m.retry.seen==0 and not m.retry.w.retry)
    assert(m.b1.w.data and m.b1.opens==1 and m.server:accepted()==3)
    assert(net.now()<m.limit-500)
    m.stall=net.now()
    m.server:stall()
    m.phase=4
  elseif m.phase==4 and net.now()>m.stall+200 and net.now()<m.limit-100 then
    assert(m.c2.w.data and m.b1.w.data)
    m.heldB=m.heldB or m.b1.w.data
    m.heldC=m.heldC or m.c2.w.data
    assert(m.heldB==m.b1.w.data and m.heldC==m.c2.w.data)
  elseif m.phase==4 and net.now()>m.limit+250 then
    assert(m.heldB and m.heldB==m.b1.w.data and m.heldB<m.seq)
    assert(m.c2.w.data==nil and m.c2.w.status=="denied" and m.c2.opens==1 and not m.c2.w.retry)
    assert(m.b1.w.data and m.b1.opens==1)
    print("PASS enrolled clients, subset, revocation, re-admission denial, wrong peer, mode and pin, expiry during silence")
    timer:cancel()
    kui.exit(0)
  end
end
function view() return column{} end

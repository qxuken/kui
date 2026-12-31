-- One process holds both loopback endpoints so the cost sample includes both.
local net=assert(kui.__watch,"build with --features watch-preview")
local Session=require("session")
local mode,count,link,shape,seconds,action=table.unpack(kui.args)
mode=mode or "session"
assert(mode=="session" or mode=="mux" or mode=="current","expected session, mux or current")
local testing=action=="test" or action=="stall"
local mux=mode~="current"
count,link=tonumber(count) or 8,tonumber(link) or 2
seconds=tonumber(seconds)
local bench=seconds~=nil
shape=shape or "mixed"
local period=100
local function random() return kui.base64.encode(kui.crypto.random(32),{url=true}) end
local function report(v) io.stdout:write(kui.json.encode(v),"\n") io.stdout:flush() end

-- Hold one credit without blocking the rest of the Lua event loop.
local function adapt(r,m)
  return {now=net.now,open=function(opt,der)
    local s
    if m.pool then
      assert(der==m.der)
      s=m.pool:open(opt)
    else s=net.open(opt,der,m.bandwidth) end
    r.opens=r.opens+1
    local proxy={}
    function proxy:registration() return s:registration() end
    function proxy:terminal() return s:terminal() end
    function proxy:take() return s:take() end
    function proxy:ack(ticket)
      if not r.slow then return s:ack(ticket) end
      r.pending={socket=s,ticket=ticket,due=net.now()+1200}
      return true
    end
    function proxy:close() r.pending=nil s:close() end
    return proxy
  end}
end
local function start(m,r)
  r.w=Session.new(adapt(r,m),{allow=true,link=link,grant=r.grant,addr=r.addr,der=r.der},
    function(bytes,prev,n)
      if testing and r.revoked then m.violation=true end
      local id,seq,stamp=string.unpack(">I4I4d",bytes)
      assert(id==r.id and seq==n and (not prev or seq>prev.seq) and #bytes==r.size)
      return {seq=seq,stamp=stamp}
    end)
end
local function publish(r)
  if r.revoked then return end
  r.seq=r.seq+1
  r.pub:publish(string.pack(">I4I4d",r.id,r.seq,kui.now())..r.pad)
end
local function create()
  assert(count>=1 and count<=64)
  if testing then assert(mux and count>=5 and (shape=="mixed" or shape=="slow")) end
  local m={rows={},bandwidth=net.bandwidth()}
  local grants={}
  for i=1,count do
    grants[i]={secret=random(),scope={issuer="lab",dataset="gauge-"..i,epoch=random(),
      meaning="lab/signal@1",recipient="Panel "..i,["until"]=net.now()+900000}}
  end
  m.until_ms=grants[1].scope["until"]
  local pubs,addr
  if mode=="session" then
    local identity=net.identity()
    local sources={}
    for i=1,count do sources[i]=i end
    m.client=identity:certificate()
    m.server,pubs,addr,m.der=net.listen_authenticated(grants,link,{
      {der=m.client,sources=sources,until_ms=m.until_ms}})
    m.pool=identity:pool(addr,m.der,link)
  elseif mux then
    m.server,pubs,addr,m.der=net.listen_many(grants,link)
    m.pool=net.pool(addr,m.der,link)
  end
  for i,g in ipairs(grants) do
    local size=shape=="mixed" and i==1 and 32768 or shape=="overload" and i<=2 and 131008 or 256
    local r={id=i,grant=g,size=size,pad=string.rep(string.char(i),size-16),seq=0,
      slow=(shape=="slow" or shape=="mixed") and i==2,opens=0,lat={},ages={},missing=0}
    if mux then r.pub,r.addr,r.der=pubs[i],addr,m.der
    else r.pub,r.addr,r.der=net.listen({g}) end
    m.rows[i]=r
    publish(r)
    start(m,r)
  end
  m.origin=net.now()
  m.next=m.origin+period
  return m
end
function init() return create() end
local timer=kui.timer.every(50,function() kui.dispatch({kind="clock"}) end)
local function reset(r)
  r.w.close()
  r.w.update({kind="allow",generation=r.w.generation})
end
local function revoke(r)
  r.revoked=true
  r.pub:revoke(r.grant.scope.recipient)
end
local function at(m,ms)
  if m.phase==nil and ms>=2000 then
    assert(m.pool:connections()==1)
    for _,r in ipairs(m.rows) do assert(r.w.check(),"missing first "..r.id) end
    m.held=m.rows[2].pending~=nil
    if not m.held or m.rows[2].w.ticket<2 then return end
    m.phase=1
    m.when=net.now()
    m.before=m.rows[4].w.ordinal
    revoke(m.rows[2])
    reset(m.rows[3])
  elseif m.phase==1 then
    local r=m.rows[2]
    if r.w.status=="denied" and not m.denied then m.denied=net.now()-m.when end
    if not (m.denied and m.rows[3].w.check() and m.rows[4].w.ordinal>m.before) then return end
    assert(not r.w.check() and not r.pending and not r.w.retry and m.pool:connections()==1 and m.rows[4].opens==1)
    m.rows[5].w.close()
    m.phase=2
    m.when=net.now()
    for i,r in ipairs(m.rows) do
      if i~=2 and i~=5 then
        r.pre={opens=r.opens,id=r.w.registration,seq=r.seq}
      end
    end
    if action=="stall" then m.server:stall() else m.server:disconnect() end
  elseif m.phase==2 then
    local elapsed=net.now()-m.when
    if not m.nextTLS and m.server:accepted()==2 then m.nextTLS=elapsed end
    if action=="stall" and elapsed>=350 and elapsed<1000 and m.rows[4].w.registration==m.rows[4].pre.id and m.rows[4].w.check() then m.stillLive=true end
    local ready=true
    for i,r in ipairs(m.rows) do
      local v=r.w.check()
      if r.pre then
        if not v and r.w.retry then r.lost=true end
        if not v or r.w.registration==r.pre.id or v.seq<=r.pre.seq then ready=false
        else
          local attempts=r.opens-r.pre.opens
          assert(r.lost and attempts>=1 and attempts<=(action=="stall" and 2 or 1))
          m.maxRetries=math.max(m.maxRetries or 0,attempts)
        end
      else assert(not v and not r.w.retry) end
    end
    if not ready then return end
    assert(m.server:accepted()==2)
    if action=="stall" then assert(m.stillLive and m.nextTLS and m.nextTLS<9800) end
    assert(m.pool:connections()==2 and m.rows[5].opens==1 and m.rows[2].opens==1)
    m.recovery=net.now()-m.when
    reset(m.rows[2])
    m.phase=3
  elseif m.phase==3 and m.rows[2].w.status=="denied" then
    assert(not m.violation and m.rows[2].w.data==nil and not m.rows[2].w.retry and m.pool:connections()==2)
    report({test="passed",nextTLS=m.nextTLS,maxRetries=m.maxRetries,denied=m.denied,recovery=m.recovery,attempts=m.pool:connections()})
    kui.exit(0)
    m.phase=4
  end
end

function update(msg)
  local m=model
  if m.signedOut then return end
  if net.now()>=m.until_ms or (msg.kind=="logout" and m.client) then
    if m.client then m.server:end_session(m.client) end
    for _,r in ipairs(m.rows) do r.w.close("ended") r.pub:withdraw() end
    if m.pool then m.pool:cut() m.server:shutdown() end
    m.server,m.client,m.pool,m.rows,m.der=nil,nil,nil,{},nil
    m.signedOut=true
    timer:cancel()
    return
  end
  if msg.kind=="clock" then
    local now=net.now()
    if now>=m.next then
      for _,r in ipairs(m.rows) do publish(r) end
      m.next=math.max(m.next+period,now+1)
    end
    for _,r in ipairs(m.rows) do
      r.w.update(msg)
      if (not testing or r.w.ticket==1) and r.pending and (now>=r.pending.due or not r.slow) then
        local p=r.pending
        r.pending=nil
        if not p.socket:ack(p.ticket) then r.w.ack_failed() end
      end
    end
    if testing then
      at(m,now-m.origin)
      if now-m.origin>18000 then error("timeout at phase "..tostring(m.phase)) end
    elseif bench then
      if not m.begin and now-m.origin>=2500 then
        m.begin=now
        m.wall=kui.now()
        for _,r in ipairs(m.rows) do r.base=r.seq end
        report({begin=now})
      elseif m.begin then
        for _,r in ipairs(m.rows) do
          local v=r.w.check()
          if v then table.insert(r.ages,kui.now()-v.stamp) else r.missing=r.missing+1 end
        end
        if now-m.begin>=seconds*1000 then
          assert(math.abs((kui.now()-m.wall)-(now-m.begin))<20,"wall clock changed")
          timer:cancel()
          local results={}
          for i,r in ipairs(m.rows) do
            results[i]={delays=r.lat,ages=r.ages,missing=r.missing,opens=r.opens,size=r.size,
              count=r.seq-r.base,state=r.w.status}
          end
          report({duration=now-m.begin,rows=results,accepted=m.server and m.server:accepted(),attempts=m.pool and m.pool:connections()})
          kui.exit(0)
        end
      end
    end
  elseif msg.kind=="watch_ready" then
    for _,r in ipairs(m.rows) do
      if msg.registration==r.w.registration then
        local event=r.w.update(msg)
        if event and event.status=="replace" then
          r.last=kui.now()-r.w.data.stamp
          if m.begin and r.w.data.seq>r.base then table.insert(r.lat,r.last) end
        end
        break
      end
    end
  elseif msg.kind=="cut" then m.server:disconnect()
  elseif msg.id then
    local r=m.rows[msg.id]
    if r.revoked or msg.approval~=r.w.approval then return end
    if msg.kind=="stop" then return r.w.update(msg) end
    if msg.kind~="revoke" and msg.generation~=r.w.generation then return end
    if msg.kind=="slow" then r.slow=not r.slow
    elseif msg.kind=="reopen" then reset(r)
    elseif msg.kind=="revoke" then
      revoke(r)
      for step=1,#m.rows-1 do
        local j=(r.id+step-1)%#m.rows+1
        if not m.rows[j].revoked and m.rows[j].w.status~="ended" then m.focus="stop"..j break end
      end
      if not m.focus and mux then m.focus="cut" end
    end
  end
end

if bench then
  function view() return column{} end
else
  local render=require("dashboard")
  function view(env) return render(model,env,mux,link) end
end

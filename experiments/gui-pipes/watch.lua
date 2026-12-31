-- One binding, one outstanding credit, one local selection. The native
-- transport checks the offered profile before the first cut can arrive.
local P=require("pipe")
local W={}

function W.new(net,opt,C,I)
  local scope=opt.grant.scope
  local m={approval=0,failures=0,status="preview",generation=0,version=0,link=opt.link,skipped=0,serial=0}
  local function retire(reason,retry)
    m.generation=m.generation+1
    local socket=m.socket
    m.socket,m.deadline,m.data,m.last=nil,nil,nil,nil
    m.status=reason
    if retry==750 then
      m.failures=math.min(5,m.failures+1)
      retry=750*2^(m.failures-1)+math.random(0,250)
    end
    m.retry=retry and math.min(scope["until"],net.now()+retry) or nil
    if socket then socket:close() end
  end
  local function begin()
    retire("opening")
    local t=net.now()
    if t>=scope["until"] then return retire("ended") end
    m.ordinal,m.ticket,m.skipped=0,0,0
    m.deadline=math.min(scope["until"],t+5000)
    local ok,socket=pcall(net.open,{addr=opt.addr,grant=opt.grant,generation=m.generation,started=t,link=m.link},opt.der)
    if ok then m.socket=socket else retire("invalid") end
  end
  function m.check()
    local t=net.now()
    if t>=scope["until"] and m.status~="ended" then retire("ended")
    elseif m.deadline and t>=m.deadline then retire("expired",750) end
    return m.data
  end
  local function select(d)
    m.serial=m.serial+1
    d.picks=P.subset(d.original,C.select(d.panel,d.cut),"chosen",tostring(m.serial))
    if I.receive then I.receive(d.inspector,d.picks) end
    m.version=m.version+1
  end
  local function replace(c)
    P.validate(c)
    assert(c.issuer==scope.issuer and c.dataset==scope.dataset and c.epoch==scope.epoch)
    assert(not m.data or c.revision~=m.data.original.revision)
    -- Preserve host ownership even when a panel edits its borrowed rows.
    local copy={}
    for k,v in pairs(c) do copy[k]=v end
    copy.rows={}
    for i,r in ipairs(c.rows) do
      copy.rows[i]={id=r.id,label=r.label,category=r.category,bytes=r.bytes,ms=r.ms}
    end
    local d=m.data or {panel=C.init(),inspector=I.init()}
    d.original,d.cut=c,copy
    if C.receive then C.receive(d.panel,copy) end
    select(d)
    m.data=d
  end
  local function deliver()
    local r=m.socket:take()
    if not r then return end
    if r.status~="replace" and r.status~="confirm" then
      local retry=r.status=="lost" or r.status=="expired"
      return retire(r.status,retry and 750 or nil)
    end
    if r.ticket~=m.ticket+1 or r.expires>scope["until"] then return retire("invalid") end
    if r.status=="replace" then
      if r.ordinal<=m.ordinal or not pcall(replace,r.cut) then return retire("invalid") end
      if m.ordinal>0 then m.skipped=m.skipped+r.ordinal-m.ordinal-1 end
      m.received=net.now()
    elseif r.ordinal~=m.ordinal or not m.data then return retire("invalid") end
    if net.now()>=math.min(m.deadline,r.expires) then return retire("expired",750) end
    m.last,m.ticket,m.ordinal,m.deadline=net.now(),r.ticket,r.ordinal,r.expires
    if r.ticket>=3 then m.failures=0 end
    m.status="live"
    if not m.socket:ack(r.ticket) then return retire("lost",750) end
    return r
  end
  function m.panels(send)
    local d=m.check()
    if not d then return end
    local ok,left=pcall(C.view,d.panel,d.cut,send)
    if not ok then return retire("panel_error") end
    if not m.check() then return end
    local valid,right=pcall(I.view,d.inspector,d.picks)
    if not valid then return retire("panel_error") end
    if m.check() then return left,right end
  end
  local function approve()
    m.approval=m.approval+1
    m.failures=0
    begin()
  end
  function m.update(msg)
    -- Stop belongs to the whole approval, including a retry that may
    -- have started between pointer-down and dispatch.
    if msg.kind=="stop" and (m.socket or m.retry) and
       (msg.approval==m.approval or msg.generation==m.generation) then
      return retire("stopped")
    end
    m.check()
    if msg.kind=="clock" then
      if m.retry and net.now()>=m.retry then begin() end
    elseif msg.generation==m.generation then
      local k=msg.kind
      if k=="allow" and (m.status=="preview" or m.status=="stopped" or m.status=="panel_error") then approve()
      elseif k=="cut" and m.socket then retire("offline",3000)
      elseif k=="link" then
        m.link=(m.link+1)%3
        if m.socket then begin() end
      elseif k=="watch_ready" and m.socket then return deliver()
      elseif k=="panel" and m.data and msg.version==m.version then
        if not pcall(function()
          C.update(m.data.panel,msg.event,m.data.cut)
          select(m.data)
        end) then retire("invalid") end
        m.check()
      end
    end
  end
  if opt.allow then approve() end
  return m
end
return W

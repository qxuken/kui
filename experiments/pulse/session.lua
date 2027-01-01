-- One approved read. accept(bytes, previous, ordinal) returns a managed
-- value or raises. Only the application knows what those bytes mean.
local W={}

function W.new(net,opt,accept)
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
    local ok,socket=pcall(net.open,{addr=opt.addr,grant=opt.grant,generation=m.generation,started=t,link=m.link,control=opt.control~=false},opt.der)
    if ok then
      m.socket=socket
      m.registration=socket.registration and socket:registration()
    else retire("invalid") end
  end
  function m.check()
    local t=net.now()
    if t>=scope["until"] and m.status~="ended" then retire("ended") end
    if m.limit and t>=m.limit and m.limit<scope["until"] and (m.socket or m.retry) then retire("denied") end
    if m.socket and m.socket.terminal then
      local status=m.socket:terminal()
      if status then
        local retry=status=="lost" or status=="expired"
        retire(status,retry and 750 or nil)
      end
    end
    if m.deadline and t>=m.deadline then retire("expired",750) end
    return m.data
  end
  function m.ack_failed()
    -- A queued terminal takes precedence over a transport retry.
    m.check()
    if m.socket then retire("lost",750) end
  end
  local function deliver()
    local r=m.socket:take()
    if not r then return end
    if r.status~="replace" and r.status~="confirm" then
      local retry=r.status=="lost" or r.status=="expired"
      return retire(r.status,retry and 750 or nil)
    end
    if r.ticket~=m.ticket+1 or r.expires>scope["until"] then return retire("invalid") end
    if r.limit then
      m.limit=r.limit
      if net.now()>=m.limit then return m.check() end
    end
    if r.status=="replace" then
      if r.ordinal<=m.ordinal then return retire("invalid") end
      local ok,value=pcall(accept,r.payload,m.data,r.ordinal)
      if not ok or value==nil then return retire("invalid") end
      m.data=value
      if m.ordinal>0 then m.skipped=m.skipped+r.ordinal-m.ordinal-1 end
      m.received=net.now()
    elseif r.ordinal~=m.ordinal or m.data==nil then return retire("invalid") end
    m.check()
    if not m.socket then return end
    if net.now()>=math.min(m.deadline,r.expires) then return retire("expired",750) end
    m.last,m.ticket,m.ordinal,m.deadline=net.now(),r.ticket,r.ordinal,r.expires
    if r.ticket>=3 then m.failures=0 end
    m.status="live"
    if m.check()==nil then return end
    if not m.socket:ack(r.ticket) then return m.ack_failed() end
    return r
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
      elseif k=="watch_ready" and m.socket and msg.registration==m.registration then return deliver()
      end
    end
  end
  function m.close(reason) retire(reason or "stopped") end
  if opt.allow then approve() end
  return m
end
return W

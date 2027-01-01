local Session,Wire=require("session"),require("occurrence_wire")
local P=require("pipe")
local W={}

function W.new(net,opt,C,I)
  local scope=opt.grant.scope
  local m
  local function select(d)
    m.serial=m.serial+1
    d.picks=P.subset(d.original,C.select(d.panel,d.cut),"chosen",tostring(m.serial))
    if I.receive then I.receive(d.inspector,d.picks) end
    m.version=m.version+1
  end
  local function replace(bytes,previous)
    local c=Wire.decode(net,bytes)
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
    local d=previous or {panel=C.init(),inspector=I.init()}
    d.original,d.cut=c,copy
    if C.receive then C.receive(d.panel,copy) end
    select(d)
    return d
  end
  m=Session.new(net,opt,replace)
  function m.panels(send)
    local d=m.check()
    if not d then return end
    local ok,left=pcall(C.view,d.panel,d.cut,send)
    if not ok then return m.close("panel_error") end
    if not m.check() then return end
    local valid,right=pcall(I.view,d.inspector,d.picks)
    if not valid then return m.close("panel_error") end
    if m.check() then return left,right end
  end
  local dispatch=m.update
  function m.update(msg)
    if msg.kind~="panel" then return dispatch(msg) end
    if m.check() and msg.generation==m.generation and msg.version==m.version then
      if not pcall(function()
        C.update(m.data.panel,msg.event,m.data.cut)
        select(m.data)
      end) then m.close("invalid") end
      m.check()
    end
  end
  return m
end
return W

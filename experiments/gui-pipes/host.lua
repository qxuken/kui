local B,P=require("bridge"),require("pipe")
local C=require("consumer")
local kit=require("kit.ui")
local input,route,output,stream,name=table.unpack(kui.args)
local saved=route=="saved"

-- Only a configured intermediate panel can publish. Subset validation
-- and reconstruction happen against the original input owned by the host.
local function project(m)
  local keys=C.select(m.state,m.cut)
  return P.subset(m.original,keys,name,tostring(m.serial+1))
end

local function write(m)
  B.write(output,m.result,stream,m.paused and "stopped" or m.status or "unavailable")
  m.at=os.time()
end

local function refresh(m,changed)
  if not output then return end
  local result
  if m.cut and not m.paused then
    local ok,value=pcall(project,m)
    if ok then result=value end
    m.refused=not ok
  else
    m.refused=false
  end
  if not changed and m.result and result and P.same_members(m.result,result) then return end
  m.serial,m.result=m.serial+1,result
  write(m)
end

local function poll(m)
  local cut,source=B.read(input,saved)
  if not cut then
    if m.status==source then return end
    m.cut,m.original,m.stream,m.state,m.status=nil,nil,nil,nil,source
  else
    if m.stream~=source or not m.cut or cut.epoch~=m.cut.epoch or
        cut.dataset~=m.cut.dataset or cut.issuer~=m.cut.issuer then
      m.state=C.init()
    elseif m.cut.revision==cut.revision then return end
    m.generation=m.generation+1
    m.original=output and kui.json.decode(kui.json.encode(cut)) or nil
    m.cut,m.stream,m.status=cut,source,nil
    if C.receive then C.receive(m.state,cut) end
  end
  refresh(m,true)
end

function init()
  if output then assert(type(C.select)=="function","Intermediate panel requires C.select") end
  local m={generation=0,serial=0}
  poll(m)
  return m
end
-- A saved input is read once. An intermediate still heartbeats its own output.
local timer=(not saved or output) and B.watch(150)
function update(msg)
  local m=model
  if msg.kind=="pipe_poll" then
    if not saved then poll(m) end
    if output and m.at~=os.time() then write(m) end
  elseif output and msg.kind=="pipe_pause" then
    m.paused=not m.paused
    refresh(m,true)
  elseif msg.kind=="pipe_event" then
    if not saved then poll(m) end
    if m.cut and msg.generation==m.generation then
      C.update(m.state,msg.event,m.cut)
      refresh(m,false)
    end
  end
end

function view()
  local c=model.cut
  local function send(event)
    return {kind="pipe_event",generation=model.generation,event=event}
  end
  local caption=c and string.format("%s   /   %s   •   %d visible   •   Partial tail   •   %s",
    route,c.dataset,#c.rows,c.path) or ("Input "..model.status)
  local status=model.paused and "Paused" or model.refused and "Refused" or
    (model.result and (#model.result.rows.." out") or "Waiting")
  return column {width="grow",height="grow",bg="#f1f5f6",window_title="Pipes  /  "..(name or route),
    kit.settings({skin="neutral",appearance="light",roles={accent="#087864"}}),
    row {width="grow",height=46,bg="#162e39",cross_align="center",pad={x=18},gap=12,
      text(caption,{width="grow",color="#aff5da",size=13,bold=true,max_lines=1,ellipsis=true}),
      output and text(status,{color="#ffffff",size=13,bold=true}) or nil,
      output and kit.button({key="pipe_pause",label=model.paused and "Resume output" or "Pause output",
        on_press={kind="pipe_pause"}}) or nil},
    c and C.view(model.state,c,send) or column{pad=24,text(saved and "Cannot open this copy. Check the workspace and reopen." or "Waiting for an available input.",{size=18,color="#152f3b"})} }
end

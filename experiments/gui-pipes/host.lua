local B,P=require("bridge"),require("pipe")
local C=require("consumer")
local kit=require("kit.ui")
local input,route,output,stream,name=table.unpack(kui.args)
if output=="" then output,name=nil,nil end
local saved=route=="saved"
local copy=kui.args[6]=="saved" or saved
local title=(kui.args[7] or "Panel").."  /  from "..route
local audience=kui.args[8] or "downstream"

-- Only a configured intermediate panel can publish. Subset validation
-- and reconstruction happen against the original input owned by the host.
local function project(m)
  local keys=C.select(m.state,m.cut)
  return P.subset(m.original,keys,name,tostring(m.serial+1))
end

local function write(m)
  B.write(output,m.result,stream.."."..m.session,m.paused and "stopped" or m.status or "unavailable",m.origin)
end

local function refresh(m,changed)
  if not output then return end
  local result
  m.limit=false
  if m.cut and not m.paused then
    local ok,value=pcall(project,m)
    if ok then result=value end
    m.refused=not ok
    m.limit=not ok and #m.original.path+#name+#m.original.revision+2>384
  else
    m.refused=false
  end
  if not changed and m.result and result and P.same_members(m.result,result) then return end
  -- A slow reader can skip an interruption. Rotate the output stream on
  -- recovery, including when only the upstream stream changed between polls.
  if result and (not m.result or m.reset) then m.session=m.session+1 end
  m.reset=false
  m.serial,m.result=m.serial+1,result
  write(m)
end

local function poll(m)
  local cut,source,origin=B.read(input,saved)
  m.origin=saved and "saved" or origin
  if not cut then
    if m.status==source then return end
    m.cut,m.original,m.stream,m.state,m.status=nil,nil,nil,nil,source
  else
    if m.stream~=source or not m.cut or cut.epoch~=m.cut.epoch or
        cut.dataset~=m.cut.dataset or cut.issuer~=m.cut.issuer then
      m.state=C.init()
      m.reset=true
      m.reopened=m.generation>0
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
  local m={generation=0,serial=0,session=0,paused=false,control=0}
  poll(m)
  return m
end
-- A saved input is read once. An intermediate still heartbeats its own output.
local timer=not saved and B.follow(input) or output and B.watch(500)
function update(msg)
  local m=model
  if B.is_poll(msg) then
    if not saved then poll(m) end
    if output and B.due() then write(m) end
  elseif output and msg.kind=="pipe_pause" then
    if msg.control~=m.control or type(msg.paused)~="boolean" or m.paused==msg.paused then return end
    if not saved and m.paused then poll(m) end
    m.control=m.control+1
    m.paused=msg.paused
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
  if c and model.reopened then caption="Input reset  /  "..caption end
  if copy or model.origin=="saved" then caption="Saved copy  /  "..caption
  elseif model.origin=="fixed" then caption="Pinned window  /  "..caption end
  local status=model.paused and "Paused" or model.limit and "Path limit" or model.refused and "Refused" or
    (model.result and (#model.result.rows.." out") or "Waiting")
  return column {width="grow",height="grow",bg="#f1f5f6",window_title=title,
    kit.settings({skin="neutral",appearance="light",roles={accent="#087864"}}),
    row {width="grow",height=46,bg="#162e39",cross_align="center",pad={x=18},gap=12,
      text(caption,{width="grow",color="#aff5da",size=13,bold=true,max_lines=1,ellipsis=true}),
      output and text(status,{color="#ffffff",size=13,bold=true}) or nil,
      output and kit.button({key="pipe_pause",label=model.paused and "Resume output" or "Pause output",
        on_press={kind="pipe_pause",control=model.control,paused=not model.paused}}) or nil},
    output and column {width="grow",height=46,pad={x=18,y=4},gap=3,bg="#e1f0ec",
      row {width="grow",gap=12,
        text("To "..audience,{color="#15483f",size=13,bold=true}),
        text("Sent copies cannot be recalled.",{color="#15483f",size=13})},
      text(model.paused and (saved and "Resume sends the current selection." or "Input still updates. Resume sends the current selection.")
        or "Only selected rows are sent. Pause stops new deliveries.",{color="#15483f",size=13,max_lines=1,ellipsis=true})} or nil,
    c and C.view(model.state,c,send) or column{pad=24,text(saved and "Cannot open this copy. Check the workspace and reopen." or "Waiting for an available input.",{size=18,color="#152f3b"})} }
end

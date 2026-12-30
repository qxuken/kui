local B=require("bridge")
local C=require("consumer")
local kit=require("kit.ui")
local input,saved=kui.args[1],kui.args[2]=="saved"

local function poll(m)
  local cut,stream=B.read(input,saved)
  if not cut then
    m.cut,m.stream,m.state,m.status=nil,nil,nil,stream
    return
  end
  if m.stream~=stream or not m.cut or cut.epoch~=m.cut.epoch or
      cut.dataset~=m.cut.dataset or cut.issuer~=m.cut.issuer then
    m.state=C.init()
  elseif m.cut.revision==cut.revision then return end
  m.generation=m.generation+1
  m.cut,m.stream,m.status=cut,stream,nil
  if C.receive then C.receive(m.state,cut) end
end

function init()
  local m={generation=0}
  poll(m)
  return m
end
-- Opening a saved copy is a single read. Later saves affect only future opens.
local timer=not saved and B.watch(150)
function update(msg)
  if msg.kind=="pipe_poll" then if not saved then poll(model) end
  elseif model.cut and msg.kind=="pipe_event" and msg.generation==model.generation then
    C.update(model.state,msg.event,model.cut)
  end
end

function view()
  local c=model.cut
  local function send(event)
    return {kind="pipe_event",generation=model.generation,event=event}
  end
  local caption=c and string.format("%s   /   %s   •   %d visible   •   Partial tail   •   %s",
    kui.args[2],c.dataset,#c.rows,c.path) or ("Input "..model.status)
  return column {width="grow",height="grow",bg="#f1f5f6",window_title="Pipes  /  "..kui.args[2],
    kit.settings({skin="neutral",appearance="light",roles={accent="#087864"}}),
    row {width="grow",height=46,bg="#162e39",cross_align="center",pad={x=18},
      text(caption,{color="#aff5da",size=13,bold=true,max_lines=1,ellipsis=true})},
    c and C.view(model.state,c,send) or column{pad=24,text(saved and "Cannot open this copy. Check the workspace and reopen." or "Waiting for an available input.",{size=18,color="#152f3b"})} }
end

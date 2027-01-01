-- Staged next to unchanged Harbor. Only this connector knows Harbor's model.
require("harbor")
local start, step = init, update
local P, B = require("pipe"), require("bridge")
local epoch, path = kui.args[2], kui.args[3]
-- Harbor has only HH:MM:SS. Stamp observation at export, in whole seconds,
-- clamped to the last observation. Startup events intentionally tie.
local dates, latest = {}, 0
local function export(m)
  local rows, keep, now = {}, {}, os.time()*1000
  for i=#m.events,1,-1 do
    local e=m.events[i]
    latest=dates[e.id] or math.max(latest,now)
    keep[e.id]=latest
    rows[#rows+1]={id=string.format("%016d",e.id),ms=latest,category=e.tag,label=e.line,
      bytes=e.tag=="READ" and tonumber(e.line:match("(%d+) B$")) or nil}
  end
  dates=keep
  B.write(path,{contract=P.contract,issuer="harbor.local",dataset="activity",epoch=epoch,
    revision=tostring(m.serial),window="tail32",coverage="partial",path="monitor",rows=rows},epoch)
end
function init()
  local m=start()
  for _=1,tonumber(kui.args[4]) do
    model=m
    step({kind="scan"})
  end
  export(m)
  return m
end
function update(msg)
  step(msg)
  export(model)
end

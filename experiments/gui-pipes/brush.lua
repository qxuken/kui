local P=require("pipe")
local M={}
function M.new()
  return {mode="recent", ids={}, serial=0}
end
local function copy(t)
  local result={}
  for k,v in pairs(t) do result[k]=v end
  return result
end

local function apply(m,e)
  local k=e.kind
  if k=="input" then
    m.input=e.cut
    if m.mode~="recent" then return false end
  elseif k=="recent" then
    m.mode,m.base="recent",nil
  elseif k=="stop" then
    m.mode,m.base="stopped",nil
  elseif k=="recall" and e.cut then
    m.mode,m.base,m.ids="saved",e.cut,{}
    for _,r in ipairs(m.base.rows) do m.ids[P.key(m.base,r)]=true end
  elseif k=="clear" or k=="pin" or k=="toggle" then
    local base=m.base or m.input
    if not base or m.mode=="stopped" then return false end
    if k=="toggle" then
      local found=false
      for _,r in ipairs(base.rows) do if r.id==e.id and P.key(base,r)==e.key then found=true end end
      if not found then return false end
      m.ids[e.key]=not m.ids[e.key] or nil
    elseif k=="clear" then m.ids={} end
    m.mode,m.base="fixed",base
  else return false end
  if m.mode=="recent" or m.mode=="stopped" then
    m.ids={}
    if m.input and m.mode=="recent" then
      for i=math.max(1,#m.input.rows-7),#m.input.rows do m.ids[P.key(m.input,m.input.rows[i])]=true end
    end
  end
  m.serial=m.serial+1
  local base=m.base or m.input
  if m.mode=="saved" then
    -- Reopening a copy changes the publishing stream, never its ancestry.
    m.output=copy(base)
    m.output.revision=tostring(m.serial)
  elseif base and m.mode~="stopped" then
    local keys={}
    for key in pairs(m.ids) do keys[#keys+1]=key end
    local ok,result=pcall(P.subset,base,keys,m.mode,tostring(m.serial))
    if not ok then return nil,"Projection refused. Check input or path length." end
    m.output=result
  else
    m.output=nil
  end
  return true
end
function M.step(m,e)
  if e.serial and e.serial~=m.serial then return false end
  local next=copy(m)
  next.ids=copy(m.ids)
  local changed,err=apply(next,e)
  if err then
    m.note=err
    if e.kind~="input" then return false end
    -- A failed live replacement must retire the old publication.
    m.serial,m.input,m.output,m.stream=m.serial+1,nil,nil,"unavailable"
    m.ids={}
    return true
  end
  if changed or e.kind=="input" then
    m.base,m.input,m.output=next.base,next.input,next.output
    m.mode,m.serial,m.ids=next.mode,next.serial,next.ids
  end
  return changed
end
return M

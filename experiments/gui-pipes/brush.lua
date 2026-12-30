local P=require("pipe")
local M={}
function M.new()
  return {mode="recent", ids={}, serial=0}
end
function M.step(m,e)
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
    for _,r in ipairs(m.base.rows) do m.ids[r.id]=true end
  elseif k=="clear" or k=="pin" or k=="toggle" then
    local base=m.base or m.input
    if not base or m.mode=="stopped" then return false end
    if k=="toggle" then
      local found=false
      for _,r in ipairs(base.rows) do if r.id==e.id and P.key(base,r)==e.key then found=true end end
      if not found then return false end
      m.ids[e.id]=not m.ids[e.id] or nil
    elseif k=="clear" then m.ids={} end
    m.mode,m.base="fixed",base
  else return false end
  if m.mode=="recent" or m.mode=="stopped" then
    m.ids={}
    if m.input and m.mode=="recent" then
      for i=math.max(1,#m.input.rows-7),#m.input.rows do m.ids[m.input.rows[i].id]=true end
    end
  end
  m.serial=m.serial+1
  local base=m.base or m.input
  m.output=base and m.mode~="stopped" and P.project(base,m.ids,m.mode,tostring(m.serial)) or nil
  return true
end
return M

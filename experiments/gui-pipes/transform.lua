-- A transform is a new producer. It can create rows but cannot choose
-- upstream identity, coverage, revision, output epoch or the recorded path.
local B,P,T=require("bridge"),require("pipe"),require("mapper")
local input,output,stream,mode=table.unpack(kui.args)
local saved=mode=="saved"
local dataset=T.dataset
assert(type(T.transform)=="function" and type(dataset)=="string","invalid transform")

local function derive(m,c)
  local path=table.concat({c.path,c.issuer,c.dataset,c.epoch,m.lastStream,dataset..":"..c.revision},"/")
  local rows=T.transform(c)
  assert(type(rows)=="table" and getmetatable(rows)==nil,"expected plain array")
  for _,r in next,rows do
    assert(type(r)=="table" and getmetatable(r)==nil,"expected plain rows")
  end
  return P.validate{contract=P.contract,issuer="local.transform",dataset=dataset,
    epoch=stream.."."..m.scope,revision=tostring(m.serial),coverage="partial",
    window="tail32",path=path,rows=rows}
end
local function publish(m)
  B.write(output,m.result,stream.."."..m.session,m.status,m.origin)
end
local function refresh(m)
  local c,status,origin=B.read(input,saved)
  m.origin=saved and "saved" or origin
  local scope=c and table.concat({c.issuer,c.dataset,c.epoch},"/")
  if status==m.lastStream and (c~=nil)==(m.rev~=nil) and (not c or (scope==m.identity and c.revision==m.rev)) then
    if B.due() then publish(m) end
    return
  end
  local reset=status~=m.lastStream or scope~=m.identity or not m.result
  if c and scope~=m.identity then m.scope,m.identity=m.scope+1,scope end
  m.serial=m.serial+1
  m.lastStream,m.rev=status,c and c.revision
  m.result,m.status=nil,status
  if c then
    local ok,result=pcall(derive,m,c)
    if ok then
      if reset then m.session=m.session+1 end
      m.result,m.status=result,nil
    else
      print("Transform refused",result)
      m.status="unavailable"
    end
  end
  publish(m)
end
function init()
  local m={session=0,scope=0,serial=0}
  refresh(m)
  return m
end
local timer=saved and B.watch(1000) or B.follow(input)
function update(msg)
  if B.is_poll(msg) then
    if saved then publish(model) else refresh(model) end
  end
end
function view() return column{} end

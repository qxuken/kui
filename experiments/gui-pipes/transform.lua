-- One private host per trusted segment. Each mapper retains its own identity,
-- revision and session. Only the first read and last publication touch the spool.
local B,P=require("bridge"),require("pipe")
local input,output,stream,mode=table.unpack(kui.args)
local saved=mode=="saved"
local stages={}
local function add(name,id)
  local t=require(name)
  assert(type(t.transform)=="function" and type(t.dataset)=="string","invalid transform")
  stages[#stages+1]={dataset=t.dataset,transform=t.transform,stream=id}
end
add("mapper",stream)
for i=5,#kui.args do add("mapper"..(i-3),kui.args[i]) end

local function derive(stage,m,c)
  local path=table.concat({c.path,c.issuer,c.dataset,c.epoch,m.lastStream,stage.dataset..":"..c.revision},"/")
  local rows=stage.transform(c)
  assert(type(rows)=="table" and getmetatable(rows)==nil,"expected plain array")
  for _,r in next,rows do
    assert(type(r)=="table" and getmetatable(r)==nil,"expected plain rows")
  end
  return P.validate{contract=P.contract,issuer="local.transform",dataset=stage.dataset,
    epoch=stage.stream.."."..m.scope,revision=tostring(m.serial),coverage="partial",
    window="tail32",path=path,rows=rows}
end

-- A validated row has only scalar fields. Detach it from the producing
-- module before handing it to a sibling or retaining it for heartbeat.
-- Match decoded cuts even for whole-valued floats and empty arrays.
local function detach(c)
  local rows={}
  for i,r in ipairs(c.rows) do
    rows[i]={id=r.id,ms=math.tointeger(r.ms),category=r.category,label=r.label,
      bytes=r.bytes and math.tointeger(r.bytes)}
  end
  c.rows=rows
  return c
end

local function advance(stage,m,c,status)
  local scope=c and table.concat({c.issuer,c.dataset,c.epoch},"/")
  if status==m.lastStream and (c~=nil)==(m.rev~=nil) and (not c or (scope==m.identity and c.revision==m.rev)) then
    return false
  end
  local reset=status~=m.lastStream or scope~=m.identity or not m.available
  if c and scope~=m.identity then m.scope,m.identity=m.scope+1,scope end
  m.serial=m.serial+1
  m.lastStream,m.rev=status,c and c.revision
  m.available=false
  if c then
    local ok,result=pcall(derive,stage,m,c)
    if ok then
      if reset then m.session=m.session+1 end
      m.available=true
      return true,result,stage.stream.."."..m.session
    end
    print("Transform refused",stage.stream,type(result)=="string" and result or "mapper error")
    status="unavailable"
  end
  return true,nil,status
end
local function publish(m)
  B.write(output,m.result,stages[#stages].stream.."."..m.session,m.status,m.origin)
end
local function refresh(m)
  local c,status,origin=B.read(input,saved)
  -- The decoder tags an empty JSON array. A mapper must be able to
  -- return that same array as ordinary rows in either topology.
  if c and #c.rows==0 then c.rows={} end
  m.origin=saved and "saved" or origin
  for i,stage in ipairs(stages) do
    local changed
    changed,c,status=advance(stage,m.prior[i] or m,c,status)
    if not changed then
      if B.due() then publish(m) end
      return
    end
    if c then c=detach(c) end
  end
  m.result,m.status=c,not c and status or nil
  publish(m)
end
local function state() return {session=0,scope=0,serial=0} end
function init()
  local m=state()
  m.prior={}
  for i=1,#stages-1 do m.prior[i]=state() end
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

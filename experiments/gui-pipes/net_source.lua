local Wire=require("occurrence_wire")
local net,P,S=assert(kui.__watch,"Build kui-cli with --features watch-preview"),require("pipe"),require("provider")
local fs,json=kui.fs,kui.json
local opt=json.decode(fs.read("options"))
local start=os.time()*1000
local maps={}
local issuer,dataset
for i=1,opt.stages do maps[i]=require("map"..i) end

-- Same frozen provider and mapper contracts as the spool hosts. No
-- serialization between these synchronous, trusted calls.
local function detached(rows)
  assert(type(rows)=="table" and getmetatable(rows)==nil)
  local plain={}
  for i,r in pairs(rows) do
    assert(type(r)=="table" and getmetatable(r)==nil)
    plain[i]={}
    for k,v in pairs(r) do
      plain[i][k]=type(v)=="number" and math.tointeger(v) or v
    end
  end
  return plain
end
local function sample(seq)
  local fresh=S.sample(seq,start)
  for k in pairs(fresh) do
    assert(k=="issuer" or k=="dataset" or k=="rows","unknown provider field")
  end
  assert(not issuer or (issuer==fresh.issuer and dataset==fresh.dataset),"provider identity changed")
  issuer,dataset=fresh.issuer,fresh.dataset
  local rev=tostring(seq)
  local cut=P.validate{contract=P.contract,issuer=fresh.issuer,dataset=fresh.dataset,
    epoch=opt.epoch,revision=rev,coverage="partial",window="tail32",path="origin",rows=detached(fresh.rows)}
  for i,t in ipairs(maps) do
    local path=table.concat({cut.path,cut.issuer,cut.dataset,cut.epoch,t.dataset..":"..rev},"/")
    cut=P.validate{contract=P.contract,issuer="local.transform",dataset=t.dataset,
      epoch=opt.epoch,revision=rev,coverage="partial",window="tail32",path=path,rows=detached(t.transform(cut))}
  end
  return cut
end

local function publish(m)
  m.seq=m.seq+1
  local t=kui.now()
  m.pub:publish(Wire.encode(net,sample(m.seq),opt.grants[1].scope))
  if opt.test then fs.append("times",("%d %.3f\n"):format(m.seq,t)) end
end

function init()
  local deadline=net.now()+900000
  for _,g in ipairs(opt.grants) do g.scope["until"]=deadline end
  local pub,addr,cert=net.listen(opt.grants)
  local m={pub=pub,seq=0,start=net.now(),deadline=deadline}
  publish(m)
  fs.write("cert",cert)
  fs.write("tmp",json.encode({addr=addr,["until"]=deadline}))
  fs.rename("tmp","ready")
  return m
end
local timer=kui.timer.every(opt.interval,function() kui.dispatch({kind="publish"}) end)
function update(msg)
  if msg.kind~="publish" or model.failed then return end
  if net.now()>=model.deadline then
    timer:cancel()
    model.pub:withdraw()
    return
  end
  if not model.revoked and ((opt.revoke and net.now()-model.start>=opt.revoke*1000) or
     (opt.test and fs.exists("revoke"))) then
    model.pub:revoke(opt.grants[1].scope.recipient)
    model.revoked=true
    if #opt.grants==1 then
      -- Keep serving terminal denial to readers returning from a partition.
      timer:cancel()
      kui.timer.after(math.max(1,model.deadline-net.now()),function() model.pub:withdraw() end)
      return
    end
  end
  if not pcall(publish,model) then
    timer:cancel()
    model.failed=true
    model.pub:withdraw()
    print("Source refused a replacement. Watch withdrawn.")
  end
end
function view() return column{} end

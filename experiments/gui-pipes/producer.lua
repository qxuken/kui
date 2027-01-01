-- Trusted local provider. Only the host assigns publication identity and coverage.
local P,B,T=require("pipe"),require("bridge"),require("provider")
local path,epoch=kui.args[1],kui.args[2]
local start=os.time()*1000
local function sample(m)
  local fresh=T.sample(m.seq,start)
  for k in pairs(fresh) do
    assert(k=="issuer" or k=="dataset" or k=="rows","unknown provider field")
  end
  local cut=P.validate{contract=P.contract,issuer=fresh.issuer,dataset=fresh.dataset,
    epoch=epoch,revision=tostring(m.seq),coverage="partial",window="tail32",path="origin",rows=fresh.rows}
  assert(not m.issuer or (m.issuer==cut.issuer and m.dataset==cut.dataset),"provider identity changed")
  m.issuer,m.dataset=cut.issuer,cut.dataset
  return cut
end

local function publish(m)
  m.seq=m.seq+1
  local ok,cut=pcall(sample,m)
  if not ok then print("Provider refused",cut) end
  if ok and not m.publishing then m.session=(m.session or 0)+1 end
  m.publishing=ok
  B.write(path,ok and cut or nil,epoch.."."..(m.session or 0),"unavailable")
end
function init()
  local m={seq=0}
  publish(m)
  return m
end
local timer=B.watch(1000)
function update(msg)
  if msg.kind=="pipe_poll" then publish(model) end
end
function view() return column{} end

-- Swap a whole set of readers, only after the successor catches up.
local app, net, Session, addr, link = ...
local active, candidate, visible, floor, incarnation
local function elapsed() return net.now()-app.origin end
local function close(group)
  if not group then return end
  for _,r in ipairs(group) do r.close() end
  group.pool:cut()
end

function app.stage(pool,epoch,serial,count,instance)
  close(candidate)
  local g={pool=pool,epoch=epoch,serial=serial,count=count,instance=instance}
  candidate=g
  local transport={now=net.now,open=function(opt) return pool:open(opt) end}
  for i,template in ipairs(app.grants) do
    local grant={secret=template.secret,scope={}}
    for k,v in pairs(template.scope) do grant.scope[k]=v end
    grant.scope.epoch=instance
    g[i]=Session.new(transport,{addr=addr,link=link,allow=true,grant=grant},function(bytes)
      if i>count then print("unexpected payload") end
      assert(i<=count and #bytes==8)
      local id,n=string.unpack(">I4I4",bytes)
      assert(id==i and n>0)
      return n
    end)
  end
end
function app.reset()
  if active then print('gap '..elapsed()) end
  close(active)
  close(candidate)
  active,candidate,visible=nil,nil,nil
end
function app.deny()
  app.reset()
  print("denied "..elapsed())
end
local function values(g)
  if not g then return end
  local a,b=g[1].check(),g[2].check()
  if not a then return end
  if g.count==1 and g[2].status=="denied" then return {a,0} end
  if g.count==2 and b then return {a,b} end
end
local function update(g,msg)
  if g then for _,r in ipairs(g) do r.update(msg) end end
end
function app.update(msg)
  update(active,msg)
  update(candidate,msg)
  local old,new=values(active),values(candidate)
  if active and not old then
    print("gap "..elapsed())
    close(active)
    active,visible=nil,nil
    app.lost=true
  end
  if new and (incarnation==candidate.instance or not active) and
     (incarnation~=candidate.instance or (new[1]>=floor[1] and new[2]>=floor[2])) and
     (not old or new[1]>=old[1] and new[2]>=old[2]) then
    app.lost=false
    incarnation=candidate.instance
    local retired=active
    active,candidate,old=candidate,nil,new
    print(("switch %d %d %d %d %d"):format(elapsed(),active.epoch,active.serial,new[1],new[2]))
    close(retired)
  end
  if old and (not visible or old[1]~=visible[1] or old[2]~=visible[2]) then
    if visible then assert(old[1]>=visible[1] and old[2]>=visible[2],"visible counter regression") end
    floor,visible=old,old
    print(("sample %d %d %d %d %d"):format(elapsed(),active.epoch,active.serial,old[1],old[2]))
  end
end
function app.tick() app.update({kind="clock"}) end

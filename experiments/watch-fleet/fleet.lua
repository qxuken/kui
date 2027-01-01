-- The existing reader sets its own local cap. Only v2 mTLS enrollment
-- conveys authority here. "secret" is a public source selector in v2.
local net, Session, addr, link = ...
local grants, readers, pubs = {}, {}, nil
local deadline = net.now()+890000
for i=1,2 do
  grants[i] = { secret=("kui.fleet.public.source.number.%04d"):format(i),
    scope={issuer="lab",dataset="meter"..i,meaning="count@1",epoch="demo",
      recipient="viewer",["until"]=deadline} }
end
local app = {grants=grants}
function app.serve(sources) pubs=sources app.tick() end
local start = net.now()
app.origin=start
local seen={0,0}
function app.read(pool)
  local transport = {now=net.now,open=function(opt) return pool:open(opt) end}
  for i,g in ipairs(grants) do
    readers[i]=Session.new(transport,{addr=addr,link=link,allow=true,grant=g},function(bytes)
      seen[i]=seen[i]+1
      assert(#bytes==8)
      local source,n=string.unpack(">I4I4",bytes)
      assert(source==i and n>0)
      return n
    end)
  end
end
function app.update(msg)
  for i,r in ipairs(readers) do
    r.update(msg)
    if r.status~=r.reported or (r.data and net.now() >= (r.report_at or 0)) then
      if r.status~="live" then assert(r.data==nil) end
      print(("watch %d %s %d %d %d %d %d"):format(i,r.status,net.now()-start,
        r.data or 0,r.generation,(r.limit or start)-start,seen[i]))
      r.reported,r.report_at=r.status,net.now()+400
    end
  end
end
local seq=0
function app.tick()
  if pubs then
    if seq%4==0 then
      app.watermark=seq+1
      for i,p in ipairs(pubs) do p:publish(string.pack(">I4I4",i,seq+1)) end
    end
    seq=seq+1
  else app.update({kind="clock"}) end
end
return app

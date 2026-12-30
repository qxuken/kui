-- Folio 1. One shared note. The editor owns the protocol and reconciliation.
local pack,unpack=string.pack,string.unpack
local rev,base,mine,sent,conflict,user=0,"","",nil,false
local ready,pending,author,due=false,false,"",0
local function init(data,name)
  user=name
  rev,base,mine,sent,conflict,author=0,"","",nil,false,""
  if data then
    local flag
    rev,base,mine,sent,flag,author=unpack("<I4s4s4s4Bs1",data)
    conflict=flag==1
    if flag<2 then sent=nil end
  end
end
local function draft()
  return pack("<I4s4s4s4Bs1",rev,base,mine,sent or "",sent and 2 or conflict and 1 or 0,author)
end

-- Conservative three-way merge. If line positions changed or both authors
-- touched one line, keep the entire draft for a human decision.
local function lines(s)
  local t={}
  for line in (s.."\n"):gmatch("(.-)\n") do t[#t+1]=line end
  return t
end
local function merge(old,a,b)
  if a==old or a==b then return b end
  if b==old then return a end
  local x,y,z=lines(old),lines(a),lines(b)
  if #x~=#y or #x~=#z then return nil end
  for i=1,#x do
    if y[i]==x[i] then y[i]=z[i]
    elseif z[i]~=x[i] and y[i]~=z[i] then return nil end
  end
  return table.concat(y,"\n")
end
local function receive(record)
  local kind,nextrev,writer,other=unpack("<c1I4s1s4",record)
  if kind=="S" and pending then return end -- the ordered A/R will cover it
  if nextrev<rev then return end
  if kind=="A" or (sent and other==sent and nextrev==rev+1 and writer==user) then
    -- Commit may have succeeded before a cut. Preserve typing since submission.
    conflict=false
  elseif conflict then
    conflict=mine~=other
  else
    local result=merge(base,mine,other)
    conflict=result==nil
    if result then mine=result end
  end
  ready,rev,base,author,sent,pending=true,nextrev,other,writer,nil,false
end
local function flush(now,send)
  if ready and not pending and not conflict and mine~=base and #mine<=60000 then
    if now<due then return false,due end
    if send(pack("<c1I4s4","W",rev,mine)) then sent,pending=mine,true return true end
    return false,now+.25
  end
end
local function update(m,now)
  if m.note=="edit" then mine,due=m.change.text,now+.32
  elseif conflict and m.version==rev then
    if m.note=="use" then mine=base
    elseif m.note=="both" then mine=base.."\n\n"..mine
    elseif m.note~="keep" then return end
    conflict,due=false,now
  end
end

-- A proposal is safe to discard. Each tick starts at the viewer's last
-- accepted checkpoint. Network and file effects happen only on acceptance.
return function(bytes)
  local event,now,flags,name,data,session,value,record,action,version=
    unpack("<c1dBs1s4s4s4s4s1I4",bytes)
  init(#data>0 and data or nil,name)
  ready,pending,due=false,false,0
  if #session>0 then
    local r,p
    r,p,due=unpack("<BBd",session)
    ready,pending=r==1,p==1
  end
  if flags&2==0 or event=="O" then ready,pending=false,false end
  if flags&4~=0 then update({note="edit",change={text=value}},now) end
  if #action>0 then update({note=action,version=version},now) end
  local out=""
  if event=="O" then out="FOLIO/01"..pack("s1",user)
  elseif event=="D" then receive(record) end
  local _,wake=flush(now,function(b) out=b return true end)
  local status=#mine>60000 and "Too large to share" or conflict and "Review changes" or
    flags&1==0 and "Private draft" or not ready and "Waiting to reconnect" or
    pending and "Sending…" or mine~=base and "Pending changes" or "In sync"
  local n=0
  for _ in mine:gmatch("%S+") do n=n+1 end
  local detail=("%d words   ·   v%d%s"):format(n,rev,author~="" and ("  /  "..author) or "")
  local heading=conflict and ("Also edited by "..author.."  ·  Shared version "..rev) or ""
  local function field(key,v) return pack("<s1s4",key,v) end
  return pack("<ds4s4s4I4",wake or 0,draft(),pack("<BBd",ready and 1 or 0,pending and 1 or 0,due),out,rev)
    ..field("value",mine)..field("status",status)..field("detail",detail)
    ..field("conflict",heading)..field("shared",conflict and (base=="" and "(empty)" or base) or "")
end

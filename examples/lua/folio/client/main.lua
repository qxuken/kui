-- Folio prototype. One shared note. The editor owns the protocol and reconciliation.
local pack,unpack=string.pack,string.unpack
local rev,base,mine,sent,conflict,user=0,"","",nil,false
local ready,pending,author,due=false,false,"",0
local token,operation,candidate,head,expired,rollback,point
local function init(data,name)
  operation,head,expired,rollback="",string.rep("\0",8),false,false
  point=string.rep("\0",24)
  token=string.rep("\0",16)
  user=name
  rev,base,mine,sent,conflict,author=0,"","",nil,false,""
  if data then
    local flag,pos
    rev,base,mine,sent,flag,author,pos=unpack("<I4s4s4s4Bs1",data)
    if incremental_sync then token=unpack("c16",data,pos) end
    expired=flag==3
    conflict=flag==1 or expired
    if flag~=2 then sent=nil elseif resume_sync then operation=unpack("c32",data,pos+16) end
    if resume_sync then
      local start=pos+16+#operation
      if #data>=start+7 then head=data:sub(start,start+7) end
      if #data==start+31 then point=data:sub(-24) end
    end
  end
end
local function draft()
  return pack("<I4s4s4s4Bs1",rev,base,mine,sent or "",sent and 2 or expired and 3 or conflict and 1 or 0,author)..(incremental_sync and token or "")..(sent and operation or "")..(resume_sync and head..point or "")
end

-- The app owns this protocol. Offsets count UTF-8 bytes, starting at zero.
local function continuation(s,i)
  local c=s:byte(i+1)
  return c and c>=128 and c<192
end
local function splice(a,b)
  local i,j,n=0,0,math.min(#a,#b)
  while i+256<=n and a:sub(i+1,i+256)==b:sub(i+1,i+256) do i=i+256 end
  while i<n and a:byte(i+1)==b:byte(i+1) do i=i+1 end
  while continuation(a,i) do i=i-1 end
  while i+j+256<=n and a:sub(#a-j-255,#a-j)==b:sub(#b-j-255,#b-j) do j=j+256 end
  while i+j<n and a:byte(#a-j)==b:byte(#b-j) do j=j+1 end
  while continuation(a,#a-j) do j=j-1 end
  return i,#a-j,b:sub(i+1,#b-j)
end

local function lines(s)
  local t={}
  for line in (s.."\n"):gmatch("(.-)\n") do t[#t+1]=line end
  return t
end

-- Avoid sending the untouched middle of a note after distant offline edits.
-- Each range refers to the same immutable base.
local function diff(a,b)
  local i,j,text=splice(a,b)
  local one=pack("<BI4I4s4",1,i,j,text)
  if #text<256 then return one end
  local x,y=lines(a),lines(b)
  if #x~=#y then return one end
  local runs,offset={},0
  for n,old in ipairs(x) do
    if old~=y[n] then
      if #runs==32 then return one end
      local p,q,t=splice(old,y[n])
      runs[#runs+1]=pack("<I4I4s4",offset+p,offset+q,t)
    end
    offset=offset+#old+1
  end
  local many=pack("B",#runs)..table.concat(runs)
  return #many<#one and many or one
end

local function replay(record)
  local kind,r,id,writer,mode,pos=unpack("<c1I4c16s1c1",record)
  assert(kind=="A" or kind=="R" or kind=="S" or (resume_sync and (kind=="K" or kind=="U" or kind=="E" or kind=="N")))
  if pending and kind=="S" then return end
  if resume_sync then head,point,record=record:sub(-32,-25),record:sub(-24),record:sub(1,-33) end
  if resume_sync and kind~="S" then
    local op,revision=unpack("<c32I4",record,#record-35)
    assert(sent and op==operation and revision<=r)
    record=record:sub(1,-37)
  end
  local other=base
  if mode=="=" then
    if kind=="A" then
      assert(pending and sent and r==rev+1)
      other=sent
    else
      assert(r==rev and id==token)
    end
  elseif mode=="F" then
    other,pos=unpack("<s4",record,pos)
  else
    local from,parent
    from,parent,pos=unpack("<I4c16",record,pos)
    assert(mode=="P" and from==rev and parent==token and r>rev and r-rev<=32)
    for step=from+1,r do
      local who,count
      who,count,pos=unpack("<s1B",record,pos)
      assert(count>=1 and count<=32)
      local pieces,cursor={},0
      for _=1,count do
        local i,j,text
        i,j,text,pos=unpack("<I4I4s4",record,pos)
        assert(cursor<=i and i<=j and j<=#other and not continuation(other,i) and not continuation(other,j))
        assert(utf8.len(text))
        pieces[#pieces+1]=other:sub(cursor+1,i)..text
        cursor=j
      end
      other=table.concat(pieces)..other:sub(cursor+1)
      assert(#other<=60000)
      -- Lost ACK followed by more remote edits. Merge from our commit.
      if not resume_sync and step==from+1 and who==user and other==sent then base=other end
    end
  end
  assert(pos==#record+1 and #other<=60000 and utf8.len(other))
  token=id
  return kind,r,writer,other
end

-- Try two strictly separated ranges, then the original line merge.
-- Overlapping replacements and ambiguous insertions stay reviewable.
local function merge(old,a,b)
  if a==old or a==b then return b end
  if b==old then return a end
  if incremental_sync then
    local i,j,left=splice(old,a)
    local k,l,right=splice(old,b)
    if j<k then return old:sub(1,i)..left..old:sub(j+1,k)..right..old:sub(l+1) end
    if l<i then return old:sub(1,k)..right..old:sub(l+1,i)..left..old:sub(j+1) end
  end
  local x,y,z=lines(old),lines(a),lines(b)
  if #x~=#y or #x~=#z then return nil end
  for i=1,#x do
    if y[i]==x[i] then y[i]=z[i]
    elseif z[i]~=x[i] and y[i]~=z[i] then return nil end
  end
  return table.concat(y,"\n")
end
local function receive(record)
  local kind,nextrev,writer,other
  if incremental_sync then
    kind,nextrev,writer,other=replay(record)
    if not kind then return end
  else
    kind,nextrev,writer,other=unpack("<c1I4s1s4",record)
    if nextrev<rev or (kind=="S" and pending) then return end
  end
  -- K proves the submitted text was integrated, possibly after rebasing.
  -- Only changes since submission remain local. U needs explicit review.
  if kind=="K" then base=assert(sent) end
  if kind=="E" or expired then
    expired,conflict=true,true
  elseif kind=="U" then
    conflict=mine~=other
  elseif kind=="A" or (not resume_sync and sent and other==sent and nextrev==rev+1 and writer==user) then
    -- Commit may have succeeded before a cut. Preserve typing since submission.
    conflict=false
  elseif conflict then
    conflict=mine~=other
  else
    local result=merge(base,mine,other)
    if result and #result>131072 then result=nil end
    conflict=result==nil
    if result then mine=result end
  end
  ready,rev,base,author,sent,pending=true,nextrev,other,writer,nil,false
end
local function flush(now,send)
  if ready and not pending and not conflict and mine~=base and #mine<=60000 then
    if now<due then return false,due end
    local record
    if resume_sync then operation=candidate end
    if incremental_sync then record=pack("<c1I4c16","W",rev,token)..operation..(resume_sync and head or "")..diff(base,mine)
    else record=pack("<c1I4s4","W",rev,mine) end
    if send(record) then sent,pending=mine,true return true end
    return false,now+.25
  end
end
local function update(m,now)
  if m.note=="edit" then mine,due=m.change.text,now+.32
  elseif conflict and m.version==rev then
    if m.note=="use" then mine=base
    elseif m.note=="both" then
      if #base+2+#mine>131072 then return end
      mine=base.."\n\n"..mine
    elseif m.note~="keep" then return end
    conflict,due,expired=false,now,false
  end
end

-- A proposal is safe to discard. Each tick starts at the viewer's last
-- accepted checkpoint. Network and file effects happen only on acceptance.
return function(bytes)
  local event,now,flags,name,data,session,value,record,action,version=
    unpack("<c1dBs1s4s4s4s4s1I4",bytes)
  init(#data>0 and data or nil,name)
  if resume_sync then candidate=bytes:sub(-32) end
  ready,pending,due=false,false,0
  if #session>0 then
    local r,p
    r,p,due=unpack("<BBd",session)
    ready,pending,rollback=r==1,p==1,r>=2 and r or false
  end
  if flags&2==0 or event=="O" then ready,pending=false,false end
  if flags&4~=0 then update({note="edit",change={text=value}},now) end
  if #action>0 then update({note=action,version=version},now) end
  local out=""
  if event=="O" then
    if resume_sync then
      out="FOLIO/06"..pack("<s1I4c16",user,rev,token)..point
      if sent then
        out=out.."?"..operation..head -- Ask about the in-flight write before sending newer text.
      elseif rev>0 and not conflict and mine~=base and #mine<=60000 then
        operation=candidate
        out=out.."+"..operation..(resume_sync and head or "")..diff(base,mine)
        sent,pending=mine,true
      end
    elseif incremental_sync then out="FOLIO/02"..pack("<s1I4c16",user,rev,token)
    else out="FOLIO/01"..pack("s1",user) end
  elseif event=="D" then
    rollback=resume_sync and ({B=2,C=3,X=4})[record]
    if rollback then ready,pending=false,false else receive(record) end
  end
  local _,wake=flush(now,function(b) out=b return true end)
  local status=rollback==3 and "Client saw newer or different history" or rollback==4 and "History unavailable · Draft held" or rollback and "Database rollback · Draft held" or expired and "Receipt expired · Review" or #mine>60000 and "Too large to share" or conflict and "Review changes" or
    flags&1==0 and "Private draft" or not ready and "Waiting to reconnect" or
    pending and "Sending…" or mine~=base and "Pending changes" or "In sync"
  local n=0
  for _ in mine:gmatch("%S+") do n=n+1 end
  local detail=("%d words   ·   v%d%s"):format(n,rev,author~="" and ("  /  "..author) or "")
  if rollback or expired then detail=detail.."  /  "..status end
  local heading=conflict and #base+2+#mine>131072 and "Shorten the draft to keep both (128 KiB limit)" or expired and "Outcome unknown. Compare before sending again." or conflict and ("Also edited by "..author.."  ·  Shared version "..rev) or ""
  local function field(key,v) return pack("<s1s4",key,v) end
  return pack("<ds4s4s4I4",wake or 0,draft(),pack("<BBd",rollback or ready and 1 or 0,pending and 1 or 0,due),out,rev)
    ..field("value",mine)..field("status",status)..field("detail",detail)
    ..field("conflict",heading)..field("shared",conflict and (base=="" and "(empty)" or base) or "")
end

-- Folio 1. One shared note. The editor owns the protocol and reconciliation.
local pack,unpack=string.pack,string.unpack
local rev,base,mine,sent,conflict,user=0,"","",nil,false
local ready,pending,author,due=false,false,"",0
local function init(data,name)
  user=name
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

local ink,muted,teal="#213d41","#59706e","#106955"
local function action(label,k)
  return row{key=k,radius=5,pad={x=10,y=7},cursor="pointer",bg="#fcf5e6",hover_bg="#fffdfa",
    role="button",label=label,on_click={note=k,version=rev},text(label,{size=13,color="#733a21",bold=true})}
end
local function view(p)
  local dirty=mine~=base
  local status=#mine>60000 and "Too large to share" or conflict and "Review changes" or
    not p.allowed and "Private draft" or not ready and "Waiting to reconnect" or
    pending and "Sending…" or dirty and "Pending changes" or "In sync"
  local h=math.max(135,math.min(470,p.height-(p.standalone and 285 or 365)-(conflict and 153 or 0)))
  local count=0
  for _ in mine:gmatch("%S+") do count=count+1 end
  return column{width="grow",pad=18,gap=13,bg="#f9f9f3",
    row{width="grow",cross_align="center",
      text("FOLIO    /    01",{family="mono",size=12,bold=true,color=teal}),
      row{width="grow"},text(status,{size=13,bold=true,color=conflict and "#9d4022" or teal})},
    text("Field notes",{size=26,color=ink,bold=true}),
    conflict and column{width="grow",bg="#f5dfbf",pad=10,radius=7,gap=8,
      text("Also edited by "..author.."  ·  Shared version "..rev,{size=13,color="#733a21",bold=true}),
      column{width="grow",height=54,scroll_y=true,clip=true,
        text(base=="" and "(empty)" or base,{size=14,color=ink,width="grow"})},
      row{gap=8,action("Keep mine","keep"),action("Use shared","use"),action("Keep both","both")}}
      or row{height=0},
    column{width="grow",height=h,scroll_y=true,clip=true,bg="#ffffff",radius=7,border={w=1,color="#cddbd6"},
      edit{key="folio-body",label="Field notes",multiline=true,tab_moves_focus=true,
        width="grow",min_height=h-2,pad=15,size=16,line_height=24,color=ink,cursor="text",
        value=mine,placeholder="Write something here…",on_change={note="edit"}}},
    row{width="grow",cross_align="center",
      text(p.saved and "Saved locally" or "In memory only",{size=13,color=muted}),
      row{width="grow"},text(("%d words   ·   v%d%s"):format(count,rev,author~="" and ("  /  "..author) or ""),
        {size=13,color=muted})}}
end
return {init=init,draft=draft,open=function(send) send("FOLIO/01"..pack("s1",user)) end,
  closed=function() pending,ready=false,false end,receive=receive,update=update,flush=flush,view=view}

local P,B,M=require("pipe"),require("bridge"),require("brush")
local kit=require("kit.ui")
local input,output,file,stream=table.unpack(kui.args)
local function publish(m)
  B.write(output,m.output,stream)
  m.at=os.time()
end
local function poll(m)
  local c,status=B.read(input)
  local changed=(c and (not m.input or m.input.revision~=c.revision or m.stream~=status)) or (not c and m.input)
  m.stream=status
  if changed and M.step(m,{kind="input",cut=c}) or m.at~=os.time() then publish(m) end
end
function init()
  local m=M.new()
  m.saved=B.read(file,true)~=nil
  poll(m)
  return m
end
local timer=B.watch(120)
function update(e)
  local m=model
  if e.kind=="pipe_poll" then return poll(m) end
  m.note=nil
  if e.kind=="save" and m.output then
    local ok=pcall(B.write,file,m.output,stream.."-"..m.output.revision)
    m.saved=ok or B.read(file,true)~=nil
    m.note=ok and "Saved a copy" or "Save failed"
    return
  elseif e.kind=="recall" then
    e.cut=B.read(file,true)
    if not e.cut then m.note="No saved copy" return end
  end
  if M.step(m,e) then publish(m) end
end

local ink, green, muted, navy="#152f3b","#08755f","#516b77","#162e39"
local function label(s,size,color,bold,mono)
  return text(s,{size=size or 14,color=color or ink,bold=bold,family=mono and "$kitData" or "$kitUi",
    max_lines=1,ellipsis=true})
end
local function fill() return row{width="grow"} end
local function button(key,title,disabled)
  return kit.button({key=key,label=title,disabled=disabled,on_press={kind=key}})
end
function view()
  local m=model
  local c=m.base or m.input
  local bars,rows,peak,total,known={},{},1,0,0
  local visible=c and c.rows or {}
  for _,r in ipairs(visible) do peak=math.max(peak,r.bytes or 0) end
  for i,r in ipairs(visible) do
    local selected=m.ids[r.id]
    local key=P.key(c,r)
    local msg=m.mode~="stopped" and {kind="toggle",key=key,id=r.id} or nil
    local desc=r.category.." "..r.label..(selected and " selected" or " unselected")
    local height=r.bytes and math.max(4,math.floor(120*r.bytes/peak)) or 4
    bars[i]=column {key="bar"..key,width="grow",height=136,role="button",label=desc,
      cursor="pointer",hover_bg="#345263",on_click=msg,
      column {height="grow"},row {width="grow",height=height,radius=3,bg=selected and "#69e2b8" or "#668490"}}
    if selected and r.bytes then total=total+r.bytes known=known+1 end
    rows[#visible-i+1]=row {key="row"..key,width="grow",height=34,bg=selected and "#e1f5ec" or "#ffffff",
      radius=5,pad={x=10},gap=14,cross_align="center",role="button",label=desc,
      cursor="pointer",on_click=msg,hover_bg="#cceae6",
      label(selected and "[x]" or "[ ]",13,green,true,true),
      label(os.date("!%H:%M:%S",math.floor(r.ms/1000)),13,muted,false,true),
      label(r.category,13,green,true,true),label(r.label,13,ink,false,true)}
  end
  local n=m.output and #m.output.rows or 0
  local mode=({recent="Follow last 8",fixed="Pinned window",saved="Saved copy",stopped="Output stopped"})[m.mode]
  return column {width="grow",height="grow",window_title="Pipes  /  Selection",bg="#f1f5f6",
    kit.settings({skin="neutral",appearance="light",roles={accent=green}}),
    column {width="grow",bg=navy,pad=20,gap=8,
      row {width="grow",cross_align="center",gap=12,label("Activity",23,"#ffffff",true),
        label(c and c.dataset or "Waiting",14,"#adbdca"),fill(),
        label(m.input and "SOURCE LIVE" or "SOURCE OFFLINE",12,m.input and "#69e2b8" or "#ffca8c",true,true)},
      row {width="grow",gap=6,label("Bytes per event",14,"#e4eef3"),fill(),
        label("Peak  "..peak.." B",13,"#adbdca",false,true)},
      row {width="grow",height=136,gap=5,table.unpack(bars)},
      row {width="grow",gap=6,label("Oldest",12,"#adbdca"),fill(),
        label("Mint = selected     /     Click any bar to pin and toggle",12,"#cef3e8"),fill(),label("Newest",12,"#adbdca")}},
    column {width="grow",height="grow",gap=12,pad=18,
      row {width="grow",gap=8,cross_align="center",label(mode,18,ink,true),fill(),
        label(m.note or (n.." selected   /   "..total.." B across "..known.." measured"),14,green,true)},
      row {width="grow",gap=8,cross_align="center",
        button("recent","Follow 8"),button("pin","Pin",not m.output),button("clear","Clear",not m.output),
        button("save","Save copy",not m.output),button("recall","Recall",not m.saved),
        fill(),button("stop","Stop output",m.mode=="stopped")},
      row {width="grow",gap=10,label("Events",17,ink,true),label("UTC   /   newest first",13,muted),fill(),
        label(#visible.." visible   •   Partial tail",13,muted)},
      column {width="grow",height="grow",scroll_y=true,gap=2,table.unpack(rows)},
      label("Local copies   /   Stop cuts future delivery. Saved copies remain available.",12,muted)}}
end

local P,B,M=require("pipe"),require("bridge"),require("brush")
local kit=require("kit.ui")
local input,output,file,stream=table.unpack(kui.args)
local function publish(m)
  if m.output and not m.publishing then m.session=(m.session or 0)+1 end
  m.publishing=m.output~=nil
  local origin=m.mode=="fixed" and (m.recalled and "saved" or "fixed")
    or m.mode=="saved" and "saved" or m.inputOrigin
  B.write(output,m.output,stream.."."..(m.session or 0),m.mode=="recent" and m.stream or "stopped",origin)
end
local function poll(m)
  local c,status,origin=B.read(input)
  m.inputOrigin=origin
  local revision=c and c.revision
  local changed=status~=m.lastStream or revision~=m.lastRevision
  local emit=false
  if changed then
    if m.mode=="recent" and status~=m.lastStream then m.publishing=false end
    m.lastStream,m.lastRevision=status,revision
    m.stream=status
    if m.failed then m.note=nil end
    emit=M.step(m,{kind="input",cut=c})
    m.failed=c~=nil and not m.input
  end
  if emit or B.due() then publish(m) end
end
function init()
  local m=M.new()
  m.saved=B.read(file,true)~=nil
  poll(m)
  return m
end
local timer=B.follow(input)
function update(e)
  local m=model
  if B.is_poll(e) then return poll(m) end
  if e.kind=="pipe_changed" then return end
  if e.serial and e.serial~=m.serial then return end
  m.note=nil
  if e.kind=="save" and m.output then
    local ok=pcall(B.write,file,m.output,stream.."-"..m.output.revision,"save")
    m.saved=ok or B.read(file,true)~=nil
    m.note=ok and (kui.args[5]=="session" and "Copy saved for this session" or "Workspace copy saved") or "Save failed"
    return
  elseif e.kind=="recall" then
    e.cut=B.read(file,true)
    if not e.cut then m.note="No saved copy" return end
  end
  if M.step(m,e) then
    if e.kind=="recall" then m.recalled=true
    elseif e.kind=="recent" or e.kind=="stop" then m.recalled=false end
    if e.kind=="recall" or e.kind=="recent" then m.publishing=false end
    publish(m)
  end
end

local ink, green, muted, navy="#152f3b","#08755f","#516b77","#162e39"
local function label(s,size,color,bold,mono)
  return text(s,{size=size or 14,color=color or ink,bold=bold,family=mono and "$kitData" or "$kitUi",
    max_lines=1,ellipsis=true})
end
local function fill() return row{width="grow"} end
local function button(key,title,disabled)
  return kit.button({key=key,label=title,disabled=disabled,on_press={kind=key,serial=key~="stop" and model.serial or nil}})
end
function view(env)
  local narrow=env.viewport_w<565
  local short=env.viewport_h<620
  local m=model
  local c=m.base or m.input
  local bars,rows,peak,total,known={},{},nil,0,0
  local visible=c and c.rows or {}
  for _,r in ipairs(visible) do if r.bytes then peak=math.max(peak or 0,r.bytes) end end
  for i,r in ipairs(visible) do
    local key=P.key(c,r)
    local selected=m.ids[key]
    local msg=m.mode~="stopped" and {kind="toggle",key=key,id=r.id,serial=m.serial} or nil
    local measure=r.bytes and (r.bytes.." B") or "bytes unknown"
    local desc=r.id.." "..r.category.." "..r.label.." "..measure..(selected and " selected" or " unselected")
    local height=r.bytes and r.bytes>0 and math.max(5,math.floor(120*r.bytes/peak)) or 2
    bars[i]=column {key="bar"..key,width="grow",height=136,role="button",label=desc,
      disabled=not msg,cursor=msg and "pointer",hover_bg=msg and "#345263",on_click=msg,
      label(r.bytes==nil and "?" or r.bytes==0 and "0" or "",12,"#ffffff"),
      column {height="grow"},row {width="grow",height=height,radius=3,bg=selected and "#69e2b8" or "#668490"}}
    if selected and r.bytes then total=total+r.bytes known=known+1 end
    rows[#visible-i+1]=row {key="row"..key,width="grow",height=34,bg=selected and "#e1f5ec" or "#ffffff",
      radius=5,pad={x=10},gap=14,cross_align="center",role="button",label=desc,
      disabled=not msg,cursor=msg and "pointer",on_click=msg,hover_bg=msg and "#cceae6",
      label(selected and "[x]" or "[ ]",13,green,true,true),
      label(os.date("!%H:%M:%S",math.floor(r.ms/1000)),13,muted,false,true),
      label(r.category,13,green,true,true),label(r.label,13,ink,false,true)}
  end
  local n=m.output and #m.output.rows or 0
  local mode=({recent="Follow last 8",fixed="Pinned window",saved="Saved copy",stopped="Output stopped"})[m.mode]
  return column {width="grow",height="grow",window_title="Pipes  /  Selection",bg="#f1f5f6",
    kit.settings({skin="neutral",appearance="light",roles={accent=green}}),
    row {width="grow",height=48,bg=navy,pad={x=16},cross_align="center",
      label(m.input and "SOURCE LIVE" or "SOURCE OFFLINE",12,m.input and "#69e2b8" or "#ffca8c",true,true),
      fill(),button("stop","Stop selection",m.mode=="stopped")},
    column {width="grow",height="grow",scroll_y=short,
    column {width="grow",bg=navy,pad={x=18,y=10},gap=8,
      row {width="grow",cross_align="center",gap=12,label("Activity",23,"#ffffff",true),
        label(c and c.dataset or "Waiting",14,"#adbdca")},
      row {width="grow",gap=6,label("Bytes per event",14,"#e4eef3"),fill(),
        label(peak and ("Peak  "..peak.." B") or "No measurements",13,"#adbdca",false,true)},
      row {width="grow",height=136,gap=narrow and 2 or 5,table.unpack(bars)},
      row {width="grow",gap=6,label("Oldest",12,"#adbdca"),fill(),
        label(m.mode=="stopped" and "Choose Follow 8 or Recall to resume" or (narrow and "Mint = picked   /   ? = unknown" or "Mint = selected    /    ? = unknown    /    Click a bar to pin and toggle"),12,"#cef3e8"),fill(),label("Newest",12,"#adbdca")}},
    column {width="grow",height=short and "fit" or "grow",gap=12,pad=18,
      (narrow and column or row) {width="grow",gap=8,cross_align="center",label(mode,18,ink,true),
        label(m.note or (n.." selected   /   "..total.." B across "..known.." with sizes"),14,green,true)},
      (narrow and column or row) {width="grow",gap=8,cross_align="center",
        row{gap=8,button("recent","Follow 8"),button("pin","Pin",not m.output),button("clear","Clear",not m.output)},
        row{gap=8,button("save","Save copy",not m.output),button("recall","Recall",not m.saved)}},
      row {width="grow",gap=10,label("Events",17,ink,true),label(narrow and "Time (UTC)" or "Time (UTC)   /   newest first",13,muted),fill(),
        label(#visible.." visible   •   Partial tail",13,muted)},
      column {width="grow",height=short and "fit" or "grow",scroll_y=not short,gap=2,table.unpack(rows)},
      label((kui.args[5]=="session" and "Session only" or "Workspace copy").."   /   Stop affects this selection only. Copies remain readable.",12,muted)}}}
end

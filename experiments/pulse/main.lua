-- Pulse. Run this directory directly. A separate headless Kui reads
-- metadata, with one private bootstrap exchange over inherited pipes.
local net=assert(kui.__watch,"Build kui-cli with --features watch-preview on macOS or Linux")
local Session=require("session")
local kit=require("kit.ui")
local json=kui.json
local meaning="files.logical-bytes@1"
local function random() return kui.base64.encode(kui.crypto.random(32),{url=true}) end

if kui.args[1]=="--pulse-source" then
  local function sample(m)
    local bytes
    if m.path then
      local info=kui.fs.stat(m.path)
      if not info or not info.file then return false end
      bytes=info.size
    else
      -- Simulated rotating log, with an occasional truncation.
      m.seq=m.seq+1
      bytes=(m.seq%80)*14200+math.floor(27000*(1+math.sin(m.seq/2)))
    end
    if math.type(bytes)~="integer" or bytes<0 then return false end
    m.server:publish(net.encode(bytes))
    return true
  end
  function init()
    local path=json.decode(assert(io.read("l"))).path
    local scope={issuer="local",dataset=path and "file" or "demo",epoch=random(),
      meaning=meaning,recipient="Pulse",["until"]=net.now()+900000}
    local grant={scope=scope,secret=random()}
    local server,addr,cert=net.listen({grant})
    local m={path=path,server=server,seq=0,deadline=scope["until"]}
    if not sample(m) then kui.exit(2) return m end
    io.stdout:write(json.encode({addr=addr,cert=kui.base64.encode(cert),grant=grant}),"\n")
    io.stdout:flush()
    return m
  end
  local timer=kui.timer.every(250,function() kui.dispatch({kind="sample"}) end)
  function update(msg)
    if msg.kind~="sample" then return end
    local ok,valid=pcall(sample,model)
    if net.now()>=model.deadline or not ok or not valid then
      timer:cancel()
      model.server:withdraw()
      kui.timer.after(1200,function() kui.exit(0) end)
    end
  end
  function view() return column{} end
  return
end

local file=kui.args[1]
if file and file:sub(1,1)~="/" then file=kui.cwd.."/"..file end
local links={"Local","Home","Poor"}
local units={"B","KiB","MiB"}
local function accept(bytes,previous)
  local n=net.decode(bytes)
  assert(math.type(n)=="integer" and n>=0)
  local points=previous or {}
  points[#points+1]=n
  if #points>40 then table.remove(points,1) end
  return points
end

-- Wake even when a partition prevents delivery. Idle previews and stopped
-- windows need no clock. The check in view handles a delayed timer.
local timer
local function clock(active)
  if active and not timer then
    timer=kui.timer.every(500,function() kui.dispatch({kind="clock"}) end)
  elseif not active and timer then
    timer:cancel()
    timer=nil
  end
end

local function stop(m,reason)
  clock(false)
  m.turn=m.turn+1
  if m.watch then m.watch.close() end
  if m.child then m.child:kill() end
  m.watch,m.child,m.status=nil,nil,reason
end

local function start(m)
  stop(m,"starting")
  clock(true)
  local turn=m.turn
  m.started=net.now()
  kui.spawn(function()
    local ok,offer=pcall(function()
      local p=kui.process.spawn(kui.process.executable,{"run",kui.dir,"--headless","--no-rename","--","--pulse-source"})
      if turn~=m.turn then p:kill() return end
      m.child=p
      p:write(json.encode({path=file}).."\n")
      p:close()
      local response=json.decode(assert(p:read_line()))
      local s=response.grant.scope
      assert(s.meaning==meaning and s.issuer=="local" and s.recipient=="Pulse" and
        s.dataset==(file and "file" or "demo"))
      response.der=kui.base64.decode(response.cert)
      return response
    end)
    if turn~=m.turn then return end
    if not ok then stop(m,"unavailable") else
      offer.link,offer.allow=m.link,true
      m.watch=Session.new(net,offer,accept)
      local child=m.child
      kui.spawn(function()
        child:try_wait()
        kui.dispatch({kind="source_exit",turn=turn})
      end)
      m.status="opening"
    end
    kui.dispatch({kind="clock"})
  end)
end

function init()
  local m={turn=0,status="preview",link=0,unit=2}
  if not file then start(m) end
  return m
end
function update(msg)
  local m=model
  if msg.turn and msg.turn~=m.turn then return end
  if msg.kind=="choose" then
    local turn=m.turn
    kui.next_frame(function(env)
      if m.turn==turn then
        env.request_files{title="Choose a file to monitor",tag="pulse."..turn}
      end
    end)
    return
  end
  local paths
  if msg.event=="files" and msg.tag=="pulse."..m.turn then paths=msg.files.paths end
  if msg.kind=="drop" and msg.drop.phase=="drop" then paths=msg.drop.paths end
  if paths then
    if #paths==1 then
      stop(m,"preview")
      file=paths[1]
      m.warning=nil
    elseif #paths>1 then
      m.warning="Drop one file at a time."
    end
    return
  end
  if msg.kind=="demo" then
    file=nil
    m.warning=nil
    start(m)
    return
  end
  if msg.kind=="source_exit" then stop(m,"unavailable") return end
  if msg.kind=="start" then start(m) return end
  if msg.kind=="stop" then stop(m,"stopped") return end
  if msg.kind=="unit" then m.unit=msg.unit end
  if not m.watch then
    if msg.kind=="link" then m.link=(m.link+1)%3 end
    if m.status=="starting" and net.now()-m.started>5000 then stop(m,"unavailable") end
    return
  end
  local w=m.watch
  w.update(msg)
  m.link,m.status=w.link,w.status
  if not w.socket and not w.retry then stop(m,w.status) end
end

local ink,muted,accent="#17383C","#486268","#086F61"
local function label(s,size,color,bold)
  return text(s,{size=size,color=color or ink,bold=bold})
end
local function space() return row{width="grow"} end
local descriptions={
  preview="Allow Pulse to watch this file’s size?", stopped="Watch stopped",
  starting="Starting local publisher…",opening="Connecting…",offline="Link cut for three seconds",
  denied="Permission withdrawn",expired="Lease expired. Checking access again…",
  ended="Session ended",unavailable="Could not read a regular file at this path",
  lost="Link lost. Reconnecting…",withdrawn="File unavailable or source withdrawn",
  invalid="Incompatible data",incompatible="Unexpected data profile"
}
function view(env)
  local m=model
  local w=m.watch
  local points=w and w.check()
  local narrow=env.viewport_w<680
  local function button(name,kind,i)
    return kit.button({label=name,key=kind..(i or ""),
      variant=(kind=="start" or (kind=="unit" and m.unit==i)) and "primary" or nil,on_press={
      kind=kind,turn=m.turn,unit=i,generation=w and w.generation}})
  end
  local function fmt(n)
    return (m.unit==1 and tostring(n) or ("%.2f"):format(n/1024^(m.unit-1))).." "..units[m.unit]
  end
  local content
  if points then
    local peak=math.max(table.unpack(points))
    local latest=points[#points]
    local bars={}
    for i=1,40 do
      local n=points[i-40+#points]
      bars[i]=column{width="grow",height=150,column{height="grow"},
        row{width="grow",height=n and math.max(3,math.floor(146.0*n/math.max(1,peak))) or 2,
            radius=2,bg=not n and "#385655" or i==40 and "#FCD985" or "#73DDC4"}}
    end
    content=column{width="grow",gap=16,
      column{width="grow",bg="#133737",pad=22,radius=13,gap=10,
        row{width="grow",cross_align="center",label("CURRENT SIZE",12,"#9BCEC4",true),space(),
          label(#points.." changes shown",13,"#CCECE6")},
        label(fmt(latest),narrow and 29 or 40,"#FFFFFF",true),
        row{width="grow",height=150,gap=narrow and 2 or 5,table.unpack(bars)},
        row{width="grow",label("Earlier",13,"#B6D5D0"),space(),label("Latest",13,"#FCD985",true)}},
      (env.viewport_w<405 and column or row){width="grow",gap=10,cross_align="center",
        label("Peak   "..fmt(peak),16,ink,true),space(),
        row{gap=6,button("B","unit",1),button("KiB","unit",2),button("MiB","unit",3)}},
      label(("%d skipped    ·    Confirmed %.1f s ago"):format(w.skipped,(net.now()-w.last)/1000),14,muted),
      label("Each bar is a received size change. Equal sizes only renew the lease.",14,muted)}
  else
    content=column{width="grow",gap=16,pad=24,radius=12,bg="#FFFFFF",
      label(descriptions[w and w.status or m.status] or "Waiting",22,ink,true),
      label(file and "Pulse checks the file size four times per second. The publisher sends the size over local TLS. File contents stay unread." or "The demo generates sizes for a simulated log. No file is opened.",15,muted),
      label((file and "Pulse follows the path, including replacements. " or "").."Stop clears the chart and ends the publisher. Access lasts up to 15 minutes.",15,muted),
      not m.child and button(file and "Watch size" or "Start demo","start") or nil}
  end
  local frame=column{width="grow",height="grow",window_title="Pulse  /  File size",bg="#F1F6F4",
    kit.settings({skin="neutral",appearance="light",roles={accent=accent}}),
    column{key="files",width="grow",height="grow",scroll_y=true,pad=narrow and 14 or 26,gap=16,
      on_drop={kind="drop",turn=m.turn},drop_bg="#CDEDE0",

      row{width="grow",cross_align="center",label("Pulse",28,ink,true),space(),
        label(points and "LIVE" or "NO DATA",12,accent,true)},
      row{width="grow",cross_align="center",gap=10,
        button("Choose file","choose"),file and button("Demo","demo") or nil,
        label(m.warning or "or drop a file here",13,muted)},
      text(file or "Simulated rotating log",{size=16,color=ink,bold=true,width="grow"}),
      content,
      row{width="grow",gap=9,cross_align="center",button("Link · "..links[m.link+1],"link"),
        w and w.socket and button("Cut link","cut") or row{},space(),
        (m.child or m.status=="starting") and button("Stop","stop") or nil},
      label("Changing the link clears the chart. Unit changes stay local.",13,muted)}}
  if points and not w.check() then return view(env) end
  return frame
end

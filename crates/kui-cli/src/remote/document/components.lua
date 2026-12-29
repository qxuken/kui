-- Trusted local prototype. Only the viewer holds connection controls.
local host=...
local app=host.load{
  assert=assert, error=error, ipairs=ipairs, pairs=pairs, tostring=tostring, tonumber=tonumber,
  math=math, table=table, string=string, utf8=utf8, column=column, row=row, text=text, edit=edit,
}
local allowed,connecting,connected=false,false,false
local cut,retry=0,0
local now,profile,saved=0,host.profile(false),host.initial~=nil
local send
local previous=host.initial
app.init(previous,host.user)

local function persist()
  local data=app.draft()
  if previous==data then saved=true return end
  local ok,result=pcall(function() return host.save and host.save(data) end)
  saved=ok and result
  if saved then previous=data end
end
local function close()
  send=nil
  host.close()
  connecting,connected=false,false
  app.closed()
  persist()
end
local function new_sender()
  local function write(data)
    return write==send and allowed and connected and host.send(data)
  end
  return write
end
local function service(env)
  now=env.now
  if not allowed then return end
  if now<cut or now<retry then env.request_frame_at(now+.15) return end
  if not connecting and not connected then host.connect() connecting=true end
  local drained=false
  for _=1,16 do
    local tag,bytes,delay=host.poll()
    if tag=="idle" then
      if delay then env.request_frame_at(now+math.max(.001,delay)) end
      drained=true
      break
    elseif tag=="closed" then close() retry=now+1 break
    elseif tag=="open" then connected,connecting=true,false send=new_sender() app.open(send)
    elseif tag=="data" then app.receive(bytes) persist() end
  end
  if not drained then env.request_frame_for("service backlog") end
  if connected then
    local changed,next_time=app.flush(now,send)
    if changed then persist() end
    if next_time then env.request_frame_at(next_time) end
  end
end
function on_event(m)
  if m.host and m.control~=host.control then return end
  if m.host=="grant" and host.endpoint then
    allowed,cut,retry=true,0,0
  elseif m.host=="revoke" then
    allowed,cut,retry=false,0,0
    close()
  elseif m.host=="cut" and allowed then
    cut=now<cut and 0 or now+12
    retry=0
    close()
  elseif m.host=="profile" then profile=host.profile(true)
  else app.update(m,now) persist() end
end

local function button(label,k,bg)
  return row{key=k,pad={x=10},height=30,radius=6,cursor="pointer",cross_align="center",
    role="button",label=label,bg=bg or "#314855",hover_bg="#476074",on_click={host=k,control=host.control},
    text(label,{bold=true,size=13,color="#ffffff"})}
end
local function surface(env,p)
  service(env)
  local offline=now<cut
  local state=not allowed and "Sync off" or offline and ("Offline  ·  %ds"):format(math.ceil(cut-now))
    or connected and "Connected" or "Reconnecting"
  return column{width="grow",radius=12,clip=true,bg="#172e38",gap=0,
    row{width="grow",cross_align="center",gap=10,pad={x=16,y=12},
      text(host.user,{size=16,bold=true,color="#ffffff"}),
      text(p.standalone and "Standalone" or p.online and "Embedded" or "Page offline",
           {size=13,color="#b3cbd1"}),
      row{width="grow"},
      text(state,{color=connected and "#99ebce" or "#ffda92",size=13,bold=true}),
      host.endpoint and button(allowed and "Revoke sync" or "Allow sync",allowed and "revoke" or "grant",
        allowed and "#864838" or "#116856") or row{}},
    row{width="grow",gap=8,pad={x=16,y=9},bg="#203946",cross_align="center",
      text(host.endpoint and ("Share with "..host.endpoint) or "No service configured",
        {size=12,color="#dbe8eb"}), row{width="grow"},
      button(profile,"profile"),
      allowed and button(offline and "Reconnect" or "Cut 12s","cut") or row{}},
    app.view{online=connected,allowed=allowed,saved=saved,height=env.viewport_h,standalone=p.standalone}}
end
components={surface=surface}

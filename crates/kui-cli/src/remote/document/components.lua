-- Local semantic controls for ABI 2 and the document worker. The worker
-- proposes bindings, a checkpoint and effects. Native input stays in this VM.
local host=...
local pack,unpack=string.pack,string.unpack
local allowed,connected,connecting,slow=false,false,false,false
local profile,now,cut,retry=host.profile(false),0,0,0
local proc,pending,failure,deferred
local fields,version,session,checkpoint={},0,"",host.initial or ""
local saved,save_id=host.initial~=nil,nil
local serial,event,record,action,action_version=1,"I","","",0
local edited,deadline=nil,0
local duration,accepted,stale=0,0,0
local armed,restarts,retrying=false,0,false
-- Save the checkpoint and latest unsent value together, even while offline.
if checkpoint:sub(1,4)=="KED2" then
  local has,value
  has,checkpoint,value=unpack("<Bs4s4",checkpoint,5)
  if has==1 then edited=value end
end
local function persist(draft,overlay,confirmed)
  saved,save_id=false,nil
  if host.save and #(overlay or "")<=131072 then
    save_id=host.save("KED2"..pack("<Bs4s4",overlay and 1 or 0,draft,overlay or (host.retained and confirmed) or ""))
  end
end

local function close()
  deferred=nil
  host.close(allowed)
  connected,connecting=false,false
  -- An old grant's reply, including its proposed network effect, is unusable.
  serial,event,record,session=serial+1,"C","",""
end
local sent_bytes,received_bytes=0,0
function traffic_probe() return sent_bytes,received_bytes,host.written and host.written() or 0,restarts end

-- The document has already passed the common Mount checks. Keep references
-- to local state so keystrokes and resizes do not wait for a new snapshot.
local document,refs
local function targets(n,r)
  if n.fit_editor then r.container=n end
  if n.type=="edit" then r.editor=n end
  if n.save_status then r.save=n end
  if n.probe then r.detail=n.value end
  if n.reserve then r.reserve=n.reserve end
  for _,child in ipairs(n) do targets(child,r) end
end
local function legacy(data)
  local wake,draft,state,out,rev,pos=unpack("<ds4s4s4I4",data)
  assert(#data<=524288 and #draft<=262144 and #state<=32768 and #out<=65536)
  local values={}
  for _=1,64 do
    if pos>#data then break end
    local key,v,nextpos=unpack("<s1s4",data,pos)
    assert(key:match("^[%w_-]+$") and utf8.len(v))
    values[key],pos=v,nextpos
  end
  assert(pos==#data+1 and values.value and #values.value<=131072)
  return values,wake,draft,state,out,rev
end
local delivered,last_up,last_down=0,0,0
function sync_probe() return version,delivered end
local function apply(data,ms)
  local view,wake,draft,state,out,rev=(host.receive or legacy)(data,checkpoint,edited)
  local values,r=view,nil
  if host.receive then
    r={}
    targets(view,r)
    values={value=assert(r.editor.value),detail=r.detail}
    assert(r.container and r.save and #values.value<=131072)
  end
  if checkpoint~=draft or edited then persist(draft,nil,values.value) end
  -- The grant owns this opaque effect. A cut can cancel it while its
  -- operation ID is being checkpointed. Input remains editable meanwhile.
  if #out>0 then
    local barrier=host.operation_ids and host.save and (save_id or (not saved and -1))
    deferred={bytes=out, barrier=barrier}
  end
  if host.receive then
    host.commit()
    document,refs=view,r
  end
  -- Last accepted service frames, including their length prefixes. Worker
  -- traffic and the enclosing document connection have separate counters.
  if event=="O" then last_up,last_down=0,0 end
  if event=="D" then delivered,last_down=delivered+1,#record+4 end
  fields,version,checkpoint,session,deadline=values,rev,draft,state,wake
  -- ABI 3 carries one intent per turn. An edit superseding a proposal
  -- must be accepted before submitting a choice for the displayed revision.
  if not (host.turn and edited) then action="" end
  event,record,edited=nil,"",nil
  duration,accepted=ms,accepted+1
  retrying=false
end
local function step(env)
  now=env.now
  if not proc then
    if host.reset_base then host.reset_base() end
    proc=host.worker()
  end

  if pending then
    local data,ms=proc:poll()
    if data then
      received_bytes=received_bytes+#data+4
      if pending==serial then apply(data,ms) else stale=stale+1 end
      pending=nil
    else
      -- Watchdog fallback if the process exits without producing a reply.
      env.request_frame_at(now+.25)
      return
    end
  end
  if deferred then
    if deferred.barrier==-1 then allowed=false close() return end
    if deferred.barrier then
      local written=host.saved()
      if math.abs(written)<deferred.barrier then env.request_frame_at(now+.01) return end
      if written<0 then allowed=false close() return end
    end
    if not (allowed and connected and host.send(deferred.bytes)) then
      close() retry=now+1 return
    end
    last_up,deferred=#deferred.bytes+4,nil
  end
  if allowed and not event and action=="" then
    if now<cut or now<retry then env.request_frame_at(now+.15)
    else
      if not connected and not connecting then host.connect() connecting=true end
      local tag,bytes,delay=host.poll()
      if delay then env.request_frame_at(now+math.max(.001,delay)) end
      if tag=="open" then connected,connecting,event=true,false,"O"
      elseif tag=="closed" then close() retry=now+1
      elseif tag=="data" then event,record="D",bytes end
    end
  end
  if deadline>now then env.request_frame_at(deadline) end
  if not event and not edited and action=="" and (deadline==0 or deadline>now) then return end
  if edited and #edited>131072 then return end
  local flags=(allowed and 1 or 0)+(connected and 2 or 0)+(edited and 4 or 0)
  local bytes
  if host.turn then
    bytes=host.turn(event or "T",now,flags,host.user,checkpoint,session,
                    edited,record,not edited and tonumber(action) or nil,action_version,armed and edited~=nil)
    if edited then armed=false end
  else
    bytes=pack("<c1dBs1s4s4s4s4s1I4",event or "T",now,flags,host.user,checkpoint,session,
               edited or "",record,action,action_version)
  end
  sent_bytes=sent_bytes+#bytes+4
  proc:send(bytes,true,slow)
  pending=serial
  env.request_frame_at(now+.25)
end

function on_event(m)
  if m.host and m.control~=host.control then return end
  if m.host=="grant" and host.endpoint then
    allowed,cut,retry=true,0,0
    close()
  elseif m.host=="revoke" then
    allowed,cut,retry=false,0,0
    close()
  elseif m.host=="cut" and allowed then
    cut=now<cut and 0 or now+12
    retry=0
    close()
  elseif m.host=="profile" then profile=host.profile(true)
  elseif m.host=="arm" then armed=not armed
  elseif m.host=="slow" then slow=not slow
  elseif m.host=="restart" then failure=nil retrying=false event="I"
  elseif m.change then
    serial,edited,action=serial+1,m.change.text,""
    persist(checkpoint,edited)
  elseif m.action_id then
    serial,action,action_version=serial+1,m.action_id,version
  elseif m.action then
    serial,action,action_version=serial+1,m.action,m.version
  end
end

local function button(label,k,bg)
  return row{key=k,pad={x=9},height=30,radius=6,cursor="pointer",cross_align="center",
    role="button",label=label,bg=bg or "#314855",hover_bg="#476074",on_click={host=k,control=host.control},
    text(label,{bold=true,size=13,color="#ffffff"})}
end
-- A small allowlist. No guest callbacks, host event names, or raw props.
local function save_status()
  if edited and #edited>131072 then return "Draft too large" end
  if saved then return edited and "Draft saved" or "Saved locally" end
  return save_id and "Saving…" or "In memory only"
end
local function draw(n,h,depth)
  assert(depth<12)
  if n.show and (fields[n.show] or "")=="" then return row{height=0} end
  local k=n.kind
  if k=="space" then return row{width="grow"} end
  if k=="label" then
    local value=n.text or fields[n.bind] or ""
    if n.bind=="$save" then
      value=save_status()
    end
    return text(value,{size=n.size or 13,bold=n.bold,color=n.color or "#213d41"})
  end
  if k=="button" then
    return row{key="guest-"..n.action,radius=5,pad={x=10,y=7},cursor="pointer",bg="#fcf5e6",
      hover_bg="#fffdfa",role="button",label=n.text,on_click={action=n.action,version=version},
      text(n.text,{size=13,color="#733a21",bold=true})}
  end
  if k=="edit" then
    return column{width="grow",height=h,scroll_y=true,clip=true,bg="#ffffff",radius=7,border={w=1,color="#cddbd6"},
      edit{key="surface-editor",label=n.text,multiline=true,tab_moves_focus=true,width="grow",
        min_height=h-2,pad=15,size=16,line_height=24,color="#213d41",cursor="text",
        value=edited or fields[n.bind] or "",placeholder=n.placeholder,on_change={field=n.bind}}}
  end
  assert(k=="row" or k=="column" or k=="scroll")
  local t={width="grow",height=n.height,gap=n.gap,pad=n.pad,bg=n.bg,scroll_y=k=="scroll",clip=k=="scroll"}
  if k=="row" then t.cross_align="center" end
  for i,child in ipairs(n.children) do t[i]=draw(child,h,depth+1) end
  return k=="row" and row(t) or column(t)
end
local function surface(env,p)
  if save_id and math.abs(host.saved())==save_id then saved,save_id=host.saved()>0,nil end
  if not failure then
    local ok,err=pcall(step,env)
    if not ok then
      if proc then proc:stop() end
      proc,pending=nil,nil
      close()
      if host.retained and not retrying then
        -- Rebuild the same installed pack from the accepted checkpoint.
        -- A dead connection loses its session. The grant belongs to this viewer.
        restarts,retrying,event=restarts+1,true,"I"
        env.request_frame_at(now+.001)
      else
        failure,allowed=true,false
      end
      print("component worker: "..tostring(err))
    end
  end
  local offline=now<cut
  local state=failure and "Worker stopped" or retrying and "Restoring…" or not allowed and "Sync off" or offline and ("Offline  ·  %ds"):format(math.ceil(cut-now))
    or connected and "Connected" or "Reconnecting"
  local h=math.max(135,math.min(470,env.viewport_h-(p.standalone and 285 or 365)))
  local body
  if host.receive then
    body=document or row{height=h}
    if refs then
      h=math.max(135,h-(refs.reserve or 0))
      refs.container.height,refs.editor.min_height=h,h-2
      refs.editor.value=edited or fields.value
      refs.save.value=save_status()
    end
  else
    for _,n in ipairs(host.template.children) do
      if n.show and (fields[n.show] or "")~="" then h=math.max(135,h-153) end
    end
    body=draw(host.template,h,1)
  end
  return column{width="grow",radius=12,clip=true,bg="#172e38",
    row{width="grow",cross_align="center",gap=9,pad={x=14,y=12},
      text(host.user,{size=16,bold=true,color="#ffffff"}),
      text(host.runtime.."  /  "..(p.standalone and "Standalone" or p.online and "Embedded" or "Page offline"),
           {size=13,color="#b3cbd1"}),
      row{width="grow"},
      button(slow and "Delay 120 ms" or ("Worker %.1f ms"):format(duration),"slow",slow and "#995820" or nil),
      text(state,{color=connected and "#99ebce" or "#ffda92",size=13,bold=true}),
      failure and button("Restart","restart") or
      host.endpoint and button(allowed and "Revoke sync" or "Allow sync",allowed and "revoke" or "grant",
        allowed and "#864838" or "#116856") or row{}},
    row{width="grow",gap=8,pad={x=14,y=9},bg="#203946",cross_align="center",
      column{
        text(host.endpoint and ("TLS  ·  "..host.endpoint) or "No service configured",
             {size=12,color="#dbe8eb"}),
        connected and text(("↑ %d B    ↓ %d B"):format(last_up,last_down),
                           {size=12,color="#99ebce"}) or row{}},
      row{width="grow"},
      host.retained and button(armed and "Crash armed" or restarts>0 and ("Kill on edit · "..restarts) or "Kill on edit","arm",armed and "#9e382f" or nil) or nil,
      button(profile,"profile"),
      allowed and button(offline and "Reconnect" or "Cut 12s","cut") or row{}},
    body}
end
function semantic_probe()
  return edited or fields.value or "",accepted,duration,stale,pending~=nil or edited~=nil or retrying,fields.detail or "",saved
end
components={surface=surface}

-- Private local IPC. No executable metadata, host resource IDs or viewer
-- actions cross this boundary. One pointer canvas in this experiment.
local pack,unpack=string.pack,string.unpack
local function paint(data,images)
  return drawing(function(p)
    local i=1
    while i<=#data do
      local op=data:byte(i)
      if op==1 then
        local x,y,w,h,c,r,j=unpack("<ffffI4f",data,i+1)
        p:rect(x,y,w,h,c,r)
        i=j
      elseif op==2 then
        local x,y,u,v,w,c,j=unpack("<fffffI4",data,i+1)
        p:segment(x,y,u,v,w,c)
        i=j
      elseif op==3 then
        local id,x,y,w,h,u,v,a,b,j=unpack("<I4ffffffff",data,i+1)
        p:sprite(assert(images[id]),x,y,w,h,u,v,a,b)
        i=j
      else error("bad drawing opcode") end
    end
  end)
end
local function dim(n)
  if n==-1 then return "grow" end
  if n>0 then return math.min(8192,n) end
end
local function decode(data,env,state)
  local animate,dirty,save,n,i=unpack("<BBs2I2",data)
  local images=state.images
  assert(n<=64)
  for _=1,n do
    local id,w,h,bytes,j=unpack("<I4I2I2s4",data,i)
    i=j
    assert(id>0 and id<=64 and #bytes==4*w*h)
    if w*h==0 then
      env.remove_image(assert(images[id]))
      images[id]=nil
    elseif images[id] then env.update_image(images[id],w,h,bytes)
    else images[id]=env.add_image(w,h,bytes) end
  end
  local layers,count={},0
  local function node(depth)
    count=count+1
    assert(count<=256 and depth<=16)
    local tag=data:byte(i)
    i=i+1
    if tag==3 then
      local v,c,size,b,j=unpack("<s2I4fB",data,i)
      i=j
      return text(v,{family="mono",size=math.min(100,size),color=c,bold=b==1})
    end
    local w,h,j=unpack("<ff",data,i)
    i=j
    local t={width=dim(w),height=dim(h)}
    if tag==4 then
      local key,label,click,num,k=unpack("<s1s2s1B",data,i)
      i=k
      state.key=key
      t.key,t.label,t.hoverable,t.layers="guest-canvas",label,true,{}
      if click~="" then t.on_click={guest_click=click} end
      for a=1,num do
        local id,bytes,at=unpack("<I4s4",data,i)
        i=at
        local layer=state.layers[id] or paint(bytes,images)
        layers[id],t.layers[a]=layer,layer
      end
      return canvas(t)
    end
    assert(tag==1 or tag==2)
    local bg,pad,gap,center,num,k=unpack("<I4ffBB",data,i)
    i=k
    t.bg,t.pad,t.gap=bg,{x=pad},gap
    if center==1 then t.cross_align="center" end
    for a=1,num do t[a]=node(depth+1) end
    return (tag==1 and column or row)(t)
  end
  local tree=node(0)
  assert(i==#data+1)
  -- A last write may already be in flight when the user revokes access.
  if dirty==1 and state.slot then state.slot.write(save) end
  state.layers,state.tree,state.animate=layers,tree,animate==1
end

function new_worker(slot)
  local initial=slot and slot.read()
  local flags=slot and (initial and 2 or 1) or 0
  local init=pack("<Bs2",flags,initial or "")
  local proc=launch_worker()
  local state={images={},layers={},slot=slot}
  local pending,clicks,fault=false,"",0
  local last,submitted
  local times,total={},0
  local function update(msg)
    if msg.guest_click and #clicks<2000 then clicks=clicks..pack("<s1",msg.guest_click) end
  end
  -- Early input may overtake the next paint, never a previous delta.
  -- Keep one completed reply until image handles can be updated in view.
  local staged,early,w,h,s
  local function point(pt)
    if pt and state.key then return pack("<s1ffff",state.key,pt.x,pt.y,pt.w,pt.h) end
    return pack("<s1ffff","",0,0,0,0)
  end
  local function submit(now,pt,sample,notify)
    submitted=surface_seq or now
    proc:send(pack("<B",fault)..init..pack("<ffdf",w,h,now,s)..pt..clicks,notify)
    pending,last,init,clicks,fault=true,sample,pack("<Bs2",0,""),"",0
  end
  local function input(now,pt)
    if not state.key or early then return end
    local pos=point(pt)
    local sample=pack("<fff",w,h,s)..pos
    if sample==last and clicks=="" then return end
    if pending then
      local data,ms=proc:poll()
      if not data then return end
      staged={data,ms,submitted}
    end
    submit(now,pos,sample,true)
    early=true
  end
  local function accept(env,data,ms,seq)
    decode(data,env,state)
    if surface_sample then surface_sample(seq,ms,#data) end
    if surface_stats then
      times[#times+1],total=ms,total+#data
      if #times==120 then
        table.sort(times)
        print(("kui worker: 120 replies, median %.3f ms, p95 %.3f ms, mean %.0f B")
          :format(times[60],times[114],total/120))
        times,total={},0
      end
    end
  end
  local function view(env)
    if staged then accept(env,table.unpack(staged)) staged=nil end
    if pending then
      local data,ms=proc:poll()
      if data then
        accept(env,data,ms,submitted)
        pending=false
      end
    end
    local pos=point(state.key and env.pointer_in and env.pointer_in("guest-canvas"))
    w,h,s=env.viewport_w,env.viewport_h,env.scale or 1
    local sample=pack("<fff",w,h,s)..pos
    if not pending and (fault>0 or (state.animate and not early) or last~=sample or #clicks>0) then
      submit(env.now,pos,sample)
    end
    early=false
    if pending or state.animate then env.request_frame_for("worker") end
    return state.tree or text("Starting worker…",{size=14,color="#fcf9f1"})
  end
  return {input=input,view=view, update=update, stop=function() proc:stop() end,
    revoke=function()
      state.slot=nil
      init=pack("<Bs2",3,"")
      last=nil
    end,
    fault=function(n) fault=n end}
end

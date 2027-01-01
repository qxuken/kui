-- Solar Shift. Move vertically to catch crystals and avoid mines.
-- Optional viewer capability. An ordinary runner or a transient play
-- session never reads or writes a save.
local save = kui.storage
local best = save and tonumber(save.read()) or 0
local pose = kui.args[1] == "--pose"
local bench = pose or kui.args[1] == "--bench"
local count = math.floor(math.max(0, math.min(100000, tonumber(kui.args[2]) or 180)))
local frames = tonumber(kui.args[3]) or 360
local mode = bench and (kui.args[4] or "bulk") or "stars"
assert(mode=="single" or mode=="bulk" or mode=="stars" or mode=="gpu", "expected single, bulk, gpu or stars")
local sw, sh, pixels = kui.images.load("sprites.png")
-- Watch reloads keep globals and image registrations in the same VM.
-- Keep their handles separate from the simulation state reset on retry.
solar_images = solar_images or {}
local sheet, exhaust = solar_images.sheet, solar_images.exhaust
local sky, last_flame
local W, H, scale
local previous, ticks = nil, 0
local floor, sin = math.floor, math.sin
local white, mint, pink = 0xfff5dcff, 0x59ffe4ff, 0xff588aff

-- A tiny streamed RGBA image, independent of the static sprite atlas.
local flames = {}
for frame = 1, 8 do
  local texels = {}
  for y = -2, 2 do
    for x = 1, 14 do
      local d = x - math.abs(y) * 4 + (frame * 7 + y * 13) % 4
      local rgba = d < 4 and 0 or d < 8 and 0xff376fff or d < 13 and 0xff9d50ff or white
      texels[#texels + 1] = string.pack(">I4", rgba)
    end
  end
  flames[frame] = table.concat(texels)
end

local function landscape(p)
  -- Banded sky, a sliced setting sun and two layered ridgelines.
  for i = 0, 95 do
    local f = (i / 95)^2
    local r, g, b = floor(17+171*f), floor(14+46*f), floor(43+107*f)
    p:rect(0, i*H/96, W, H/96+1, (r<<24) | (g<<16) | (b<<8) | 255)
  end
  local R = math.min(W*.18,H*.32)
  for i = -48, 48 do
    local span = math.sqrt(1-(i/48)^2)*R
    if i < -8 or i%6 > floor((i+8)/16) then
      local f = (i+48)/96
      p:rect(W*.71-span,H*.60+i*R/48,span*2,R/48+1,
        0xff0000ff | (floor(213-154*f)<<16) | (floor(106+20*f)<<8))
    end
  end
  for layer = 1, 2 do
    for x = 0, W, 5 do
      local a = x/(H*.32)+layer*3
      local y = floor(H*(.72+.085*layer+.056*sin(a*3)+.042*sin(a*7)+.014*sin(a*17))/5)*5
      p:rect(x,y,5,H-y,layer==1 and 0x532771ff or 0x261744ff)
    end
  end
  p:rect(0,H*.93,W,H*.07,0x140f2aff)
  for i=-16,16 do
    p:segment(W*(.5+i*.04),H*.93,W*(.5+i*.062),H,1,0xad53ee88)
  end
  for _, y in ipairs({.93,.94,.96,.99}) do p:rect(0,H*y,W,1,0xdc66ff99) end
end

local function reset(phase)
  local s = {phase=phase, t=0, y=.45, score=0, items={}}
  for i=1,7 do
    s.items[i] = {x=.34+(i-1)*.17, y=.46+.26*sin(i*2.9), mine=i%3==0}
  end
  return s
end

function init() return reset("ready") end

local function playfield(env)
  local w,h=math.max(1,env.viewport_w),math.max(1,env.viewport_h-104)
  return w,h,math.min(1.4,w/760,h/420)
end

local function advance(s, frame)
  local dt = frame.dt
  s.t=s.t+dt
  local target = frame.target or s.y
  if bench then target=.46+.28*sin(s.t*2) end
  s.y=s.y+(math.max(.08,math.min(.88,target))-s.y)*(1-math.exp(-12*dt))
  for i,item in ipairs(s.items) do
    item.x=item.x-dt*math.min(.56,.23+s.score*.003)
    if item.x < -.07 then
      item.x=item.x+1.19
      item.y=.46+.32*sin(i+floor(s.t)*2.3)
      item.taken=false
    end
    if not item.taken and math.abs(item.x-.17)*frame.w<34*frame.scale
        and math.abs(item.y-s.y)*frame.h<25*frame.scale then
      if item.mine then
        if not bench then s.phase="lost" end
      else
        s.score=s.score+1
        if save and s.score>best then
          best=s.score
          save.write(tostring(best))
        end
        item.taken=true
      end
    end
  end
end

function update(msg)
  if msg.kind=="toggle" and not bench then
    if model.phase=="lost" or model.phase=="ready" then model=reset("play")
    elseif model.phase=="play" then model.phase="paused"
    else model.phase="play" end
    previous=nil
  elseif msg.kind=="tick" and (bench or model.phase=="play") then
    -- A held pose reaches its requested tick before the first paint.
    local steps=pose and frames or 1
    for _=1,steps do advance(model,msg) end
    if bench then
      ticks=ticks+steps
      if not pose and ticks>=frames then kui.exit(0) end
    end
  end
end

-- Sample input once per timestamp. Deliver synchronously so this frame
-- paints the resulting state, including the first tick of a benchmark.
local pending = false
local function on_frame(env)
  pending=false
  if previous==env.now or (pose and previous) then return end
  if not bench and model.phase~="play" then return end
  local w,h,k=playfield(env)
  local pointer=not bench and env.pointer_in("flight")
  local dt=bench and 1/120 or math.min(.05,math.max(0,env.now-(previous or env.now)))
  previous=env.now
  update {kind="tick",dt=dt,w=w,h=h,scale=k,target=pointer and pointer.y/h}
end

local function schedule_frame()
  if kui.next_frame and not pending then
    pending=true
    kui.next_frame(on_frame)
  end
end
if bench then schedule_frame() end

-- Each six-number frame names a sheet crop and its destination size.
local crops = {0,0,24,16,12,8, 24,0,24,16,12,8, 48,0,24,16,12,8}
local placements = {}
local xs, ys = {}, {}
local function seeds(w,h)
  for i=1,count do
    local x,y = (i*.754877666)%1, (i*.569840296)%1
    if mode~="stars" then
      x,y=floor(x*w*8)/8,floor(y*h*8)/8
    end
    xs[i],ys[i]=x,y
  end
end

-- Cache the starting positions and frames. The shader only receives five
-- travel distances, the animation phase and the wrap width each tick.
local motion, swarm_buffer
if mode=="gpu" then
  motion = vertex_shader([[
    fn vertex(v: SpriteVertex, p: array<vec4<f32>,4>) -> SpriteVertex {
      var out = v;
      let lane = (v.index + 1u) % 5u;
      let x = v.position.x - p[lane / 4u][lane % 4u];
      out.position.x = select(x, x + p[1].z, x < 0.0);
      out.source.x = f32((v.frame + u32(p[1].y)) % 3u) * 24.0;
      return out;
    }
  ]])
end

local offsets = {}
local function swarm(p, t)
  -- Snap to eighths of a logical pixel for identical CPU and GPU math.
  local w = math.max(1,floor(W-12))
  local shift = floor(t*6)%3
  for i=0,4 do offsets[i+1] = (floor(t*(45+i*36)*8)/8)%w end
  if motion then
    if not swarm_buffer then
      for i=1,count do
        local j=(i-1)*3
        placements[j+1],placements[j+2],placements[j+3]=i%3+1,xs[i],ys[i]
      end
      swarm_buffer=sprite_buffer(crops,placements)
      placements={}
    end
    offsets[6],offsets[7]=shift,w
    p:buffer(sheet,swarm_buffer,motion,offsets)
    return
  end
  local bulk = mode=="bulk"
  for i=1,count do
    local x=(xs[i]-offsets[i%5+1])%w
    local y=ys[i]
    local frame=(i+shift)%3
    if bulk then
      local j=(i-1)*3
      placements[j+1],placements[j+2],placements[j+3]=frame+1,x,y
    else
      p:sprite(sheet,frame*24,0,24,16,x,y,12,8)
    end
  end
  if bulk then p:sprites(sheet,crops,placements) end
end

local function actors(p)
  local s, k = model, scale
  if mode=="stars" then
    for i=1,count do
      local x=(xs[i]*W-s.t*(45+i%5*36))%W
      local y=ys[i]*H*.83
      p:rect(x,y,i%8==0 and 5 or 2,2,i%3==0 and 0xffffff99 or 0xc3adff55)
    end
  else
    swarm(p,s.t)
  end
  for _,item in ipairs(s.items) do
    if not item.taken then
      local x,y=item.x*W,item.y*H
      if item.mine then p:rect(x-20*k,y-20*k,40*k,40*k,0x321537ff,20*k) end
      p:sprite(sheet,item.mine and 48 or 24,0,24,16,x-24*k,y-16*k,48*k,32*k)
    end
  end
  local x,y=.17*W,s.y*H
  p:sprite(sheet,0,0,24,16,x-36*k,y-24*k,72*k,48*k)
  p:sprite(exhaust,0,0,14,5,x-74*k,y-9*k,42*k,15*k)
end

local function label(s,color,size)
  return text(s,{family="mono",size=size or 14,bold=true,color=color})
end

function view(env)
  -- The portable benchmark host only calls view and has no next_frame.
  if not kui.next_frame then on_frame(env) end
  local w,h,k=playfield(env)
  if W~=w or H~=h then
    W,H,scale=w,h,k
    sky=drawing(landscape)
    swarm_buffer=nil
    seeds(math.max(1,floor(W-12)),math.max(1,H*.83-8))
  end
  if pixels then
    if sheet then
      env.update_image(sheet,sw,sh,pixels)
    else
      sheet=env.add_image(sw,sh,pixels)
      exhaust=env.add_image(14,5,flames[1])
      solar_images.sheet,solar_images.exhaust=sheet,exhaust
    end
    pixels=nil
  end
  local s=model
  if not pose and (bench or s.phase=="play") then
    previous=previous or env.now
    schedule_frame()
    env.request_frame_for("flight")
  end
  local flame=1+floor(s.t*22)%8
  if flame~=last_flame then
    env.update_image(exhaust,14,5,flames[flame])
    last_flame=flame
  end
  local prompt=bench and ("BENCH  /  "..count..(mode=="stars" and " STARS" or " SPRITES")) or ({
    ready="CLICK TO LAUNCH", play="CLICK TO PAUSE", paused="PAUSED  /  CLICK TO RESUME",
    lost="SHIP LOST  /  CLICK TO RETRY"})[s.phase]
  return column {width="grow",height="grow",bg=0x100e24ff,
    row {width="grow",height=56,pad={x=22},cross_align="center",gap=12,
      label("SOLAR",white,21),label("SHIFT",pink,21),column{width="grow"},
      save and w>560 and label(("BEST %03d   /"):format(best),white) or nil,
      label("CRYSTALS",mint),label(("%03d"):format(s.score),white,20)},
    canvas {key="flight",width="grow",height="grow",layers={sky,drawing(actors)},
      hoverable=true,on_click={kind="toggle"},label="Flight area. Move the pointer to steer, click to play or pause."},
    row {width="grow",height=48,cross_align="center",pad={x=22},gap=16,
      label(prompt,mint),column{width="grow"},
      w>640 and label("MOVE TO STEER   /   AVOID RED MINES",0xb5a9d9ff,13) or nil},
  }
end

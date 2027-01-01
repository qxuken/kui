-- Same procedural scene as guest.rs, through the ordinary Lua canvas API.
local mint,white,pink=0x59ffe4ff,0xfff5dcff,0xff588aff
local phase,score,y,last,travel,taken=0,0,.45,0,0,{}
local sky,width,height
local labels={"CLICK TO LAUNCH","CLICK TO PAUSE","PAUSED  /  CLICK TO RESUME","SHIP LOST  /  CLICK TO RETRY"}
local function clamp(v,a,b) return math.max(a,math.min(b,v)) end
function update(m)
  if m.kind~="toggle" then return end
  if phase==1 then phase=2 elseif phase==2 then phase=1
  else phase,score,y,travel,taken=1,0,.45,0,{} end
  last=nil
end
local function group(fn,h,...)
  return fn{width="grow",height=h,cross_align="center",bg=0x100e24ff,
    pad={x=fn==row and 18 or 0},...}
end
function view(env)
  local w,h=env.viewport_w,math.max(1,env.viewport_h-104)
  local dt,old=clamp(env.now-(last or env.now),0,.05),travel
  last=env.now
  if phase==1 then
    local p=env.pointer_in("flight")
    if p then y=y+(clamp(p.y/h,.08,.88)-y)*dt*12 end
    travel=travel+dt*math.min(.56,.23+.003*score)
  end
  local heading=group(row,56,text("SOLAR SHIFT   /   LUA ",{color=pink,size=18,bold=true}),
    group(column,0),text(("CRYSTALS  %03d"):format(score%1000),{color=white,size=16,bold=true}))
  if w~=width or h~=height then
    width,height=w,h
    sky=drawing(function(f)
      for i=0,87 do f:rect(0,i*h/88,w,h/88+1,0x130e36ff+i*0x01010100,0) end
      local r=h*.31
      f:rect(w*.73-r,h*.25,2*r,2*r,0xff9972ff,r)
      for i=0,17 do f:rect(w*.73-r,h*.53+i*r/15,2*r,1+i*.21,0x481e58ff,0) end
      for i=0,119 do
        local top=h*(.78+.14*(i*13%57)/57)
        f:rect(w*i/120,top,w/120+1,h-top,0x271844ff,0)
      end
    end)
  end
  local motion=drawing(function(f)
    for i=0,179 do
      local x=(1+(i*71%181)/181-(travel*(.12+.1*(i%5)))%1)%1
      f:rect(w*x,h*(i*41%211)/240,i%8==0 and 5 or 2,2,0xffeaffaa,0)
    end
    local k=clamp(math.min(w/760,h/420),.4,1.4)
    for index,v in ipairs{.52,.34,.64,.23,.71,.19,.76} do
      local i=index-1
      local function x(t) return (1.6+.17*i-t%1.19)%1.19-.07 end
      if x(old)<x(travel) then taken[i]=false end
      if not taken[i] then
        local a,b,mine=x(travel)*w,v*h,i%3==2
        if phase==1 and math.abs(a-.17*w)<34*k and math.abs(b-y*h)<25*k then
          if mine then phase=3 else score,taken[i]=score+1,true end
        end
        if mine then
          f:rect(a-20*k,b-20*k,40*k,40*k,pink,20*k)
          f:rect(a-13*k,b-13*k,26*k,26*k,0x2d174aff,13*k)
          f:rect(a-6*k,b-6*k,12*k,12*k,white,6*k)
        elseif not taken[i] then
          for j=-5,5 do
            local span=(6-math.abs(j))*3*k
            f:rect(a-span,b+j*3*k,span*2,3*k+1,j<0 and mint or 0x16bfcfff,0)
          end
        end
      end
    end
    local x,b=.17*w,y*h
    f:rect(x-66*k,b-4*k,54*k,8*k,pink,2)
    for j=-4,4 do f:rect(x-26*k,b+j*4*k,(60-11*math.abs(j))*k,4*k+1,j<0 and white or 0x77dfffff,0) end
    f:rect(x-8*k,b-8*k,20*k,8*k,0x171342ff,3)
  end)
  if phase==1 then env.request_frame_for("flight") end
  return group(column,"grow",heading,
    canvas{width="grow",height="grow",key="flight",label="Flight area. Click to play or pause.",
      on_click={kind="toggle"},layers={sky,motion}},
    group(row,48,text(labels[phase+1],{color=mint,size=14,bold=true})))
end

-- Private child process. Return a small display list and changed pixels.
local pack, unpack = string.pack, string.unpack
local images, next_image, serial, prior = {}, 0, 0, {}
local app, save, dirty
local pen = {}
function pen:rect(x,y,w,h,c,r)
  self[#self+1] = pack("<BffffI4f",1,x,y,w,h,c,r or 0)
end
function pen:segment(x,y,u,v,w,c)
  self[#self+1] = pack("<BfffffI4",2,x,y,u,v,w,c)
end
function pen:sprite(id,x,y,w,h,u,v,a,b)
  self[#self+1] = pack("<BI4ffffffff",3,id,x,y,w,h,u,v,a,b)
end
local function drawing(fn)
  local p = setmetatable({}, {__index=pen})
  fn(p)
  serial = serial+1
  return {id=serial, data=table.concat(p)}
end
local function tag(n)
  return function(t) t.tag=n return t end
end
local function dim(v)
  if v=="grow" then return -1 end
  return v or 0
end
local function encode(t,out,used)
  if t.tag == 3 then
    out[#out+1] = pack("<Bs2I4fB",3,t.value,t.color,t.size,t.bold and 1 or 0)
    return
  end
  out[#out+1] = pack("<Bff",t.tag,dim(t.width),dim(t.height))
  if t.tag == 4 then
    out[#out+1] = pack("<s1s2s1B",t.key,t.label or "",t.on_click and t.on_click.kind or "",#t.layers)
    for _,layer in ipairs(t.layers) do
      out[#out+1]=pack("<I4s4",layer.id,prior[layer.id] and "" or layer.data)
      used[layer.id]=true
    end
  else
    local count,last=0,0
    for k in pairs(t) do
      if type(k)=="number" then count,last=count+1,math.max(last,k) end
    end
    out[#out+1]=pack("<I4ffBB",t.bg or 0,t.pad and t.pad.x or 0,t.gap or 0,t.cross_align=="center" and 1 or 0,count)
    for i=1,last do if t[i] then encode(t[i],out,used) end end
  end
end
local function load_app(allowed,initial)
  app = {
    assert=assert, error=error, ipairs=ipairs, pairs=pairs, next=next,
    tostring=tostring, tonumber=tonumber, type=type, select=select,
    math=math, table=table, string=string, utf8=utf8,
    kui={args={},images=kui.images}, column=tag(1), row=tag(2),
    text=function(v,t) return {tag=3, value=v,color=t.color,size=t.size,bold=t.bold} end,
    drawing=drawing, canvas=tag(4)
  }
  if allowed==1 or allowed==2 then
    if allowed==2 then save=initial end
    app.kui.storage={
      read=function() return save end,
      write=function(bytes)
        assert(type(bytes)=="string" and #bytes<=1024)
        save,dirty=bytes,true
      end
    }
  end
  start_guest(app)
  if app.init then app.model=app.init() end
end

return function(tick)
  local fault,allowed,initial,w,h,now,scale,key,x,y,pw,ph,at =
    unpack("<BBs2ffdfs1ffff",tick)
  -- Deliberate faults, only reachable via viewer-owned demo controls.
  if fault==1 then while true do end end
  if fault==2 then return string.rep("x",32*1024*1024) end
  if not app then load_app(allowed,initial) end
  if allowed==3 and app.kui.storage then
    save,dirty=nil,false
    app.kui.storage.read=function() return nil end
    app.kui.storage.write=function() return false end
    app.kui.storage=nil
  end
  while at<=#tick do
    local kind
    kind,at=unpack("<s1",tick,at)
    if app.update then app.update({kind=kind,event="click"}) end
  end
  local animate=false
  local function update(id,a,b,pixels)
    images[#images+1]=pack("<I4I2I2s4",id,a,b,pixels)
  end
  local tree=app.view {
    viewport_w=w, viewport_h=h, now=now, scale=scale,
    add_image=function(a,b,pixels)
      next_image=next_image+1
      update(next_image,a,b,pixels)
      return next_image
    end,
    update_image=update,
    remove_image=function(id) update(id,0,0,"") end,
    request_frame_for=function() animate=true end,
    pointer_in=function(k)
      if key~="" and k==key then return {x=x,y=y,w=pw,h=ph} end
    end,
  }
  local out={pack("<BBs2I2",animate and 1 or 0,dirty and 1 or 0,dirty and save or "",#images),table.concat(images)}
  images,dirty={},false
  local used={}
  encode(tree,out,used)
  prior=used
  return table.concat(out)
end

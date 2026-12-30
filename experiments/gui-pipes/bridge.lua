local P=require("pipe")
local B={}
local fs,json=kui.fs,kui.json

function B.write(path, cut, stream, status)
  if cut then
    P.validate(cut)
    cut.rows=json.array(cut.rows)
  end
  local tmp=path..".next"
  if status=="save" then
    assert(not fs.exists(path) or B.read(path,true), "unrecognized saved file")
    tmp=fs.temp_file({dir=assert(path:match("^(.*)/")),prefix="replace-"})
  end
  fs.write(tmp,json.encode({stream=stream,at=os.time(),cut=cut,status=not cut and status or nil}))
  fs.rename(tmp,path)
end

function B.read(path, saved)
  local ok,cut,stream=pcall(function()
    local stat=fs.stat(path)
    assert(stat and stat.file and stat.size<=131072)
    local data=fs.read(path)
    assert(#data<=131072)
    local env=json.decode(data)
    -- Internal spool accepts exactly our writer's encoding. Lua nil loses JSON nulls.
    assert(json.encode(env)==data)
    assert(type(env.stream)=="string" and #env.stream<=80)
    if not saved and (env.at>os.time() or os.time()-env.at>3) then return nil,"offline" end
    if not env.cut then
      if env.status=="offline" or env.status=="unavailable" then return nil,env.status end
      return nil,"stopped"
    end
    local value=P.validate(env.cut)
    assert(#value.rows>0 or json.encode(value.rows)=="[]")
    return value,env.stream
  end)
  if not ok then return nil,"unavailable" end
  return cut,stream
end

function B.watch(interval)
  return kui.timer.every(interval,function() kui.dispatch({kind="pipe_poll"}) end)
end
-- The spool is bounded and single-writer. Compare encoded bytes before
-- dispatch so unchanged files do not rebuild native views or parse JSON.
function B.follow(path)
  local previous,second
  local function encoded()
    local stat=fs.stat(path)
    if stat and stat.file and stat.size<=131072 then return fs.read(path) end
  end
  return kui.timer.every(25,function()
    local ok,bytes=pcall(encoded)
    local now=os.time()
    if not ok then bytes=nil end
    if bytes~=previous or now~=second then
      previous,second=bytes,now
      kui.dispatch({kind="pipe_poll"})
    end
  end)
end
return B

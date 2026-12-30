local P=require("pipe")
local B={}
local fs,json=kui.fs,kui.json

function B.write(path, cut, stream)
  if cut then
    P.validate(cut)
    cut.rows=json.array(cut.rows)
  end
  local tmp=path..".next"
  fs.write(tmp,json.encode({stream=stream,at=os.time(),cut=cut}))
  fs.rename(tmp,path)
end

function B.read(path, saved)
  local ok,cut,stream=pcall(function()
    local data=fs.read(path)
    assert(#data<=131072)
    local env=json.decode(data)
    assert(type(env.stream)=="string" and #env.stream<=80)
    if not saved and (env.at>os.time() or os.time()-env.at>3) then return nil,"offline" end
    if not env.cut then return nil,"stopped" end
    return P.validate(env.cut),env.stream
  end)
  if not ok then return nil,"unavailable" end
  return cut,stream
end

function B.watch(interval)
  return kui.timer.every(interval,function() kui.dispatch({kind="pipe_poll"}) end)
end
return B

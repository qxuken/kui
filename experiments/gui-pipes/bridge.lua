local P=require("pipe")
local B={}
local fs,json=kui.fs,kui.json
local live,heartbeat

local function native()
  if not require("delivery").native then return false end
  assert(kui.__pipe_watch and kui.__pipe_post, "Rebuild the macOS runner or use --delivery poll")
  return true
end

function B.is_poll(msg)
  if msg.kind=="pipe_poll" then return true end
  -- Only a matching notification consumes the queued wake. Rearm before
  -- opening the file so posts during a read queue another turn.
  return msg.kind=="pipe_changed" and live and live.subscription
    and live.subscription:rearm(msg.registration)
end

function B.write(path, cut, stream, status, origin)
  local notify=status~="save" and native()
  if status~="save" then heartbeat=nil end
  if cut then
    P.validate(cut)
    cut.rows=json.array(cut.rows)
  end
  local tmp=path..".next"
  if status=="save" then
    assert(not fs.exists(path) or B.read(path,true), "unrecognized saved file")
    tmp=fs.temp_file({dir=assert(path:match("^(.*)/")),prefix="replace-"})
  end
  local at=os.time()
  -- Live forwarders cannot extend the input lease. The existing chart uses
  -- stopped-with-rows for its detached pins. A saved copy is independent too.
  if live and cut and status~="save" and status~="stopped" and live.deadline then
    at=math.min(at,live.deadline-4)
  end
  fs.write(tmp,json.encode({stream=stream,at=at,cut=cut,origin=cut and origin or nil,status=not cut and status or nil}))
  fs.rename(tmp,path)
  if status~="save" then
    heartbeat=live and {at=at,path=path,cut=cut,stream=stream,status=status,origin=origin} or {at=at}
  end
  if notify then
    local ok,err=pcall(kui.__pipe_post,path)
    if not ok then print("Missed pipe notification",err) end
  end
end

-- Forward live renewals only when the source advances its lease. A local
-- timer can independently renew a stop, withdrawal, or detached pin.
function B.due()
  if not heartbeat then return true end
  if live and heartbeat.cut and heartbeat.status~="stopped" and live.deadline then
    return heartbeat.at~=live.deadline-4
  end
  return heartbeat.at~=os.time()
end

function B.read(path, saved)
  local followed=live and path==live.path and not saved
  if followed then
    live.deadline,live.pending=nil,false
    if live.failed then return nil,"unavailable" end
  end
  local ok,cut,stream,origin=pcall(function()
    local stat=fs.stat(path)
    assert(stat and stat.file and stat.size<=131072)
    local data=fs.read(path)
    assert(#data<=131072)
    local env=json.decode(data)
    -- Internal spool accepts exactly our writer's encoding. Lua nil loses JSON nulls.
    assert(json.encode(env)==data)
    assert(type(env.stream)=="string" and #env.stream<=80)
    if not saved and (env.at>os.time() or os.time()-env.at>3) then return nil,"offline" end
    if followed then live.deadline=env.at+4 end
    if not env.cut then
      if env.status=="offline" or env.status=="unavailable" then return nil,env.status end
      return nil,"stopped"
    end
    local value=P.validate(env.cut)
    assert(#value.rows>0 or json.encode(value.rows)=="[]")
    assert(env.origin==nil or env.origin=="saved" or env.origin=="fixed")
    return value,env.stream,env.origin
  end)
  if not ok then return nil,"unavailable" end
  return cut,stream,origin
end

function B.watch(interval)
  return kui.timer.every(interval,function() kui.dispatch({kind="pipe_poll"}) end)
end
-- The spool is bounded and single-writer. Compare encoded bytes before
-- dispatch so unchanged files do not rebuild native views or parse JSON.
local function polling(path)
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
function B.follow(path)
  local config=require("delivery")
  assert(not live,"one input per process")
  live={path=path}
  if config.poll then return polling(path) end
  local function request()
    if live.pending then return end
    live.pending=true
    kui.dispatch({kind="pipe_poll"})
  end
  if native() then
    live.subscription=kui.__pipe_watch(path)
    request()
    if config.shot then fs.write("watch.ready","ready") end
  else
    kui.spawn(function()
      while true do
        local ok,reason=pcall(function()
          local proc=kui.process.spawn(config.python,{"-I","-S","watch_file.py",path})
          live.proc,live.seen=proc,os.time()
          while true do
            local event=proc:read_line()
            assert(event=="changed" or event=="alive","notification channel closed")
            live.seen=os.time()
            if event=="changed" then
              live.failed=false
              request()
              if config.shot and not live.ready then
                fs.write("watch.ready","ready")
                live.ready=true
              end
            end
            proc:write("ok\n")
          end
        end)
        if not ok then
          print("Pipe notification interrupted",reason)
          live.failed=true
          request()
          if config.shot then fs.write("watch.failed","failed") end
          if live.proc then
            local proc=live.proc
            live.proc=nil
            proc:close()
            proc:kill("kill")
            proc:try_wait()
          end
          kui.sleep(500)
        end
      end
    end)
  end
  -- The timer checks local liveness and forwards heartbeats, never polls
  -- the input. Independent pinned copies survive a source outage.
  return kui.timer.every(1000,function()
    local now=os.time()
    if live.proc and (now-live.seen>=5 or now<live.seen) then
      live.proc:kill("kill")
    end
    if live.deadline and (now>=live.deadline or now<live.deadline-4) then
      request()
    elseif heartbeat and B.due() and not live.pending then
      B.write(heartbeat.path,heartbeat.cut,heartbeat.stream,heartbeat.status,heartbeat.origin)
    end
  end)
end
return B

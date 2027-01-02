-- Headless lab driver. The interactive app uses origin_ready events.
return function(profile, stage, path, scenario)
  function init() return {} end
  function update() end
  function view() return text("Replica trial") end
  kui.spawn(function()
    local port
    local function event(kind)
      local start=kui.now()
      while kui.now()-start < 25000 do
        local k,raw=port:take()
        if k=="closed" then return nil end
        if k==kind then return kui.json.decode(raw) end
        if not k then kui.sleep(5) end
      end
      error("Timed out waiting for "..kind)
    end
    local function run()
      local start=kui.now()
      local initial
      if stage~="draft" then
        port=kui.__origin.connect(profile)
        initial=event("watch")
        if stage=="deny" then assert(initial==nil) return end
        assert(initial~=nil,"watch unavailable")
      end
      local function call(input)
        local t=kui.now()
        port:send(kui.json.encode(input))
        local result=event("reply")
        print("REPLY_MS",kui.now()-t)
        return result
      end
      if stage=="read-only" then assert(call({protocol=1,cursor=0,catalog=0,ops=kui.json.array({})})==nil) return end
      if stage=="observe" then
        kui.fs.write(path..".ready","ready")
        assert(event("watch")>initial,"watch failed to advance")
      end
      scenario(stage,call)
      print("TOTAL_MS",kui.now()-start)
    end
    local ok,err=pcall(run)
    if port then port:close() end
    if ok then print("PASS",stage) else print("FAILED",err) end
    kui.exit(ok and 0 or 1)
  end)
end

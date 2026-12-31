-- Drive the real reader and handoff with deterministic in-memory sockets.
return function(install, Session)
  local events={}
  print=function(line) events[#events+1]=line end
  local t,registration=0,0
  local app={origin=0,grants={}}
  for i=1,2 do app.grants[i]={secret="test",scope={["until"]=30000}} end
  install(app,{now=function()return t end},Session,"addr",0)
  local function stage(n,instance)
    local pool={}
    function pool:cut() self.closed=true end
    function pool:open(opt)
      registration=registration+1
      local id=registration
      local i=#self+1
      local socket={ticket=0}
      self[i]=socket
      function socket:registration() return id end
      function socket:ack() return true end
      function socket:close() self.closed=true end
      function socket:take()
        local v=self.value
        self.value=nil
        return v
      end
      function socket:send(x)
        self.ticket=self.ticket+1
        self.value=x and {status="replace",ordinal=self.ticket,ticket=self.ticket,
          expires=t+4900,payload=string.pack(">I4I4",i,x)} or {status="lost"}
        app.update({kind="watch_ready",registration=id,generation=opt.generation})
      end
      return socket
    end
    app.stage(pool,1,n,2,instance)
    return pool
  end
  local old=stage(1,"first")
  old[1]:send(101)
  old[2]:send(101)
  local next=stage(2,"first")
  next[1]:send(97)
  next[2]:send(97)
  old[1]:send(nil)
  assert(events[#events]=="gap 0" and old.closed)
  next[1]:send(102)
  assert(events[#events]=="gap 0")
  next[2]:send(103)
  assert(events[#events]=="sample 0 1 2 102 103")
  old[2]:send(999)
  assert(events[#events]=="sample 0 1 2 102 103")
  local restart=stage(3,"second")
  restart[1]:send(1)
  restart[2]:send(1)
  assert(not next.closed)
  next[1]:send(nil)
  assert(next.closed and events[#events]=="sample 0 1 3 1 1")
end

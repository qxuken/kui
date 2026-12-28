-- The runner's Lua half (ADR 0064): tasks, dispatch and the server's router,
-- installed in the app's state (and each worker's) before the app's script
-- runs. The Rust half has already put its functions in `kui`; the ones
-- spelled `kui.__name` are its doors and not the app's API.

local kui = kui

-- Tasks: coroutines waiting on an operation, by the operation's id.
local waiting = {}
local staged
local timers = setmetatable({}, {__mode="k"})
-- The task being resumed right now, so a waiting call can tell a task's
-- yield from a coroutine of the app's own.
local current = nil
local progress_callback_thread = nil

-- The runner's convention for a call that can fail on its input or on the
-- world: its `try_` form answers `true` and the value, or `false`, the
-- message and a code to match on (`not_found`, `denied`, `timeout`, … —
-- the README lists them), and the plain call is made from it, raising the
-- message at its caller's line with no traceback. Each such call has one
-- value.
--
-- The last message raised is kept with its code, so a transaction whose
-- function raised a database's error answers that error's code
-- (`kui.__code_of`).
local last_raised = { msg = nil, code = nil }
local function raising(try_f)
  return function(...)
    local ok, v, code = try_f(...)
    if not ok then
      last_raised.msg, last_raised.code = v, code
      error(v, 2)
    end
    return v
  end
end

-- The code of an error a plain call raised: `failed` for any other.
function kui.__code_of(err)
  local msg = last_raised.msg
  if type(err) == "string" and msg and err:sub(-#msg) == msg then return last_raised.code end
  return "failed"
end

local function plain(t, names)
  for _, name in ipairs(names) do t[name] = raising(t["try_" .. name]) end
end

local function step(co, ...)
  local outer = current
  current = co
  if kui.__record_enabled() then
    kui.__record_active('task_resume',{task=tostring(co),args=table.pack(...)})
  end
  local ok, id = coroutine.resume(co, ...)
  current = outer
  if not ok then
    kui.__task_error(tostring(id))
    return
  end
  if coroutine.status(co) == "dead" then return end
  if math.type(id) == "integer" then
    waiting[id] = co
    if kui.__record_enabled() then
      kui.__record_active('task_wait',{task=tostring(co),operation=id})
    end
  else
    kui.__task_error("a task yielded something other than a kui call's wait; use coroutines of your own inside it, not around kui calls")
  end
end

--- Runs `fn(...)` as a task: a waiting call inside it yields to the frame
--- rather than blocking it, and the task goes on when the answer arrives.
function kui.spawn(fn, ...)
  assert(type(fn) == "function", "kui.spawn takes a function")
  local co = coroutine.create(fn)
  if staged then
    local args = table.pack(...)
    staged[#staged+1] = function() step(co,table.unpack(args,1,args.n)) end
  else
    step(co, ...)
  end
  return co
end

-- What every waiting call ends in: inside a task it yields the operation's
-- id; anywhere else it blocks until the answer is there. `ok, value`, and
-- a failure's code.
function kui.__try_await(id)
  local co = coroutine.running()
  if co == progress_callback_thread then error("http progress callbacks must not yield; use kui.dispatch or spawn a task", 2) end
  if current ~= nil and co == current then
    return coroutine.yield(id)
  end
  return kui.__block(id)
end

function kui.__await(id)
  local ok, value = kui.__try_await(id)
  if not ok then error(value, 0) end
  return value
end

-- A waiting call's `try_` form: `start(...)`, a Rust `try_` form that
-- answers an operation's id, then the operation's answer.
local function waits(start, ...)
  if coroutine.running() == progress_callback_thread then error("http progress callbacks must not yield; use kui.dispatch or spawn a task", 2) end
  local ok, id, code = start(...)
  if not ok then return false, id, code end
  return kui.__try_await(id)
end

function kui.__resume(id, ok, value, code)
  local co = waiting[id]
  if not co then return end
  waiting[id] = nil
  step(co, ok, value, code)
end

--- How many tasks are waiting on something.
function kui.pending()
  local n = 0
  for _ in pairs(waiting) do n = n + 1 end
  return n
end

--- Waits `ms` milliseconds.
function kui.sleep(ms)
  return kui.__await(kui.__sleep(ms))
end

kui.timer = {}

-- Drop the suspended coroutine immediately. A deadline already in the
-- inbox then finds no waiter, just as a late answer to a cancelled task.
local function timer(ms, fn, repeat_timer)
  local t = { live = true }
  timers[t] = true
  function t:cancel()
    if staged and not timers[self] then
      staged[#staged+1] = function() self:cancel() end
      return
    end
    timers[self] = nil
    self.live = false
    if self.id then
      waiting[self.id] = nil
      kui.__cancel_sleep(self.id)
      self.id = nil
    end
  end
  kui.spawn(function()
    if not t.live then return end
    repeat
      t.id = kui.__sleep(ms)
      kui.__await(t.id)
      t.id = nil
      if t.live then fn() end
    until not repeat_timer or not t.live
    timers[t] = nil
  end)
  return t
end

function kui.timer.after(ms, fn) return timer(ms, fn, false) end
function kui.timer.every(ms, fn) return timer(ms, fn, true) end

-- Dispatch: messages for `update`, delivered before the next frame.
local queue, first = {}, 1

--- Sends `msg` to the app's `update` (in a worker: to the app, through the
--- handler it gave the worker).
function kui.dispatch(msg)
  if kui.__worker then
    kui.__to_app(msg)
    return
  end
  queue[#queue + 1] = msg
  if #queue == 1 then kui.__poke() end
end

local function deliver(msg)
  local f = rawget(_G, "update") or rawget(_G, "on_event")
  if f then
    local ok, err = pcall(f, msg)
    if not ok then kui.__task_error(tostring(err)) end
  end
end

function kui.__drain(limit)
  local start, n = first, 0
  while first <= #queue and n < limit do
    -- Process a whole batch without advancing a shared cursor per item.
    -- Recursive dispatch appends to the tail for the next iteration.
    local last = math.min(#queue, first + limit - n - 1)
    for i = first, last do deliver(queue[i]) end
    n = n + last - first + 1
    first = last + 1
  end
  if first > #queue then
    if n > 0 then queue, first = {}, 1 end
    return n, false
  end
  -- Pay for compaction only when most of a large queue has drained.
  if first*2 > #queue then
    queue, first = table.move(queue, first, #queue, 1, {}), 1
  else
    -- Release delivered values while keeping the sequence dense.
    for i = start, first-1 do queue[i] = false end
  end
  return n, true
end

-- An event the app's nodes raised: to `update` unless the app defines its
-- own `on_event`, which replaces this one.
function on_event(ev)
  local f = rawget(_G, "update")
  if f then f(ev) end
end

-- `kui.log(...)`, `kui.log.warn(...)` and `print(...)`: printed, and kept
-- for the devtools' Log tab.
kui.log = setmetatable({}, { __call = function(_, ...) kui.__log("info", ...) end })
for _, level in ipairs({ "debug", "info", "warn", "error" }) do
  kui.log[level] = function(...) kui.__log(level, ...) end
end
function print(...) kui.__log("info", ...) end

-- What wants the frame's env: `update` hears events without one, so
-- clipboard writes, focus moves and measurements wait for the next view.
local frame_fns = {}

--- Runs `fn(env)` at the start of the next frame, before `view`: for what
--- only a frame can do — `env.set_clipboard`, `env.set_focus`,
--- `env.measure_text` — from `update`, a task or a timer.
function kui.next_frame(fn)
  frame_fns[#frame_fns + 1] = fn
  if #frame_fns == 1 then kui.__poke(true) end
end

-- A settled retry can call the view again. Only the next real frame
-- may consume callbacks queued while declaring this frame.
local ready
function kui.__prepare_frame()
  ready, frame_fns = frame_fns, {}
end

local wrapped
function kui.__wrap_view()
  local inner = rawget(_G, "view")
  if type(inner) ~= "function" or inner == wrapped then return end
  wrapped = function(env, ...)
    if ready then
      local fns = ready
      ready = nil
      for _, f in ipairs(fns) do
        local ok, err = pcall(f, env)
        if not ok then kui.__task_error("next_frame: " .. tostring(err)) end
      end
    end
    return inner(env, ...)
  end
  _G.view = wrapped
end

-- Workers the app started, by id: their handlers.
local workers = {}

function kui.__from_worker(id, msg)
  local w = workers[id]
  if not w then return end
  local f = w.handler
  if f then
    local ok, err = pcall(f, msg, w)
    if not ok then kui.__task_error(tostring(err)) end
  else
    deliver(msg)
  end
end

function kui.__worker_exit(id, err)
  local w = workers[id]
  if not w then return end
  workers[id] = nil
  w.running = false
  local msg = { kind = "worker_exit", worker = w.path, error = err }
  if w.handler then
    local ok, failure = pcall(w.handler, msg, w)
    if not ok then kui.__task_error(tostring(failure)) end
  elseif err and not rawget(_G,"update") then
    kui.__task_error(w.path .. ": " .. err)
  else
    deliver(msg)
  end
end

--- Runs `path` (a module beside the app) in a Lua state of its own on a
--- thread of its own. `w:dispatch(msg)` reaches its `on_message`; what it
--- dispatches reaches `handler(msg, w)`, or `update` without one.
function kui.try_worker(path, handler)
  local ok, id, code = kui.__try_worker_start(path, staged ~= nil)
  if not ok then return false, id, code end
  local w = { id = id, path = path, handler = handler, running = true }
  function w:try_dispatch(msg)
    if not staged or workers[self.id] then return kui.__try_worker_send(self.id, msg) end
    -- Snapshot the value now, but publish to an existing worker only on commit.
    local ok, send, code = kui.__try_worker_send(self.id, msg, true)
    if not ok then return false, send, code end
    staged[#staged+1] = send
    return true
  end
  function w:stop()
    if staged and not workers[self.id] then
      staged[#staged+1] = function() self:stop() end
      return
    end
    if kui.__worker_stop(self.id) then workers[self.id] = nil end
    self.running = false
  end
  plain(w, { "dispatch" })
  workers[id] = w
  if staged then
    staged[#staged+1] = function() kui.__worker_activate(id) end
  end
  return true, w
end

-- The server's routes: method → list of { pattern, names, handler }.
local servers = {}

-- A reload owns its own queues. During evaluation only synchronous
-- work runs. Let the accepted entry start tasks after initialization.
function kui.__begin_reload()
  local old_queue, old_first, old_frames, old_ready, old_view = queue, first, frame_fns, ready, wrapped
  local old_timers, old_workers, old_servers = timers, workers, servers
  local exit, pending_exit = kui.exit, nil
  queue, first, frame_fns, ready = {}, 1, {}, nil
  timers, workers, servers = setmetatable({}, {__mode="k"}), {}, {}
  staged = {}
  kui.exit = function(code)
    if not staged then return exit(code) end
    pending_exit = code or 0
  end
  return function(accepted, reachable)
    local tasks = staged
    staged, kui.exit = nil, exit
    if not accepted then
      for timer in pairs(timers) do timer:cancel() end
      for _,worker in pairs(workers) do worker:stop() end
      for _,server in pairs(servers) do server:stop() end
      timers, workers, servers = old_timers, old_workers, old_servers
      queue, first, frame_fns, ready, wrapped = old_queue, old_first, old_frames, old_ready, old_view
      return
    end

    -- Long-lived services can be held in model across saves. Keep their
    -- handlers, but replace the old script's timer subscriptions.
    for id,worker in pairs(old_workers) do workers[id] = worker end
    for id,server in pairs(old_servers) do servers[id] = server end
    if next(old_timers) then
      local retained = reachable(false)
      for timer in pairs(old_timers) do
        if retained[timer] then timers[timer] = true else timer:cancel() end
      end
    end
    if #old_queue > 0 then
      first = old_first
      queue = table.move(queue, 1, #queue, #old_queue+1, old_queue)
    end
    for _,start in ipairs(tasks) do start() end
    if pending_exit then exit(pending_exit) end
  end
end

local function compile(path)
  local names = {}
  local pat = "^" .. path:gsub("[%-%.%+%[%]%(%)%$%^%%%?%*]", "%%%0"):gsub("/:([%w_]+)", function(name)
    names[#names + 1] = name
    return "/([^/]+)"
  end):gsub("/%%%*$", "/(.*)") .. "$"
  return pat, names
end

local function route(s, method, path, handler)
  local pat, names = compile(path)
  local list = s.routes[method] or {}
  s.routes[method] = list
  list[#list + 1] = { pat = pat, names = names, handler = handler }
  return s
end

--- Serves HTTP: `kui.http.serve { port = 3050, static = "public" }`, then
--- `s:get("/api/items/:id", function(req) ... end)`. Each request is a
--- task; a handler returns a string, a table (sent as JSON), or `{ status,
--- headers, body | json | html }`.
function kui.http.try_serve(opts)
  local ok, id, port = kui.__try_serve(opts or {})
  -- A failure's code is in `port`'s place.
  if not ok then return false, id, port end
  local s = { id = id, port = port, routes = {} }
  function s:get(p, f) return route(self, "GET", p, f) end
  function s:post(p, f) return route(self, "POST", p, f) end
  function s:put(p, f) return route(self, "PUT", p, f) end
  function s:patch(p, f) return route(self, "PATCH", p, f) end
  function s:delete(p, f) return route(self, "DELETE", p, f) end
  function s:route(m, p, f) return route(self, m:upper(), p, f) end
  function s:stop()
    if staged and not servers[self.id] then
      staged[#staged+1] = function() self:stop() end
      return
    end
    kui.__serve_stop(self.id)
    servers[self.id] = nil
  end
  servers[id] = s
  return true, s
end

local function respond(server, id, res)
  if res == nil then
    kui.__respond(server, id, { status = 204 })
  elseif type(res) == "string" then
    kui.__respond(server, id, { status = 200, body = res })
  elseif type(res) == "table" and (res.status or res.body or res.json ~= nil or res.html) then
    kui.__respond(server, id, res)
  else
    kui.__respond(server, id, { status = 200, json = res })
  end
end

function kui.__request(server, id, req)
  local s = servers[server]
  local found
  for _, r in ipairs(s and s.routes[req.method] or {}) do
    local caps = { req.path:match(r.pat) }
    if caps[1] ~= nil or req.path:match(r.pat) then
      req.params = {}
      for i, name in ipairs(r.names) do req.params[name] = caps[i] end
      found = r
      break
    end
  end
  if not found then
    kui.__respond(server, id, { status = 404, body = "no route for " .. req.method .. " " .. req.path })
    return
  end
  kui.spawn(function()
    local ok, res = pcall(found.handler, req)
    if ok then
      respond(server, id, res)
    else
      kui.__task_error(req.method .. " " .. req.path .. ": " .. tostring(res))
      kui.__respond(server, id, { status = 500, body = tostring(res) })
    end
  end)
end

-- The waiting calls: each starts an operation and waits on it.

local function merge_http_options(request, opts)
  if type(opts) ~= "table" then return false, "http: expected an options table", "invalid" end
  if opts.headers ~= nil then
    if type(opts.headers) ~= "table" then return false, "http: expected a headers table", "invalid" end
    local headers = {}
    for key, value in pairs(request.headers or {}) do headers[key] = value end
    for key, value in pairs(opts.headers) do
      if type(key) ~= "string" then return false, "http: expected string header names", "invalid" end
      for old in pairs(headers) do
        if old:lower() == key:lower() then headers[old] = nil end
      end
      headers[key] = value
    end
    request.headers = headers
  end
  if opts.pins ~= nil and opts.pin_file == nil then request.pin_file = nil end
  if opts.pin_file ~= nil and opts.pins == nil then request.pins = nil end
  for key, value in pairs(opts) do if key ~= "headers" then request[key] = value end end
  return true
end

-- Normalize every layer to the runner's try-result convention, including
-- exceptions, so an outer layer can recover without a separate pcall.
local function checked_http_dispatch(dispatch)
  return function(request)
    local called, ok, value, code = pcall(dispatch, request)
    if not called then return false, tostring(ok), kui.__code_of(ok) end
    if type(ok) ~= "boolean" or (ok and type(value) ~= "table") or (not ok and type(value) ~= "string") then
      return false, "http middleware: expected boolean, response-or-error, code", "invalid"
    end
    return ok, value, code
  end
end

-- Progress events use the same operation id as the final answer. This keeps
-- their order intact for tasks, workers, and calls that block outside a task.
local function http_wait(native, request)
  local callback = request.on_progress
  if callback == nil then return waits(native.__try_request, request, nil, nil) end
  if type(callback) ~= "function" then return false, "http: on_progress must be a function", "invalid" end
  if coroutine.running() == progress_callback_thread then error("http progress callbacks must not yield; use kui.dispatch or spawn a task", 2) end
  local ok, id, code = native.__try_request(request, nil, true)
  if not ok then return false, id, code end
  local callback_error, callback_code
  while true do
    local ok, value, code = kui.__try_await(id)
    if ok and type(value) == "table" and value.__http_progress then
      value.__http_progress = nil
      if callback_error == nil then
        local outer = progress_callback_thread
        progress_callback_thread = coroutine.running()
        local called, err, failure = native.__try_progress(callback, value)
        progress_callback_thread = outer
        if not called then callback_error, callback_code = err, failure end
      end
    else
      if callback_error ~= nil then return false, callback_error, callback_code end
      return ok, value, code
    end
  end
end

local function install_http_client(native, methods, dispatch)
  local client = methods and {} or native
  dispatch = dispatch or checked_http_dispatch(function(request)
    local ok, url, code = native.__try_resolve(request.url, request.base_url)
    if not ok then return false, url, code end
    request.url = url
    return http_wait(native, request)
  end)
  local function perform(target, method, extra)
    local ok, request, code = native.__try_defaults()
    if not ok then return false, request, code end
    request.method = method or "GET"
    local err
    if type(target) == "string" then request.url = target
    elseif type(target) == "table" then ok, err, code = merge_http_options(request, target)
    else ok, err, code = false, "http: expected a URL or an options table", "invalid" end
    if ok and extra ~= nil then ok, err, code = merge_http_options(request, extra) end
    if not ok then return false, err, code end
    local url
    ok, url, code = native.__try_resolve(request.url, request.base_url)
    if not ok then return false, url, code end
    request.url = url
    return dispatch(request)
  end
  local function compose(...)
    local layers = table.pack(...)
    if layers.n == 1 and type(layers[1]) == "table" then
      local list = layers[1]
      local count = 0
      for key in pairs(list) do
        if type(key) ~= "number" or math.type(key) ~= "integer" or key < 1 then
          return false, "http.compose: expected an array of middleware", "invalid"
        end
        count = count + 1
      end
      layers = { n = count }
      for i = 1, count do layers[i] = list[i] end
    end
    local next = dispatch
    for i = 1, layers.n do
      if type(layers[i]) ~= "function" then return false, "http.compose: expected middleware functions", "invalid" end
      local ok, wrapped = pcall(layers[i], next)
      if not ok then return false, tostring(wrapped), kui.__code_of(wrapped) end
      if type(wrapped) ~= "function" then return false, "http.compose: middleware must return a dispatch function", "invalid" end
      next = checked_http_dispatch(wrapped)
    end
    return true, install_http_client(native, true, next)
  end
  if methods then
    function client:try_configure(opts) return native.try_configure(opts) end
    function client:try_request(target, opts) return perform(target, nil, opts) end
    function client:try_compose(...) return compose(...) end
    function client:try_close() return waits(native.__try_close) end
    function client:destroy() return native.__destroy() end
    plain(client, { "close" })
  else
    function client.try_request(target, opts) return perform(target, nil, opts) end
    function client.try_compose(...) return compose(...) end
  end
  for _, name in ipairs({ "get", "post", "put", "patch", "delete", "head" }) do
    local method = name:upper()
    if methods then
      client["try_" .. name] = function(_self, target, opts) return perform(target, method, opts) end
    else
      client["try_" .. name] = function(target, opts) return perform(target, method, opts) end
    end
  end
  plain(client, { "compose", "configure", "request", "get", "post", "put", "patch", "delete", "head" })
  return client
end

install_http_client(kui.http, false)
function kui.http.try_client(opts)
  local ok, client, code = kui.http.__try_client(opts)
  if not ok then return false, client, code end
  return true, install_http_client(client, true)
end

-- The task is registered before the next drain, even for a job which
-- completes as it is submitted. Its bytes never enter the value inbox.
function kui.fs.try_start(request, complete)
  if type(complete) ~= "function" then return false, "fs.start expects a completion function", "invalid" end
  local ok, job, id, take = kui.fs.__try_start(request)
  if not ok then return false, job, id end
  kui.spawn(function()
    local done, result, code = kui.__try_await(id)
    if done then result = take() end
    complete(done, result, code)
  end)
  return true, job
end

--- The files under `dir` (waits): `{ skip = { ".git", "node_modules" },
--- match = "**/src/*.ts", dirs = false }`, paths relative to `dir`.
function kui.fs.try_walk(dir, opts)
  return waits(kui.fs.__try_walk, dir, opts)
end

--- Reads `paths` (waits): their texts in order, false for one that could
--- not be read.
function kui.fs.read_all(paths)
  return kui.__await(kui.fs.__read_all(paths))
end

--- The command `pid` was started with (waits), nil when no such process.
function kui.process.command_line(pid)
  return kui.__await(kui.process.__command_line(pid))
end

--- Runs a command to its end: `{ code, ok, stdout, stderr }`.
function kui.process.try_run(cmd, args, opts)
  return waits(kui.process.__try_run, cmd, args, opts)
end

--- Starts a command: `p:read_line()` (nil at the end), `p:lines()`,
--- `p:write(s)`, `p:close()`, `p:wait()` (the exit code), `p:kill(sig)`.
function kui.process.try_spawn(cmd, args, opts)
  local ok, ud, code = kui.process.__try_spawn(cmd, args, opts)
  if not ok then return false, ud, code end
  local p = { pid = ud.pid }
  function p:try_read_line(stream) return kui.__try_await(ud:__read(stream)) end
  function p:lines(stream)
    return function()
      local read, line = p:try_read_line(stream)
      if not read then error(line, 2) end
      return line
    end
  end
  function p:try_wait() return kui.__try_await(ud:__wait()) end
  function p:try_write(s) return ud:try_write(s) end
  function p:close() ud:close() end
  function p:kill(sig) return ud:kill(sig) end
  plain(p, { "read_line", "wait", "write" })
  return true, p
end

local open_db = kui.sqlite.try_open

--- Opens a database (a path beside the app, or `:memory:`): `db:query(sql,
--- params)` → rows, `db:first(...)` → a row or nil, `db:exec(sql, params)`
--- → `{ changes, last_id }`, `db:transaction(fn)`.
--- `db:transaction(fn)` runs `fn(db)` between BEGIN and COMMIT, and rolls
--- back when it raises: the plain call raises `fn`'s error again, as it
--- was; `try_transaction` answers `false` and its message.
function kui.sqlite.try_open(path)
  local ok, ud, code = open_db(path)
  if not ok then return false, ud, code end
  local db = {}
  -- Reserve the connection before BEGIN yields. Waiting on another
  -- coroutine here could deadlock a task that the owner is waiting for.
  local owner, retired
  local function statement(method, sql, params)
    if retired then return false, "transaction cleanup failed", "closed" end
    if owner and owner ~= coroutine.running() then
      return false, "another task owns this transaction", "busy"
    end
    return waits(method, ud, sql, params)
  end
  function db:try_query(sql, params) return statement(ud.__try_query, sql, params) end
  function db:try_first(sql, params)
    local found, rows, code = self:try_query(sql, params)
    if not found then return false, rows, code end
    return true, rows[1]
  end
  function db:try_exec(sql, params) return statement(ud.__try_exec, sql, params) end
  local function transaction(self, fn)
    local began, err, code = self:try_exec("BEGIN")
    if not began then return false, err, code end
    local ran, failure = pcall(fn, self)
    if ran then
      local done
      done, failure, code = self:try_exec("COMMIT")
      if done then return true end
    else
      code = kui.__code_of(failure)
    end
    local rolled, why = self:try_exec("ROLLBACK")
    if not rolled then
      retired = true
      return false, kui.__message(failure) .. "; rollback failed: " .. why, "closed"
    end
    return false, failure, code, not ran
  end
  local function run(self, fn)
    if owner then return false, "transaction in progress", "busy" end
    owner = coroutine.running()
    local ok, done, err, code, raised = pcall(transaction, self, fn)
    owner = nil
    if not ok then error(done, 0) end
    return done, err, code, raised
  end
  function db:try_transaction(fn)
    local done, err, code = run(self, fn)
    if done then return true end
    return false, kui.__message(err), code
  end
  function db:transaction(fn)
    local done, err, _, raised = run(self, fn)
    if done then return end
    if raised then error(err, 0) end
    error(err, 2)
  end
  plain(db, { "query", "first", "exec" })
  return true, db
end

-- A waiting call whose answer is bytes: it crosses from its thread as
-- base64, an answer being text.
local function bytes(ok, v, code)
  if not ok then return false, v, code end
  return kui.base64.try_decode(v)
end

--- A key of `opts.length` (32) bytes stretched from `password` by
--- PBKDF2-HMAC (waits): `{ iterations = 600000, hash = "sha256" }`.
function kui.crypto.try_pbkdf2(password, salt, opts)
  return bytes(waits(kui.crypto.__try_pbkdf2, password, salt, opts))
end

--- A key of `opts.length` (32) bytes stretched from `password` by
--- Argon2id (waits): `{ memory = 19456 (KiB), iterations = 2, parallelism = 1 }`.
function kui.crypto.try_argon2(password, salt, opts)
  return bytes(waits(kui.crypto.__try_argon2, password, salt, opts))
end

--- A password to keep and check later, as an Argon2id PHC string (waits).
function kui.crypto.try_hash_password(password, opts)
  return waits(kui.crypto.__try_hash_password, password, opts)
end

--- Whether `password` is the one `hash` was made from (waits).
function kui.crypto.try_verify_password(password, hash)
  return waits(kui.crypto.__try_verify_password, password, hash)
end

--- The secret kept under `name` (waits), nil when there is none.
function kui.secrets.try_get(name, opts)
  return waits(kui.secrets.__try_get, name, opts)
end

--- Keeps `value` under `name` (waits), over what was there.
function kui.secrets.try_set(name, value, opts)
  return waits(kui.secrets.__try_set, name, value, opts)
end

--- Removes the secret under `name` (waits): whether there was one.
function kui.secrets.try_delete(name, opts)
  return waits(kui.secrets.__try_delete, name, opts)
end

--- Whether secrets can be kept now (waits): `true`, or `false`, why, and
--- the code. Never raises.
function kui.secrets.probe(opts)
  local ok, err, code = waits(kui.secrets.__try_probe, opts)
  if ok then return true end
  return false, err, code
end

-- Device enumeration, validation and permission prompts can all wait.
function kui.audio.try_devices(kind) return waits(kui.audio.__try_devices, kind) end
function kui.audio.try_set_output(id) return waits(kui.audio.__try_set_output, id) end
for _, name in ipairs({ "open_input", "open_output" }) do
  local open = kui.audio["__try_" .. name]
  kui.audio["try_" .. name] = function(opts)
    if coroutine.running() == progress_callback_thread then error("http progress callbacks must not yield; use kui.dispatch or spawn a task", 2) end
    local ok, id, finish = open(opts)
    if not ok then return false, id, finish end
    local ready, err, code = kui.__try_await(id)
    if not ready then return false, err, code end
    return true, finish()
  end
end
local stream = kui.audio.__methods
kui.audio.__methods = nil
for _, name in ipairs({ "read", "write", "status" }) do
  stream[name] = raising(function(self, ...) return self["try_" .. name](self, ...) end)
end

-- The plain calls, each made from its `try_` form.
plain(kui, { "worker" })
plain(kui.audio, { "devices", "open_input", "open_output", "set_output" })
plain(kui.base64, { "decode" })
plain(kui.hex, { "decode" })
plain(kui.crypto, { "encrypt", "decrypt", "pbkdf2", "argon2", "hash_password", "verify_password" })
plain(kui.secrets, { "get", "set", "delete" })
plain(kui.json, { "decode", "encode" })
plain(kui.toml, { "decode", "encode" })
plain(kui.yaml, { "decode", "encode" })
plain(kui.fs, { "start", "bytes", "read", "write", "append", "create", "temp_dir", "temp_file", "list", "lines", "walk", "mkdir", "remove", "rename" })
plain(kui.process, { "run", "spawn" })
plain(kui.http, { "client", "configure", "request", "get", "post", "put", "patch", "delete", "head", "serve" })
plain(kui.sqlite, { "open" })
plain(kui.trace, { "open", "read" })

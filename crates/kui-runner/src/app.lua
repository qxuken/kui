-- The packaged host services queued Lua tasks between frames.
local tasks, messages = {}, {}
local first_task, first_message = 1, 1
local batch = 512

-- A continuously self-scheduling queue may never empty. Compact only
-- once the dead prefix is large enough to pay for moving the live tail.
local function compact(queue, first)
  if first > #queue then return {}, 1 end
  if first > batch and first*2 > #queue then
    return table.move(queue, first, #queue, 1, {}), 1
  end
  return queue, first
end

function __kui_tasks_pending()
  return first_task <= #tasks or first_message <= #messages
end
local host = kui.platform == "web" and "in the browser" or ("on " .. kui.platform)

function kui.spawn(fn, ...)
  assert(type(fn) == "function", "kui.spawn takes a function")
  local thread = coroutine.create(fn)
  tasks[#tasks + 1] = { thread = thread, args = table.pack(...) }
  return thread
end

function kui.dispatch(message)
  messages[#messages + 1] = message
end

function on_event(event)
  local handle = rawget(_G, "update")
  if handle then handle(event) end
end

function __kui_run_tasks()
  if not __kui_tasks_pending() then return false end
  -- Snapshot each phase. New tasks and recursive dispatch wait for
  -- the next turn. False releases delivered values without array holes.
  for i = first_task, math.min(#tasks, first_task+batch-1) do
    local task = tasks[i]
    tasks[i], first_task = false, i+1
    local ok, err = coroutine.resume(task.thread, table.unpack(task.args, 1, task.args.n))
    if not ok then
      kui.__task_error(tostring(err))
    elseif coroutine.status(task.thread) ~= "dead" then
      kui.__task_error("kui.spawn: yielding from a task is unavailable " .. host)
    end
  end
  tasks, first_task = compact(tasks, first_task)
  for i = first_message, math.min(#messages, first_message+batch-1) do
    local message = messages[i]
    messages[i], first_message = false, i+1
    local handle = rawget(_G, "update") or rawget(_G, "on_event")
    if handle then
      local ok, err = pcall(handle, message)
      if not ok then kui.__task_error(tostring(err)) end
    end
  end
  messages, first_message = compact(messages, first_message)
  return true
end

local function raising(try)
  return function(...)
    local ok, result = try(...)
    if not ok then error(result, 2) end
    return result
  end
end

for _, name in ipairs({ "read", "write", "mkdir", "remove" }) do
  kui.fs[name] = raising(kui.fs["try_" .. name])
end
kui.json.encode = raising(kui.json.try_encode)
kui.json.decode = raising(kui.json.try_decode)

local function unavailable(name)
  local message = "kui." .. name .. " is unavailable " .. host
  return function() return false, message, "unavailable" end
end
for _, name in ipairs({ "process", "http", "sqlite", "secrets" }) do
  kui[name] = setmetatable({}, { __index = function(_, member)
    if type(member) ~= "string" then return nil end
    local try = unavailable(name .. "." .. member)
    if member:sub(1, 4) == "try_" then return try end
    return raising(try)
  end })
end
kui.try_worker = unavailable("worker")
kui.worker = raising(kui.try_worker)
package.loadlib = function() return nil, "native libraries are unavailable " .. host end

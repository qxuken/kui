-- Lua owns the yielding call stack. The binding owns placements, event
-- routing, deadlines and retirement. No script globals are replaced.
local bind, WAIT, CANCEL, traceback, event_prop = ...
local active = setmetatable({}, { __mode = "k" })
local flow = {}

local function suspend(draw, ms, edit)
  assert(active[coroutine.running()], "expected a running flow component")
  assert(ms == nil or (type(ms) == "number" and ms >= 0 and ms < math.huge),
    "expected a finite, nonnegative delay in milliseconds")
  return coroutine.yield(WAIT, { draw = draw, delay = ms, edit = edit })
end

function flow.wait(draw, ms, edit)
  assert(type(draw) == "function", "flow.wait expects a renderer")
  assert(edit == nil or type(edit) == "function", "expected an edit handler")
  return suspend(draw, ms, edit)
end

function flow.sleep(ms)
  assert(ms ~= nil, "flow.sleep expects milliseconds")
  suspend(nil, ms)
end

function flow.cancel()
  assert(active[coroutine.running()], "expected a running flow component")
  coroutine.yield(CANCEL)
end

local function is_emit(t)
  if type(t) ~= "table" then return false end
  local name = rawget(t, "$emit")
  if type(name) ~= "string" or not event_prop(name) then return false end
  for k in next, t do
    if k ~= "$emit" and k ~= "$fields" then return false end
  end
  return true
end

-- The ordinary router skips non-emits. Validate the whole completion
-- before it can see any part of a flow's answer.
local function validate(result)
  if result == nil or is_emit(result) then return end
  local message = "a flow must return emit(...), a dense list of emits or nil"
  assert(type(result) == "table", message)
  local count = 0
  for k, item in next, result do
    assert(math.type(k) == "integer" and k >= 1 and is_emit(item), message)
    count = count + 1
  end
  for i = 1, count do assert(rawget(result, i) ~= nil, message) end
end

function flow.component(run, launch)
  assert(type(run) == "function", "flow.component expects a function")
  assert(launch == nil or type(launch) == "function", "expected a launcher")
  return bind(function(props)
    active[coroutine.running()] = true
    -- Capture the stack before Lua unwinds. Returning the original object
    -- lets each <close> guard see the real cause, including non-string errors.
    local failures = {}
    local function capture(reason)
      local ok, message = pcall(tostring, reason)
      failures[#failures + 1] = (ok and message or "unprintable Lua error") .. "\n" .. traceback()
      return reason
    end
    local ok, result = xpcall(function()
      local answer = run(props)
      validate(answer)
      return answer
    end, capture)
    if not ok then error(table.concat(failures, "\n"), 0) end
    return result
  end, launch)
end

-- Lua equality merges an integer with an equal float, and both signed
-- zeros. A caller can distinguish these after the wait resumes.
local function same_answer(a, b)
  if not rawequal(a, b) then return false end
  if type(a) ~= "number" then return true end
  return math.type(a) == math.type(b) and (a ~= 0 or 1 / a == 1 / b)
end

-- Only the index crosses the component boundary. A child emit can fill
-- ev.value or ev.op without changing the reply. Keep false and nil distinct
-- from an index the renderer never offered.
local function render(launch, props, ticket, pending, start)
  local control = launch and launch(props, start)
  -- The launcher stays mounted so closing a prompt can restore focus.
  if not pending or not pending.draw then return row { control } end

  -- The builder that creates a message need not be the one that uses
  -- it. Bind each use while lowering the actual node, including uses in
  -- different recordings. A retained Lua message can be placed again.
  -- A script may cache a message after this wait ends. Only the live
  -- wait owns the bindings, and only while their messages are reachable.
  pending.bindings = pending.bindings or setmetatable({}, { __mode = "k" })
  local answers = pending.answers or {}
  pending.draw_id = (pending.draw_id or 0) + 1
  for id, slot in pairs(answers) do
    if not slot.live() then answers[id] = nil end
  end
  local previous, slots = pending.slots or {}, {}
  local index, deferred = 0, false
  local function reply(value)
    local slot
    if not deferred then
      index = index + 1
      slot = previous[index]
    end
    if not slot or not same_answer(slot.value, value) then
      pending.last = (pending.last or 0) + 1
      slot = { id = pending.last, value = value }
      local uses = {}
      function slot.live()
        for i = #uses, 1, -1 do
          if not uses[i]() then table.remove(uses, i) end
        end
        return #uses > 0 or slot.draw == pending.draw_id
      end
      function slot.__kui_reply(live)
        -- A picker or a released sound keeps its answer through delivery.
        -- A recording may turn out to be ineligible for replay. Its
        -- original nodes are still interactive for this draw.
        slot.draw = pending.draw_id
        if live then uses[#uses + 1] = live end
        answers[slot.id] = slot
      end
    end
    if not deferred then slots[index] = slot end
    local meta = setmetatable({ __kui_reply = slot.__kui_reply }, { __mode = "v" })
    pending.bindings[meta] = slot
    return setmetatable({ ["$flow"] = { binding = "kui.flow", ticket = ticket, op = "reply", id = slot.id } }, meta)
  end
  local edit = pending.edit and { ["$flow"] = { binding = "kui.flow", ticket = ticket, op = "edit" } }
  local view = pending.draw(reply, edit, ticket)
  assert(type(view) == "table", "flow.wait renderer must return a node")
  deferred = true
  pending.slots, pending.answers = slots, answers
  local scoped = row { key = "wait." .. ticket, view }
  if control then return row { control, scoped } end
  return scoped
end

return flow, render

-- Independent comparison baseline. No flow.component, yield or resume.
local ask = require("kit.ask")
local controller = require("guide.explicit")
local driver = {}
local windows, serial = {}, 0

local function prepare(page)
  local allowed = ask.validate(page)
  serial = serial + 1
  page.ticket, page.allowed = serial, allowed
end

function driver.current(window, key)
  local session = windows[window] and windows[window][key]
  return session and session.page
end

-- Only a view has env. Arm once per ticket, even on a layout retry.
function driver.draw(env, key)
  local page = driver.current(env.window.id, key)
  if page and page.delay then
    if not page.armed then
      assert(env.after("workflow", page.delay, { kind = "timeout", ticket = page.ticket }))
      page.armed = true
    end
  else
    env.cancel_timer("workflow")
  end
  return page
end

function driver.forget(window, key)
  local owners = windows[window]
  if not owners then return end
  if key then owners[key] = nil end
  if not key or not next(owners) then windows[window] = nil end
end

local function advance(session, input)
  local page, result = session.step(session.state, input)
  if page then
    prepare(page)
    session.page = page
  else
    assert(type(result) == "table", "workflow must return a result table")
    return result
  end
end

function driver.handle(ev, at, run)
  local window, key = at.window, at.instance
  if not key or not run or (at.key_repeat and ev.kind ~= "edit") then return end
  local owners = windows[window] or {}
  local session = owners[key]
  local input
  if ev.kind == "start" then
    if session then return end
    session = { component = at.component, step = run.step, state = {} }
    windows[window], owners[key] = owners, session
    input = ev.input
  else
    if not session or session.component ~= at.component then return end
    local page = session.page
    if not page or ev.ticket ~= page.ticket then return end
    if ev.kind == "cancel" then return driver.forget(window, key) end
    if ev.kind == "edit" and page.field then
      page.value, page.problem = ev.change.text, nil
      return
    elseif ev.kind == "timeout" and page.armed and at.event == "timer" then
      input = nil
    elseif ev.kind == "answer" and page.allowed[ev.id] then
      input = page.field and page.value or ev.id
    else
      return
    end
  end

  session.page = nil -- consume the ticket before resuming, even on failure
  local ok, result = pcall(advance, session, input)
  if not ok then
    driver.forget(window, key)
    error(result, 0)
  end
  if result then
    driver.forget(window, key)
    return result
  end
end

function driver.action(env, props, inst)
  local page = driver.draw(env, inst.key)
  local function reply(id)
    if id == "cancel" then return { kind = "cancel", ticket = page.ticket } end
    return { kind = "answer", ticket = page.ticket, id = id }
  end
  return row {
    ask.launcher(props, not page and { kind = "start", input = props.input } or nil),
    page and ask.dialog(page, reply, { kind = "edit", ticket = page.ticket }, page.ticket) or nil,
  }
end

function driver.on_event(ev, at)
  if at.event == "timer" then
    if ev.kind ~= "timeout" then return end
  elseif at.event ~= "component" or at.from ~= "kit" then return end
  local result = driver.handle(ev, at, controller)
  if result then return emit("on_done", result) end
end

return driver

-- Exercise the explicit comparison driver without a window.
local event, unmount = on_event, on_unmount
local ask = require("kit.ask")
local driver = require("guide.driver")
assert(event == on_event and unmount == on_unmount)
for _, id in ipairs { "cancel", "same" } do
  local page = { title = "Bad", choices = { { id = "same", label = "First" }, { id = id, label = "Last" } } }
  local ok, err = pcall(ask.validate, page)
  assert(not ok and err:find("unique choice ID"))
end

local function check_machine()
  local a = { window = 1, instance = 7, component = "demo/a" }
  local run = require("guide.explicit")
  local function page(at) return driver.current(at.window, at.instance) end
  local pending
  local env = {
    window = { id = a.window },
    after = function(_, _, ev)
      assert(not pending, "armed the same timer twice")
      pending = ev
      return true
    end,
    cancel_timer = function() pending = nil end,
  }
  local function send(ev, source)
    a.event = source or "component"
    local result = driver.handle(ev, a, run)
    driver.draw(env, a.instance)
    return result
  end
  local function choose(id)
    return send({ kind = "answer", id = id, ticket = page(a).ticket })
  end
  local function begin()
    send({ kind = "start", input = { revision = 9 } })
    send({ kind = "edit", change = { text = "Office" }, ticket = page(a).ticket })
    choose("submit")
    driver.draw(env, a.instance)
    return assert(pending)
  end
  a.key_repeat = true
  send({kind="start", input={revision=9}})
  assert(not page(a))
  a.key_repeat = nil
  local old_timer = begin()
  a.key_repeat = true
  send({kind="cancel",ticket=old_timer.ticket})
  assert(page(a).ticket == old_timer.ticket)
  a.key_repeat = nil
  send({ kind = "cancel", ticket = old_timer.ticket })
  assert(not pending)
  local lookup = begin()
  send(old_timer, "timer")
  send(lookup, "component")
  assert(page(a).ticket == lookup.ticket)
  send(lookup, "timer")
  choose("two-way")
  choose("ask")
  choose("apply")
  local first_apply = assert(pending)
  choose("back")
  assert(not pending)
  choose("apply")
  local second_apply = assert(pending)
  assert(not send(first_apply, "timer") and page(a).ticket == second_apply.ticket)
  assert(send(second_apply, "timer").revision == 9)
  assert(not send({ kind = "answer", id = "now", ticket = second_apply.ticket }))
  assert(not send(second_apply, "timer") and not page(a))
end

kui.next_frame(function()
  check_machine()
  print("Workflow checks passed")
  kui.exit(0)
end)

function view() return row {} end

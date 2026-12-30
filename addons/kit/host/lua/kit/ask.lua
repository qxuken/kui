-- Kit prompts for a placed extension. The renderer also works with an
-- ordinary state machine: it knows nothing about coroutine ownership.
local flow = require("kui.flow")
local ask = {}

function ask.launcher(props, start)
  return component("kit/button", {
    key = "start", label = props.label, disabled = props.disabled or start == nil,
    tooltip = (not start and "Action in progress.") or props.tooltip, on_press = start,
  })
end

---Render a launch button. A completed run emits on_done to the owner.
---@param run fun(input: any): any A serializable result, or nil to finish silently.
---@return kui.FlowComponent
function ask.action(run)
  return flow.component(function(props)
    local result = run(props.input)
    if result ~= nil then return emit("on_done", result) end
  end, ask.launcher)
end

-- Input pages in both controllers use this same action.
local function actions_for(page)
  if page.field then
    assert(not page.choices and not page.delay, "a field cannot also have choices or a deadline")
    return { { id = "submit", label = page.submit or "Continue…" } }
  end
  return page.choices or {}
end

function ask.dialog(page, reply, edit, key)
  local cancel = reply("cancel")
  local actions = {}
  if page.dismiss ~= false then
    actions[1] = component("kit/button", {
      key = "cancel", label = page.dismiss or "Close", on_press = cancel,
    })
  end
  for _, choice in ipairs(actions_for(page)) do
    actions[#actions + 1] = component("kit/button", {
      key = choice.id, label = choice.label, variant = choice.variant, on_press = reply(choice.id),
    })
  end
  -- Keep the safe exit first in keyboard order. More than a few
  -- actions need the scrolling body instead of the single-row footer.
  local list
  if #actions > 3 then
    list = column { width = "grow", gap = 8, table.unpack(actions) }
    actions = {}
  end
  return component("kit/dialog", {
    key = "question." .. key, title = page.title, on_dismiss = cancel, width = 440,
  }, {
    text(page.detail or "", { size = "$kitSize",
      family = "$kitUi", color = "$kitFg", wrap = "word" }),
    page.field and component("kit/text_field", {
      key = "field." .. key, label = page.field, mono = page.mono, value = page.value, error = page.problem,
      on_change = edit, on_submit = reply("submit"),
    }) or nil,
    list,
    actions = actions,
  })
end

---@class kit.AskChoice
---@field id string
---@field label string
---@field variant? kit.Variant

---@class kit.AskPrompt
---@field title string
---@field detail? string
---@field dismiss? string

---@class kit.AskOptions : kit.AskPrompt
---@field choices kit.AskChoice[]

---@class kit.AskProgress : kit.AskPrompt
---@field delay number Milliseconds until timeout.

---@class kit.AskCountdown : kit.AskOptions
---@field delay number Milliseconds until timeout.

---@class kit.AskFieldPage : kit.AskField
---@field value? string
---@field problem? string
---@field mono? boolean

---@alias kit.AskPage kit.AskOptions|kit.AskProgress|kit.AskCountdown|kit.AskFieldPage

---Shared with the explicit controller. Dismissal is never an answer.
---@param page kit.AskPage
---@return table<string, boolean>
function ask.validate(page)
  assert(type(page.title) == "string" and page.title ~= "", "expected a title")
  local ids, count = {}, 0
  local choices = actions_for(page)
  for index, choice in pairs(choices) do
    assert(math.type(index) == "integer" and index >= 1, "expected a list of choices")
    assert(type(choice.id) == "string" and choice.id ~= "" and choice.id ~= "cancel"
      and not ids[choice.id] and type(choice.label) == "string" and choice.label ~= "",
      "expected a unique choice ID and label")
    ids[choice.id], count = true, count + 1
  end
  for i = 1, count do assert(choices[i], "expected a dense list of choices") end
  if page.delay ~= nil then
    assert(type(page.delay) == "number" and page.delay >= 0 and page.delay < math.huge,
      "expected a finite, nonnegative delay in milliseconds")
  else
    assert(count > 0, "expected choices or a delay")
  end
  return ids
end

local function prompt(page)
  ask.validate(page)
  local function edit(ev)
    page.value, page.problem = ev.change.text, nil
  end
  local answer = flow.wait(function(reply, change, key)
    return ask.dialog(page, reply, change, key)
  end, page.delay, page.field and edit or nil)
  if answer == "cancel" then flow.cancel() end
  return answer
end

---@param page kit.AskOptions
---@return string
function ask.choice(page)
  assert(not page.field, "use ask.input or ask.number for a field")
  assert(page.delay == nil, "use ask.countdown for a timed choice")
  return prompt(page)
end

---@class kit.AskConfirmation
---@field title string
---@field detail? string
---@field accept string
---@field decline string

---Declining returns false. Escape dismisses the whole action.
---@param spec kit.AskConfirmation
---@return boolean
function ask.confirm(spec)
  return prompt {
    title = spec.title, detail = spec.detail, dismiss = false,
    choices = { { id = "decline", label = spec.decline }, { id = "accept", label = spec.accept } },
  } == "accept"
end

---@param page kit.AskProgress
function ask.progress(page)
  assert(page.delay and not (page.choices and page.choices[1]), "expected a delay without choices")
  prompt(page)
end

---@param page kit.AskCountdown
---@return string? id Nil on timeout.
function ask.countdown(page)
  assert(page.delay and page.choices and page.choices[1], "expected a delay and choices")
  return prompt(page)
end

local function in_range(spec, n)
  return math.tointeger(n) ~= nil and (not spec.min or n >= spec.min) and (not spec.max or n <= spec.max)
end

-- Validation may suspend. The text survives retries, including a
-- second prompt opened by the validator. Return an error or nil.
local function read(spec, parse, mono)
  local initial = spec.value
  if type(initial) == "number" then initial = math.tointeger(initial) or initial end
  local page = { title = spec.title, detail = spec.detail, field = spec.field or spec.title,
    dismiss = spec.dismiss, submit = spec.submit, mono = mono, value = tostring(initial or "") }
  while true do
    assert(prompt(page) == "submit")
    local value, problem = parse(page.value)
    if not problem and spec.validate then
      local normalized
      problem, normalized = spec.validate(value)
      assert(problem == nil or type(problem) == "string", "validator must return a problem string or nil")
      if not problem and normalized ~= nil then
        assert(type(normalized) == type(value), "validator changed the field type")
        if type(value) == "number" then
          assert(in_range(spec, normalized), "validator must return a whole number in range")
        end
        value = normalized
      end
    end
    if not problem then return value end
    page.problem = problem
  end
end

---@class kit.AskField
---@field submit? string
---@field title string
---@field field? string
---@field dismiss? string
---@field detail? string

---@class kit.AskInput : kit.AskField
---@field value? string
---@field validate? fun(value: string): string?, string? Error and optional normalized value.

---@class kit.AskNumber : kit.AskField
---@field value? string|number
---@field validate? fun(value: number): string?, number? Error and optional normalized value.
---@field min? number
---@field max? number
---@field error? string

---@param spec kit.AskInput
---@return string
function ask.input(spec)
  return read(spec, function(text) return text end)
end

function ask.parse_number(spec, text)
  local n = tonumber(text)
  -- tonumber falls back to a rounded float outside the integer range.
  if math.type(n) ~= "integer" or not text:match("^%-?%d+$") or not in_range(spec, n) then
    return nil, spec.error or "Enter a whole number in range."
  end
  return n
end

---@param spec kit.AskNumber
---@return number
function ask.number(spec)
  return read(spec, function(text) return ask.parse_number(spec, text) end, true)
end

return ask

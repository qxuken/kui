local test = require("kui.test")

local function start(engine)
  test.start { args = { "--onboarding", engine } }
  test.press("Start setup…")
end

local function name(value)
  test.type("Setup device name", value)
  test.press("Continue…")
end

local function replace(field, value)
  test.click(field)
  test.key("home")
  test.key("end", { shift = true })
  test.type(value)
  test.key("enter")
end

-- A timer delivers after a finished frame. Draw the resulting page too.
local function elapse(ms)
  test.advance(ms)
  test.advance(0)
end

local function checked(engine)
  start(engine)
  name("Travel")
  elapse(720)
end

local function visible(text)
  for _, node in ipairs(test.nodes()) do
    if node.text and node.text:find(text, 1, true) then return true end
  end
  return false
end

-- Each implementation runs the same assertions in a fresh test file.
local tests = {}
function tests.guided(engine)
  test.it(engine .. " checks the name and applies two-way sync at the deadline", function()
    start(engine)
    name("Travel")
    test.advance(699)
    test.expect(visible("Checking device name")):to_be(true)
    elapse(20)
    test.press("Sync both ways…")
    test.press("Ask me…")
    test.press("Use settings…")
    test.advance(2999)
    test.expect(test.model().draft_revision):to_be(0)
    elapse(20)
    local m = test.model()
    test.expect(m.draft.device_name):to_be("Travel")
    test.expect(m.draft.mode):to_be("two-way")
    test.expect(m.draft.conflicts):to_be("ask")
    test.expect(m.draft_revision):to_be(1)
    test.press("Undo: " .. m.toast.message)
    test.expect(test.model().draft):to_equal(m.saved)
  end)

  test.it(engine .. " retries invalid, taken and corrected names, then retries backup limits", function()
    start(engine)
    name("/")
    local allowed = "Use 2–24 characters from A–Z, a–z, 0–9, spaces or hyphens."
    test.expect(visible(allowed)):to_be(true)
    replace("Setup device name", "Café")
    test.expect(visible(allowed)):to_be(true)
    replace("Setup device name", "Studio")
    elapse(720)
    test.expect(visible("Studio is already in use")):to_be(true)
    replace("Setup device name", "Office")
    elapse(720)
    test.press("Back up only…")
    test.type("Backup limit", "10001")
    test.press("Continue…")
    test.expect(visible("Enter a whole number")):to_be(true)
    replace("Backup limit", "1500")
    test.press("Use settings…")
    test.press("Apply now")
    elapse(3200)
    local m = test.model()
    test.expect(m.draft.device_name):to_be("Office")
    test.expect(m.draft.mode):to_be("upload")
    test.expect(m.draft.upload_limit):to_be(1500)
    test.expect(m.draft.conflicts):to_be(m.saved.conflicts)
    test.expect(m.draft_revision):to_be(1)
    test.expect(#m.toasts):to_be(1)
  end)

  test.it(engine .. " drops abandoned answers and disarms a pending apply", function()
    checked(engine)
    test.press("Sync both ways…")
    test.press("Ask me…")
    test.press("Use settings…")
    test.advance(2900)
    test.press("Go back…")
    elapse(250)
    test.expect(test.model().draft_revision):to_be(0)
    test.press("Change sync…")
    test.press("Back up only…")
    test.type("Backup limit", "0")
    test.press("Continue…")
    test.press("Use settings…")
    test.press("Apply now")
    local m = test.model()
    test.expect(m.draft.mode):to_be("upload")
    test.expect(m.draft.upload_limit):to_be(0)
    test.expect(m.draft.conflicts):to_be("keep-both")
    test.expect(m.draft_revision):to_be(1)
  end)

  test.it(engine .. " cancels during lookup and ignores its deadline on restart", function()
    start(engine)
    name("Studio")
    test.advance(500)
    test.key("escape")
    test.press("Start setup…")
    name("Travel")
    elapse(350)
    test.expect(visible("Checking device name")):to_be(true)
    elapse(380)
    test.press("Sync both ways…")
    test.press("Keep both…")
    test.press("Use settings…")
    test.advance(2999)
    test.press("Stop setup")
    elapse(250)
    test.expect(test.model().draft):to_equal(test.model().saved)
    test.expect(test.model().draft_revision):to_be(0)
  end)

  test.it(engine .. " keeps the original timer through layout changes", function()
    start(engine)
    name("Laptop")
    test.advance(400)
    test.resize(920, 680)
    test.advance(200)
    test.resize(1040, 760)
    elapse(120)
    test.press("Back up only…")
    test.press("Stop setup")
    test.expect(test.model().draft_revision):to_be(0)
  end)

  test.it(engine .. " abandons a pending apply when the underlying draft changes", function()
    checked(engine)
    test.press("Sync both ways…")
    test.press("Ask me…")
    test.press("Use settings…")
    test.dispatch { kind = "set", key = "device_name", change = { text = "Other" } }
    elapse(3200)
    test.expect(test.model().draft.device_name):to_be("Other")
    test.expect(test.model().draft.conflicts):to_be("keep-both")
    test.expect(test.model().draft_revision):to_be(1)
    test.press("Start setup…")
    test.press("Stop setup")
  end)
end
function tests.sync()
  test.it("reuses sync settings alone without asking for a name or starting a grace period", function()
    test.start { args = { "--onboarding", "sync" } }
    test.dispatch { kind = "set", key = "device_name", change = { text = "Already named" } }
    test.press("Change sync…")
    test.expect(visible("How should this device sync?") and visible("For Already named,")):to_be(true)
    test.press("Back up only…")
    test.type("Backup limit", "10001")
    test.press("Apply")
    test.expect(visible("Enter a whole number")):to_be(true)
    replace("Backup limit", "750")
    local m = test.model()
    test.expect(m.draft.device_name):to_be("Already named")
    test.expect(m.draft.upload_limit):to_be(750)
    test.expect(m.draft.mode):to_be("upload")
    test.expect(m.draft_revision):to_be(2)
    test.press("Undo: " .. m.toast.message)
    test.expect(test.model().draft.device_name):to_be("Already named")
    test.expect(test.model().draft.mode):to_be("two-way")
    test.press("Change sync…")
    test.press("Sync both ways…")
    test.press("Ask me")
    test.expect(test.model().draft.conflicts):to_be("ask")
    test.expect(test.model().toast.message):to_be("Changed 1 setting. Save to keep changes.")
    local revision = test.model().draft_revision
    test.press("Change sync…")
    test.press("Sync both ways…")
    test.press("Ask me")
    test.expect(test.model().draft_revision):to_be(revision)
    test.expect(test.model().toast.message):to_be("No settings changed.")
    test.expect(test.model().toast.undo):to_be(nil)
    local long = string.rep("W", 40)
    test.dispatch { kind = "set", key = "device_name", change = { text = long } }
    test.press("Change sync…")
    test.advance(250)
    local bottom, top
    for _, node in ipairs(test.nodes()) do
      if node.text == "How should this device sync?" then bottom = node.rect.y + node.rect.h end
      if node.text and node.text:find("For " .. long, 1, true) then top = node.rect.y end
    end
    test.expect(bottom ~= nil and top ~= nil and bottom <= top):to_be(true)
    test.press("Stop setup")
    for _, blank in ipairs({ "", "   " }) do
      test.dispatch { kind = "set", key = "device_name", change = { text = blank } }
      test.press("Change sync…")
      test.expect(visible("How should this device sync?")):to_be(true)
      test.press("Stop setup")
      test.expect(test.model().draft.device_name):to_be(blank)
    end
  end)
end

return tests

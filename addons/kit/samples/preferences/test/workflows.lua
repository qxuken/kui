local test = require("kui.test")

local function edit()
  test.start { args = { "--workflows" } }
  test.dispatch { kind = "set", key = "device_name", change = { text = "Laptop" } }
  test.dispatch { kind = "set", key = "versions", change = { value = 9 } }
end

test.it("resets just General and offers Undo", function()
  edit()
  test.press("Reset…")
  -- Focus starts on Keep settings. Tab selects the first answer.
  test.key("tab")
  test.key("enter")
  test.expect(test.model().draft.device_name):to_be("Laptop")
  test.key("tab")
  test.key("enter")
  test.expect(test.model().draft.device_name):to_be("Maren’s MacBook Pro")
  test.expect(test.model().draft.versions):to_be(9)
  test.expect(test.model().toast.message):to_be("1 General setting reset. Save to keep changes.")
  test.press("Undo: " .. test.model().toast.message)
  test.expect(test.model().draft.device_name):to_be("Laptop")
end)

test.it("dismissal cancels a reset and a new session can reset everything", function()
  edit()
  test.click("Reset…")
  test.advance(180)
  test.click("Reset all…")
  test.key("escape")
  test.expect(test.model().draft.versions):to_be(9)
  test.press("Reset…")
  test.press("Reset all…")
  test.press("Reset")
  test.expect(test.model().draft):to_equal(test.model().saved)
  test.expect(test.model().toast.message):to_be("2 settings reset. Save to keep changes.")
end)

test.it("resets related settings in Sync without losing the device name", function()
  edit()
  test.dispatch { kind = "section", section = "sync" }
  test.dispatch { kind = "all_folders", toggle = { checked = true } }
  test.press("Reset…")
  test.press("Reset Sync…")
  test.press("Reset")
  local draft = test.model().draft
  test.expect(draft.desktop):to_be(false)
  test.expect(draft.downloads):to_be(false)
  test.expect(draft.versions):to_be(30)
  test.expect(draft.device_name):to_be("Laptop")
end)

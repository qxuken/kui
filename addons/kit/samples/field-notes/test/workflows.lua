local test = require("kui.test")

local function open()
  test.start { args = { "--workflows", "--db", ":memory:" } }
  test.wait_for(function() return not test.model().loading end)
  -- Inspect exactly what the next-frame callback gives the clipboard.
  test.eval([[
    local next_frame = kui.next_frame
    kui.next_frame = function(fn)
      next_frame(function(env)
        fn({ set_clipboard = function(s) copied = s; env.set_clipboard(s) end })
      end)
    end
  ]])
end

test.it("copies the current note in Markdown", function()
  open()
  test.expect(test.eval('require("copy").count(1234567)')):to_be("1,234,567")
  test.press("Copy…")
  test.press("Copy current…")
  test.press("Copy Markdown")
  test.frames(1)
  local content = test.eval("copied")
  test.expect(content):to_contain("# Q4 planning")
  test.expect(content):to_contain("- [x] Pull basket size")
  test.expect(content).never:to_contain("Groceries for Saturday")
end)

test.it("copies the filtered list as plain text after cancelling", function()
  open()
  test.dispatch { kind = "nav", notebook = "home" }
  test.press("Copy…")
  test.press("Copy current…")
  test.press("Skip copy")
  test.expect(test.eval("copied")):to_be(nil)
  test.press("Copy…")
  test.press("Copy all 3…")
  test.press("Copy text")
  test.frames(1)
  local content = test.eval("copied")
  test.expect(content):to_contain("Groceries for Saturday")
  test.expect(content):to_contain("Gift ideas")
  test.expect(content).never:to_contain("Q4 planning")
  test.expect(content).never:to_contain("# Groceries")
end)

test.it("unmounts a pending choice when the search changes", function()
  open()
  test.press("Copy…")
  test.press("Copy current…")
  test.dispatch { kind = "query", change = { text = "Groceries for Saturday" } }
  test.press("Copy…")
  -- One result skips the scope question.
  test.press("Copy Markdown")
  test.frames(1)
  test.expect(test.eval("copied")):to_contain("# Groceries for Saturday")
end)

test.it("offers the sole visible note when the open note was unpinned", function()
  open()
  test.dispatch { kind = "nav", notebook = "pinned" }
  test.dispatch { kind = "pin", toggle = { on = false } }
  test.press("Copy…")
  test.press("Copy visible…")
  test.press("Copy Markdown")
  test.frames(1)
  test.expect(test.eval("copied")):to_contain("# Groceries for Saturday")
  test.expect(test.eval("copied")).never:to_contain("Q4 planning")
  test.press("Copy…")
  test.press("Copy current…")
  test.press("Copy Markdown")
  test.frames(1)
  test.expect(test.eval("copied")):to_contain("# Q4 planning")
end)

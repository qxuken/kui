-- Click the drawn application menu used on Windows and Linux.
local test = require("kui.test")

test.it("File opens the recording picker", function()
  test.start()
  -- The headless host answers the file dialog with a cancellation.
  test.eval([[
    local handle = update
    function update(msg)
      if msg.kind == "picked" then picker_answered = true end
      handle(msg)
    end
  ]])
  test.click("File")
  test.click("Open…")
  test.frames(1)
  test.expect(test.eval("return picker_answered")):to_be(true)
end)

test.it("View toggles Live and reads pending frames when resumed", function()
  local path = assert(os.getenv("KUI_PERF_TEST_GROWING"))
  test.start { args = { path } }
  test.click("Got it")
  test.click("View")
  test.click("Live")
  test.expect(test.model().live):to_be(false)
  test.expect(test.eval([[
    local rest = assert(os.getenv("KUI_PERF_TEST_REST"))
    frames_before = #model.ins.rec.frames
    kui.fs.append(model.path, kui.fs.read(rest))
    update({ kind = "moved" })
    return model.waiting > 0 and #model.ins.rec.frames == frames_before
  ]])):to_be(true)
  test.click("View")
  test.click("Live")
  test.expect(test.model().live):to_be(true)
  test.expect(test.eval("return model.waiting == 0 and #model.ins.rec.frames > frames_before")):to_be(true)
end)

test.it("Help opens the keys card", function()
  test.start()
  test.click("Help")
  test.click("Keys and gestures")
  test.expect(test.model().help):to_be(true)
end)

test.it("View navigates and Open Recent reopens the recording", function()
  local path = assert(os.getenv("KUI_PERF_TEST_RECORDING"))
  test.start { args = { path } }
  test.resize(480, 420)
  test.click("Got it")
  test.expect(test.model().help):to_be(false)
  test.click("Filters")
  test.click("Slow")
  test.expect(test.eval("return model.ins.frames")):to_be("slow")
  -- Reset appearing must not squeeze the frame selector out of the viewport.
  test.click("All frames")
  test.expect(test.eval("return model.ins.frames")):to_be("all")
  test.click("Slow")
  test.click("Reset filters")
  test.expect(test.eval("return model.ins.frames")):to_be("all")
  test.resize(1024, 720)
  test.key("w")
  test.expect(test.eval("return model.ins.follow")):to_be(false)
  test.click("View")
  test.click("Go to the latest")
  test.expect(test.eval([[
    local ins = model.ins
    return ins.follow and ins.v0 > ins.session.start and math.abs(ins.v1 - ins.session.finish) < 1e-9
  ]])):to_be(true)
  test.click("View")
  test.click("Fit the recording")
  test.expect(test.eval([[
    local ins = model.ins
    return ins.v0 == ins.session.start and ins.v1 == ins.session.finish
  ]])):to_be(true)

  -- A new inspector starts with no frame selected.
  test.key("l")
  test.expect(test.eval("return model.ins.frame")):to_be(0)
  test.click("File")
  test.click("Open Recent")
  test.click(path:match("[^/\\]+$"))
  test.expect(test.eval("return model.ins.frame")):to_be(-1)
end)

test.it("Desktop opening keeps bundles inert until confirmed", function()
  local path = "A project with spaces.kui"
  test.start { args = { path } }
  test.resize(480, 420)
  test.expect(test.model().bundle):to_be(path)
  test.click("Cancel")
  test.expect(test.eval("return model.bundle == nil")):to_be(true)
  test.eval([[
    local trace = assert(os.getenv("KUI_PERF_TEST_RECORDING"))
    update({kind="documents", open={paths={trace}}})
    assert(model.path == trace)
    update({kind="dropped", drop={phase="drop", paths={"Another.KUI"}}})
    assert(model.bundle == "Another.KUI" and not model.help)
  ]])
  test.key("escape")
  test.expect(test.eval("return model.bundle == nil and model.ins ~= nil")):to_be(true)
end)

test.it("Desktop confirmation launches exactly once and reports errors", function()
  test.mock_process { op = "spawn", response = { code = 1, stderr = "Invalid Kui archive" } }
  test.start()
  local path = test.eval([[
    local file = kui.fs.temp_file({ suffix = " with spaces.kui" })
    update({ kind = "documents", open = { paths = { file } } })
    return file
  ]])
  test.frames(1)
  test.expect(#test.calls("process")):to_be(0)
  test.click("Run app")
  test.frames(3)
  local calls = test.calls("process")
  test.expect(#calls):to_be(1)
  test.expect(calls[1].args.args):to_equal({ "run", path })
  test.expect(test.model().error):to_be("Invalid Kui archive")
end)

test.it("Compact trace navigation keeps the active table and reveals picked details", function()
  test.start { args = { assert(os.getenv("KUI_PERF_TEST_RECORDING")) } }
  test.click("Got it")
  test.resize(480, 420)
  test.click("choice: Detail")
  test.click("Origins")
  test.expect(test.eval("return model.ins.tab")):to_be("origins")
  test.resize(1460, 820)
  test.click("Frames")
  test.resize(480, 420)
  test.expect(test.eval("return model.ins.pane")):to_be("frames")
  test.eval([[
    update({kind="ins_span", select={row=0}})
    assert(model.ins.pane == "detail" and model.ins.span == 0)
  ]])
  test.frames(2)
  test.key("escape")
  test.expect(test.eval("return model.ins.span")):to_be(-1)
end)

test.it("Manual navigation leaves Latest and app prompts cannot stall statistics", function()
  test.start { args = { assert(os.getenv("KUI_PERF_TEST_RECORDING")) } }
  test.click("Got it")
  test.eval([[
    update({kind="ins_latest"})
    update({kind="ins_fit"})
    assert(not model.ins.follow, "Fit should leave Latest")
    update({kind="ins_latest"})
  ]])
  test.key("0")
  test.expect(test.eval("return model.ins.follow")):to_be(false)
  test.key("w")
  test.eval([[
    update({kind="documents", open={paths={"Example.kui"}}})
    assert(model.bundle)
  ]])
  test.advance(350)
  test.click("Cancel")
  test.advance(350)
  test.expect(test.eval("return not model.ins.stale and not model.ins.restat_due")):to_be(true)
end)

test.it("Trace search takes typing and navigation does not rewrite preferences", function()
  test.start { args = { assert(os.getenv("KUI_PERF_TEST_RECORDING")) } }
  test.click("Got it")
  test.resize(480, 420)
  test.eval([[
    local write = kui.fs.try_write
    pref_writes = 0
    kui.fs.try_write = function(path, ...)
      if path:match("prefs%.json$") then pref_writes = pref_writes + 1 end
      return write(path, ...)
    end
    update({kind="ins_frame", select={row=0}})
    update({kind="ins_overview", value={x=0,w=100}, drag={x=40}})
    update({kind="ins_span", select={row=0}})
    assert(pref_writes == 0)
  ]])
  test.key("/")
  test.frames(2)
  test.type("layout")
  test.expect(test.eval("return model.ins.name")):to_be("layout")
  test.expect(test.eval("return not kui.data_dir or pref_writes > 0")):to_be(true)
end)

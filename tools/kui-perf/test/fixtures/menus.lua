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

test.it("Desktop opens only a named document profile without saving it", function()
  test.mock_process { op = "spawn", response = { code = 1, stderr = "private diagnostics" } }
  test.start()
  test.eval([[
    kui.name = "Kui"
    kui.args = { "--document-sessions" }
    update({kind="document_url",change={text="kui://studio?secret=x"}})
  ]])
  test.frames(1)
  test.click("Connect")
  test.frames(1)
  test.expect(#test.calls("process")):to_be(0)
  test.eval([[update({kind="document_url",change={text=""}})]])
  test.frames(1)
  test.click("Document URL for a server or saved session")
  test.type("kui://studio")
  test.expect(test.model().url):to_be("kui://studio")
  test.key("enter")
  test.frames(3)
  local calls = test.calls("process")
  test.expect(#calls):to_be(1)
  test.expect(calls[1].args.args):to_equal({ "connect", "kui://studio" })
  test.expect(test.model().connection_error):to_be("Could not open viewer. Check your session profile.")
  test.expect(test.model().prefs.url):to_be(nil)
end)

test.it("Desktop enrolls only after approval and reopens the exact address", function()
  test.mock_process { op = "spawn", response = { code = 0 } }
  test.mock_process { op = "spawn", response = { code = 0 } }
  test.start()
  test.eval([[
    kui.name = "Kui"
    kui.args = { "--document-sessions" }
    for _,url in ipairs({"kui://10.0.0.1:0","kui://10.0.0.1:65536","kui://192.168.256.4:443","kui://1.1.1.1:443"}) do
      update({kind="document_url",change={text=url}})
      update({kind="connect"})
    end
    model.viewers["kui://chat.example:43965"] = true
    update({kind="document_url",change={text="KUI://CHAT.Example:43965/"}})
    update({kind="connect"})
    assert(model.connection_error == "This profile already has a viewer open")
    local u = "kui://192.168.2.1:43965"
    update({kind="document_url",change={text=u}})
    update({kind="invited",name=u,files={paths={"/tmp/one.kui-invite"}}})
    update({kind="document_url",change={text="kui://10.0.0.1:443"}})
    assert(model.invitation == nil)
    update({kind="invited",name=u,files={paths={"/tmp/stale.kui-invite"}}})
    assert(model.invitation == nil)
    update({kind="document_url",change={text=u}})
    update({kind="invited",name=u,files={paths={"/tmp/a file.kui-invite"}}})
  ]])
  test.frames(2)
  test.expect(#test.calls("process")):to_be(0)
  test.click("Enroll and connect")
  test.frames(8)
  local calls = test.calls("process")
  local url = "kui://192.168.2.1:43965"
  test.expect(#calls):to_be(2)
  test.expect(calls[1].args.args):to_equal({"session","enroll",url,"/tmp/a file.kui-invite"})
  test.expect(calls[2].args.args):to_equal({"connect",url})
  test.expect(test.model().invitation):to_be(nil)
  test.expect(test.model().prefs.url):to_be(nil)
end)

test.it("Desktop server link prefills and clears previous consent without dialing", function()
  test.start()
  test.eval([[
    kui.name = "Kui"
    kui.args = { "--document-sessions" }
    model.url,model.invitation = "kui://localhost:1", "/tmp/previous.kui-invite"
    update({kind="documents", open={paths={"kui://chat.example:43965"}}})
    assert(model.url == "kui://chat.example:43965" and not model.invitation)
    for _,v in ipairs({"kui://studio", "kui://chat.lan:2?a", "kui://a..b:4","kui://127.1:4"}) do
      update({kind="documents", open={paths={v}}})
      assert(model.url == "kui://chat.example:43965")
    end
  ]])
  test.frames(3)
  test.expect(#test.calls("process")):to_be(0)
end)

test.it("Guest browsing, device enrollment and approval each need their own action", function()
  for _=1,3 do test.mock_process { op = "spawn", response = { code = 0 } } end
  test.start()
  test.eval([[
    kui.name = "Kui"
    kui.args = { "--document-sessions" }
    model.invitation = "/tmp/previous.kui-invite"
    update({kind="documents",open={paths={"kui://shop.lan:4#sha256="..string.rep("a",64)}}})
    assert(model.invitation == nil)
  ]])
  test.frames(3)
  test.expect(#test.calls("process")):to_be(0)
  test.click("Browse as guest")
  test.frames(8)
  test.eval([[
    model.viewers[model.url] = true
    update({kind="invited",name=model.url,files={paths={"/tmp/device.kui-invite"}}})
  ]])
  test.frames(3)
  test.click("Enroll device")
  test.frames(8)
  test.expect(#test.calls("process")):to_be(2)
  test.eval([[
    update({kind="approval_code",change={text="0123456789ab"}})
  ]])
  test.frames(3)
  test.click("Approve sign-in")
  test.frames(8)
  local calls = test.calls("process")
  local url = "kui://shop.lan:4#sha256="..string.rep("a",64)
  test.expect(#calls):to_be(3)
  test.expect(calls[1].args.args):to_equal({"connect",url})
  test.expect(calls[2].args.args):to_equal({"session","enroll",url,"/tmp/device.kui-invite"})
  test.expect(calls[3].args.args):to_equal({"session","approve",url,"0123456789ab"})
  test.expect(test.model().approval):to_be(nil)
end)

test.it("Internet visits wait for a user gesture and never enroll", function()
  test.mock_process { op = "spawn", response = { code = 0 } }
  test.start()
  test.eval([[
    kui.name = "Kui"
    kui.args = { "--document-sessions" }
    model.invitation = "/tmp/previous.kui-invite"
    update({kind="documents",open={paths={"kui://shop.example:443#wss="..string.rep("a",64)}}})
    assert(model.invitation == nil)
  ]])
  test.frames(3)
  test.expect(#test.calls("process")):to_be(0)
  test.click("Browse as guest")
  test.frames(8)
  test.expect(test.calls("process")[1].args.args):to_equal({"connect", "kui://shop.example:443#wss="..string.rep("a",64)})
end)

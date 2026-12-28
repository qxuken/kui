// Optional SDL3 regression, run from the repo root after cargo build -p kui-ffi:
// SDL_VIDEO_DRIVER=dummy odin run packages/odin/tests/sdl3.odin -file -out:/tmp/kui-sdl3 -extra-linker-flags:"-L$PWD/target/debug -Wl,-rpath,$PWD/target/debug $(pkg-config --libs-only-L --libs-only-other sdl3)"
package main
import "core:fmt"
import kui "../kui"
import adapter "../kui/sdl3"
import sdl "vendor:sdl3"

frame :: proc(ui: ^kui.Ui) -> (field, sink: u64) {
	kui.frame_begin(ui, 320, 160, 1)
	field = kui.text_input(ui, "field", "")
	sink = kui.open(ui, {key = "sink", focusable = true, on_key = kui.NO_TAG, label = "sink"})
	kui.close(ui)
	kui.frame_finish(ui)
	return
}

main :: proc() {
	assert(sdl.SetHint(sdl.HINT_IME_IMPLEMENTED_UI, "composition"))
	assert(sdl.Init(sdl.INIT_VIDEO))
	defer sdl.Quit()
	window := sdl.CreateWindow("ime", 640, 320, {.HIDDEN})
	assert(window != nil)
	defer sdl.DestroyWindow(window)
	ui := kui.new_ui()
	assert(ui != nil)
	defer kui.free_ui(ui)
	input := adapter.State{ui = ui, window = sdl.GetWindowID(window), coord_scale = 2}
	field, sink := frame(ui)
	kui.focus(ui, sink)
	frame(ui)
	ev: sdl.Event
	ev.type = .TEXT_EDITING
	ev.edit.text = "a🌍日本"
	ev.edit.start = 2
	ev.edit.length = 1
	ev.edit.windowID = input.window + 1
	assert(!adapter.on_event(&input, &ev))
	ev.edit.windowID = input.window
	assert(adapter.on_event(&input, &ev))
	text: sdl.Event
	text.type = .TEXT_INPUT
	text.text.text = "日"
	text.text.windowID = input.window
	assert(adapter.on_event(&input, &text))
	n, c := 0, 0
	for e in kui.poll_event(ui) {
		switch e.event {
		case "preedit":
			pre, ok := kui.message(e, kui.With_Preedit)
			assert(ok && pre.preedit.text == "a🌍日本")
			cursor, got := pre.preedit.cursor.([2]int)
			assert(got && cursor == [2]int{5, 8})
			n += 1
		case "text":
			data, ok := kui.message(e, kui.With_Text)
			assert(ok && data.text.text == "日")
			c += 1
		}
	}
	assert(n == 1 && c == 1)

	// Cocoa and Windows can send the empty preview before the commit.
	clear := ev
	clear.edit.text = ""
	assert(adapter.on_event(&input, &ev))
	assert(adapter.on_event(&input, &clear))
	assert(adapter.on_event(&input, &text))
	c = 0
	for e in kui.poll_event(ui) {
		if e.event == "text" do c += 1
	}
	assert(c == 1)

	kui.focus(ui, field)
	frame(ui)
	assert(adapter.on_event(&input, &ev))
	frame(ui)
	anchor, ok := kui.ime_rect(ui)
	assert(ok && adapter.set_text_input_area(&input, window))
	area: sdl.Rect
	cursor: i32
	assert(sdl.GetTextInputArea(window, &area, &cursor))
	assert(area.w > 0 && area.h == i32(anchor.h * 2) && cursor == 0)
	assert(area.x == i32(anchor.x * 2) && area.y == i32(anchor.y * 2))
	blur: sdl.Event
	blur.type = .WINDOW_FOCUS_LOST
	blur.window.windowID = input.window
	assert(adapter.on_event(&input, &blur))
	frame(ui)
	assert(kui.edit_text(ui, field) == "")
	caret, focused := kui.ime_rect(ui)
	assert(focused && caret.x < anchor.x)
	ev.edit.text = "に"
	assert(adapter.on_event(&input, &ev))
	assert(adapter.on_event(&input, &text))
	frame(ui)
	assert(kui.edit_text(ui, field) == "日")
	kui.focus(ui, sink)
	frame(ui)
	assert(adapter.set_text_input_area(&input, window))
	assert(sdl.GetTextInputArea(window, &area, &cursor))
	assert(area.w == 0 && area.h == 0)
	fmt.println("SDL3 preedit, UTF-8 cursor, single commit, cancel and candidate area passed")
}

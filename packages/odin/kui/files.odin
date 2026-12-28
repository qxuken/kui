package kui

import c "c"

// One owner thread per run. With the runner's waker, drain files_poll
// until id == 0 on each frame. Without one, poll in your own loop.
Files :: c.Files

files_new :: proc(wake: Waker = {}) -> ^Files {
	return c.files_new(wake.raw)
}

// Pass a struct with op, path and optional after (an earlier ID).
// read accepts max_bytes, write takes a byte channel and accepts
// create_dirs, rename requires to. Inputs can be released on return.
// On rejection id is zero and the caller owns err (code and message).
files_start :: proc(files: ^Files, request: any, data: ^c.Channel = nil) -> (id: u64, err: Value) {
	v := to_value(request)
	defer c.value_free(v)
	e: [^]c.Value
	id = c.files_start(files, v, data, &e)
	return id, Value((^c.Value)(e))
}

// The caller owns result (ok, error fields or stat metadata) and data
// (read bytes or a list table). Release with value_free and channel_free.
files_poll :: proc(files: ^Files) -> (id: u64, result: Value, data: ^c.Channel) {
	v: [^]c.Value
	ch: [^]c.Channel
	id = c.files_poll(files, &v, &ch)
	return id, Value((^c.Value)(v)), (^c.Channel)(ch)
}

files_cancel :: proc(files: ^Files, id: u64) -> bool {
	return c.files_cancel(files, id)
}

files_progress :: proc(files: ^Files, id: u64) -> (done, total: u64, ok: bool) {
	ok = c.files_progress(files, id, &done, &total)
	return
}

// Stops acceptance. A timeout cancels outstanding work and returns false.
// Continue polling for final results or discard them with files_free.
files_shutdown :: proc(files: ^Files, ms: u32 = 5000) -> bool {
	return c.files_shutdown(files, ms)
}

files_free :: proc(files: ^Files) {
	c.files_free(files)
}

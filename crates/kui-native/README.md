# kui-native

The native Kui runner puts a winit window and a GPU renderer around
kui-core. Applications implement the `App` trait.

kui is a Rust UI library whose view is a plain data tree rebuilt every
frame. kui-native is the crate most apps depend on. It re-exports all of
kui-core (the model, the layout, the widgets) and
adds the `App` trait, the `app(...)` launcher builder, multiple windows, the
clipboard, file dialogs, audio, AccessKit and a headless `testing` driver
that runs under plain `cargo test`.

## Install

```bash
cargo add kui-native
```

The default features enable `gui`, `dx11`, `audio`, `accesskit`, `derive`
(`#[derive(Message)]`) and `dialogs`. An app can use `--no-default-features`
with `gui` to choose the runner and enable those integrations individually.
Hosts with their own renderer and loop can use `kui_native::system::new_core`
with default features disabled. `image-codecs` enables the image encoders
and decoders independently of the runner.

Windows uses Direct3D 11 by default for standalone and pumped apps,
captures and recordings. Device creation or rendering failures move the
window session to wgpu. Set `KUI_NATIVE_DX11=0` to start on wgpu in the same
build, or use `--no-default-features --features gui` to omit D3D11.
Explicit wgpu backend and validation settings also select wgpu. The
`dx11` dependency is Windows-only. Other platforms keep their renderers.
By default, a single animating DX11 window can temporarily allow two
outstanding presents for heavy frames. Call `.frame_latency(1)` on
the launcher or set `KUI_FRAME_LATENCY=1` to keep the queue at one.

`system::new_core` prepares the desktop font catalog and installs the native
font, SVG, and recording adapters. `system::new_session` does the same for
windows that share a session. For a fixed font set, use `Session::with_fonts`
and supply the platform convention explicitly. Enable `tracing` for live
span forwarding to a native subscriber.

The native catalog discovers and validates font metadata at startup and
prepares a default face. A process-wide worker prepares immutable font
snapshots on demand. Requested fonts take priority over queued serif and
monospace warmups. Registering a family waits for its selected face, and
automatic fallback waits for the files it needs before returning text
metrics. Prepared snapshots are shared across sessions. An unchanged
rescan reuses both prepared snapshots and queued work.

On Linux, install `pkg-config` and the development packages for ALSA,
Hunspell, Fontconfig and FreeType. On Debian and Ubuntu these are
`libasound2-dev`, `libhunspell-dev`, `libfontconfig-dev` and `libfreetype-dev`.

Linux apps using the default accessibility features from crates.io
should also apply the [AccessKit patch](https://github.com/qxuken/kui/blob/main/third_party/accesskit/README.md#using-kui-from-cratesio)
in their workspace root to use zbus 6.12 or later.

A window loads `libxkbcommon`, the X11 or Wayland
client libraries and Vulkan or EGL at run time. macOS and Windows need only
a Rust toolchain.

## Background file jobs

Keep one `kui_native::system::io::FileService` per run. Submit a request
from an event handler, then post its result back to your app and wake the
loop from the completion closure. Both completion and optional progress
hooks run on a worker. Use `submit_with_id` for a shared inbox. Its
completion receives the job ID even if the worker finishes before
the submitter receives the ticket.

```rust
use kui_native::system::io::{Error, FileService, Job, Options, Output, Request};
use kui_native::channel::Channel;

fn save(files: &FileService, csv: Channel,
        post: impl FnOnce(Result<Output, Error>) + Send + 'static) -> Result<Job, Error> {
    files.submit(Request::Write {
        path: "table.csv".into(), data: csv, create_dirs: false,
    }, Options::default(), post)
}
```

`Job::progress` reports bytes copied and expected for a save. A successful
`Job::cancel` prevents publication. The original stays in place until the
temporary file is synced and renamed. Call `files.shutdown(budget)` at exit
to drain the pool. Dropping the service requests immediate cancellation.
See the [file service contract](../../docs/adr/drafts/the-cores-io-asks.md#contract-for-hosts)
for reads, listings, metadata, path conflicts and dependency ordering.

## Example

```rust
use kui_native::widgets;
use kui_native::{App, Message, NodeSpec, TextStyle, Ui, UiEvent};

#[derive(Message, Clone, Debug, PartialEq)]
enum Msg {
    Inc,
    Dec,
}

#[derive(Default)]
struct Counter {
    count: i64,
}

impl App for Counter {
    // Called once per frame; everything on screen is declared here.
    fn view(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        ui.with(NodeSpec::column().fill().center().gap(16.0).bg(t.bg), |ui| {
            ui.text(&self.count.to_string(), TextStyle::new(56.0).color(t.fg));
            ui.with(NodeSpec::row().gap(8.0), |ui| {
                widgets::button(ui, "-1", Msg::Dec);
                widgets::button(ui, "+1", Msg::Inc);
            });
        });
    }

    // Each event the frame produced, after the frame.
    fn on_event(&mut self, ev: UiEvent) {
        match ev.message::<Msg>() {
            Some(Msg::Inc) => self.count += 1,
            Some(Msg::Dec) => self.count -= 1,
            None => {}
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    kui_native::app("Counter").size(360.0, 240.0).run(Counter::default())
}
```

## Frame pacing on macOS

During continuous animation a worker requests the next Metal drawable
while the display link paces redraws. The runner waits for both before
building a view, so input cannot reach controls in a view still waiting
for its drawable. Idle windows use two drawable buffers. Set
`KUI_ACQUIRE_THREAD=0` to disable the worker.

## Where it fits

| Crate | What it is |
| --- | --- |
| [kui-native](https://crates.io/crates/kui-native) | This crate: the windowed runner most apps use |
| [kui-core](https://crates.io/crates/kui-core) | The model, layout, widgets and events, no window |
| [kui-wgpu](https://crates.io/crates/kui-wgpu) | The GPU renderer |
| [kui-derive](https://crates.io/crates/kui-derive) | `#[derive(Message)]` |
| [kui-lua](https://crates.io/crates/kui-lua), [kui-ffi](https://crates.io/crates/kui-ffi) | Lua and C bindings; kui-node is the Node.js binding, on npm |

## Documentation

- API: <https://docs.rs/kui-native>
- The book, a tutorial from a window to a tested app: <https://kui-book.qxuken.dev>
- Repository and examples: <https://github.com/qxuken/kui>

## License

MIT

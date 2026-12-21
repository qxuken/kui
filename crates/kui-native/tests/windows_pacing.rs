//! A real DXGI swapchain, with the runner owning the event loop. A pumped
//! window never moves the wait ahead of the next frame.
#[cfg(windows)]
fn main() {
    use kui_native::{App, Color, Core, NodeSpec, Size, Ui, WindowCommand, WindowId};

    // A successful window alone cannot distinguish DX11 from a silent
    // fallback. Run a separate event loop and require evidence of both
    // the original device and its replacement.
    #[cfg(feature = "dx11")]
    if std::env::var_os("KUI_REQUIRE_GPU").is_some()
        && std::env::var_os("KUI_LOSE_DEVICE").is_none()
        && std::env::var_os("KUI_NATIVE_DX11").is_none()
        && std::env::var_os("KUI_FRAME_PACING").is_none()
        && !std::env::vars_os().any(|(key, _)| key.to_string_lossy().starts_with("WGPU_"))
    {
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .env("KUI_LOSE_DEVICE", "0")
            .env("KUI_FRAME_LATENCY", "1")
            .arg("--test-recovery")
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&child.stderr);
        assert!(child.status.success(), "{log}");
        assert!(log.contains("simulating D3D11 device loss"), "{log}");
        assert!(log.contains("device reopened"), "{log}");
    }

    #[derive(Default)]
    struct Probe {
        frames: usize,
        resized: bool,
        recovery: bool,
    }

    impl App for Probe {
        fn before_frame(&mut self, core: &mut Core) {
            if self.recovery && self.frames == 1 {
                let capture = kui_native::capture(core).unwrap();
                assert!(
                    capture
                        .rgba
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|p| p[0] > 200 && p[1] > 200 && p[2] > 200),
                    "lost text while replaying the first frame"
                );
            }
            if self.frames >= 16
                && let Some(sample) = core.stats.last()
            {
                // A discarded pre-acquired texture loses the DXGI signal.
                // Every following acquire then hits the one-second timeout.
                assert!(sample.wait_ms < 900.0, "lost frame signal: {sample:?}");
            }
            #[cfg(feature = "dx11")]
            if (23..=25).contains(&self.frames) {
                assert!(kui_dx11::Renderer::supports(core.drawn().0));
                assert_eq!(
                    core.drawn()
                        .0
                        .quads
                        .iter()
                        .any(|q| q.kind == kui_native::display::QuadKind::Backdrop),
                    self.frames == 24
                );
            }
        }

        fn view(&mut self, ui: &mut Ui<'_>) {
            self.frames += 1;
            // Blur for one frame after the resize, then resume ordinary draws.
            ui.with(NodeSpec::column().fill().bg(Color::hex(0x202020ff)), |ui| {
                if self.recovery {
                    ui.text(
                        "Recover the glyph atlas",
                        kui_native::TextStyle::new(18.).color(Color::hex(0xffffffff)),
                    );
                }
                if cfg!(feature = "dx11") && self.frames == 24 {
                    ui.leaf(NodeSpec::row().size(90., 60.).backdrop_blur(5.));
                }
            });
            if self.frames == 16 {
                ui.set_window_size(WindowId::MAIN, Size::new(400.0, 240.0));
            }
            if self.frames > 16 && ui.viewport().w > 360.0 {
                self.resized = true;
            }
            if self.frames == 32 {
                assert!(self.resized, "the runner must draw at the new size");
                ui.window_command(WindowCommand::Close(WindowId::MAIN));
            } else {
                ui.request_frame();
            }
        }
    }

    kui_native::app("kui animation resize probe")
        .size(320.0, 240.0)
        .run(Probe {
            recovery: std::env::args_os().any(|arg| arg == "--test-recovery"),
            ..Default::default()
        })
        .unwrap();
}

#[cfg(not(windows))]
fn main() {}

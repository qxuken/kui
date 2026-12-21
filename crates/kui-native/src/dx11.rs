//! A session owns one D3D11 device and one swapchain per live HWND.
mod locality;

use super::{Pane, WindowId};
use kui_wgpu::{RenderReport, wgpu};
use std::{collections::HashMap, sync::Arc};
use winit::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};

pub(super) fn enabled() -> bool {
    !std::env::var("KUI_NATIVE_DX11").is_ok_and(|s| s.trim() == "0")
        && [
            "WGPU_BACKEND",
            "WGPU_DX12_PRESENTATION_SYSTEM",
            "WGPU_VALIDATION",
            "WGPU_GPU_BASED_VALIDATION",
            "WGPU_VALIDATION_INDIRECT_CALL",
            "WGPU_DX12_USE_FRAME_LATENCY_WAITABLE_OBJECT",
        ]
        .iter()
        .all(|v| std::env::var_os(v).is_none())
}

struct Attached {
    chain: kui_dx11::Surface,
    // Retain the HWND until the swapchain has been released.
    _window: Arc<Window>,
    pacing: SlotPacing,
    history: AnimationHistory,
}

pub(super) struct Native {
    windows: HashMap<WindowId, Attached>,
    renderer: kui_dx11::Renderer,
    latency: Option<u32>,
    pace: bool,
}

#[derive(Default)]
struct SlotPacing {
    next: u64,
    budget_ms: f32,
    misses: u8,
}

impl SlotPacing {
    // With a cross-adapter copy, an early slot wait plus the input delay
    // can lock a light animation to every other refresh. Only change clocks
    // after consecutive misses. Keep the new clock for this animation so
    // successful frames don't immediately switch us back.
    fn defer_wait(&mut self, stats: &kui_core::FrameStats, budget_ms: f32) -> bool {
        const LIMIT: u8 = 3;
        if self.next != stats.total || self.budget_ms != budget_ms {
            self.misses = 0;
        } else if self.misses < LIMIT {
            if stats.last().is_some_and(|f| f.wait_ms > 1.5 * budget_ms) {
                self.misses += 1;
            } else {
                self.misses = 0;
            }
        }
        self.next = stats.total.wrapping_add(1);
        self.budget_ms = budget_ms;
        self.misses == LIMIT
    }
}

impl Native {
    pub(super) fn new(renderer: kui_dx11::Renderer, latency: Option<u32>) -> Box<Self> {
        Box::new(Self {
            renderer,
            latency,
            pace: latency.unwrap_or(kui_wgpu::DEFAULT_FRAME_LATENCY) == 1
                && !std::env::var("KUI_FRAME_PACING").is_ok_and(|s| s.trim() == "0"),
            windows: HashMap::new(),
        })
    }
    pub(super) fn attach(&mut self, id: WindowId, window: &Arc<Window>, alpha: bool) -> bool {
        let Ok(handle) = window.window_handle() else {
            return false;
        };
        let RawWindowHandle::Win32(raw) = handle.as_raw() else {
            return false;
        };
        let hwnd = windows::Win32::Foundation::HWND(raw.hwnd.get() as _);
        let size = window.inner_size();
        // SAFETY: the Arc in the entry outlives the associated swapchain.
        match unsafe {
            self.renderer.surface_with_options(
                hwnd,
                size.width,
                size.height,
                alpha,
                self.latency.unwrap_or(kui_wgpu::DEFAULT_FRAME_LATENCY),
            )
        } {
            Ok(surface) => {
                self.windows.insert(
                    id,
                    Attached {
                        chain: surface,
                        _window: window.clone(),
                        pacing: SlotPacing::default(),
                        history: AnimationHistory::default(),
                    },
                );
                true
            }
            Err(e) => {
                eprintln!("kui: cannot create D3D11 swapchain, using wgpu: {e}");
                false
            }
        }
    }
    pub(super) fn detach(&mut self, id: WindowId) {
        self.windows.remove(&id);
    }
    pub(super) fn retire_removed(&mut self, pane: &Pane) {
        self.renderer.retire_removed(pane.core.drawn().0);
    }

    pub(super) fn animation(&mut self, pane: &Pane, eligible: bool) -> Animation {
        let Some(window) = self.windows.get_mut(&pane.id) else {
            return Animation::Normal;
        };
        if !self.pace || !eligible || !pane.animates_now() {
            window.history = AnimationHistory::default();
            window.pacing = SlotPacing::default();
            return Animation::Normal;
        }
        window.history.choose(
            &pane.core.stats,
            pane.core.env.frame_budget_ms(),
            window.chain.animation_overlap(),
            self.latency,
        )
    }

    pub(super) fn present(
        &mut self,
        pane: &mut Pane,
        clear: wgpu::Color,
        animation: Animation,
    ) -> windows::core::Result<RenderReport> {
        let Attached { chain, pacing, .. } = self
            .windows
            .get_mut(&pane.id)
            .expect("attached before first draw");
        let enable = animation == Animation::Overlap && pane.animates_now();
        if enable != chain.animation_overlap() {
            match chain.set_animation_overlap(enable) {
                Ok(()) => {
                    *pacing = SlotPacing::default();
                }
                // An HWND fallback can still use the ordinary slot wait.
                Err(_) if enable => {}
                Err(e) => return Err(e),
            }
        }
        if let Some(g) = pane.ground.as_mut() {
            let (upload, uv) = g.updates(&pane.window);
            if let Some(w) = upload {
                chain.set_ground(&w.rgba, w.width, w.height)?;
            }
            if let Some(uv) = uv {
                chain.set_ground_uv(uv);
            }
        }
        let (dl, atlas) = pane.core.output();
        let start = std::time::Instant::now();
        chain.wait()?;
        let vsync_wait_ms = start.elapsed().as_secs_f32() * 1e3;
        chain.present(
            &mut self.renderer,
            dl,
            atlas,
            [
                clear.r as f32,
                clear.g as f32,
                clear.b as f32,
                clear.a as f32,
            ],
        )?;
        Ok(RenderReport { vsync_wait_ms })
    }
    pub(super) fn wait(&mut self, pane: &Pane, animation: Animation) {
        if !self.pace {
            return;
        }
        let id = pane.id;
        if let Some(Attached { chain, pacing, .. }) = self.windows.get_mut(&id) {
            let budget = pane.core.env.frame_budget_ms();
            if chain.animation_overlap()
                || animation == Animation::Display
                || pacing.defer_wait(&pane.core.stats, budget)
            {
                // Leave the slot acquisition in present, after input and layout.
                if chain.wait_for_refresh(&self.renderer).is_ok() {
                    return;
                }
                let _ = chain.set_animation_overlap(false);
                *pacing = SlotPacing::default();
            }
            // The present path retries a failed early wait and can fall back.
            let start = std::time::Instant::now();
            if chain.wait().is_ok() && start.elapsed().as_secs_f32() * 1000.0 > budget * 0.1 {
                let delay = super::pacer::input_delay_ms(&pane.core.stats, budget);
                if delay > 0.0 {
                    std::thread::sleep(std::time::Duration::from_secs_f32(delay / 1000.0));
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Animation {
    #[default]
    Normal,
    // Sample input after a display tick and post-submit work.
    Display,
    // Also allow the next build to overlap a pending cross-adapter copy.
    Overlap,
}

impl Animation {
    pub(super) fn prefer_local_cache(self) -> Option<locality::Frame> {
        (self != Self::Normal)
            .then(locality::Frame::enter)
            .flatten()
    }
}

const RECENT: usize = 8;

// Public stats include other refresh rates, idle and multi-window draws.
// Only compare a continuous run of eligible frames at the current rate.
#[derive(Default)]
struct AnimationHistory {
    next: u64,
    budget_ms: f32,
    frames: usize,
}

impl AnimationHistory {
    fn choose(
        &mut self,
        stats: &kui_core::FrameStats,
        budget: f32,
        overlap: bool,
        latency: Option<u32>,
    ) -> Animation {
        if self.next != stats.total || self.budget_ms != budget {
            self.frames = 0;
        }
        self.next = stats.total.wrapping_add(1);
        self.budget_ms = budget;
        if self.frames < RECENT {
            self.frames += 1;
            return Animation::Normal;
        }
        match schedule(stats, budget, overlap) {
            // An explicit cap still permits sampling on a display tick.
            Animation::Overlap if latency.is_some() => Animation::Display,
            mode => mode,
        }
    }
}

// A heavy build and post-submit maintenance have different deadlines.
// Both benefit from a display clock. Only the build needs a second slot.
fn schedule(stats: &kui_core::FrameStats, budget: f32, overlap: bool) -> Animation {
    if stats.len() < RECENT || !budget.is_finite() || budget <= 0. {
        return Animation::Normal;
    }
    let last = stats.last().unwrap();
    let build = |f: &kui_core::FrameSample| f.view_ms + f.layout_ms;
    if build(&last) + last.maintenance_ms < budget / 8. {
        return Animation::Normal;
    }
    let recent = || stats.iter().skip(stats.len() - RECENT);
    if build(&last) >= budget / 3. && recent().filter(|f| build(f) >= budget * 0.5).count() >= 6 {
        return Animation::Overlap;
    }
    if last.maintenance_ms >= budget / 5.
        && recent().filter(|f| f.maintenance_ms >= budget / 5.).count() >= 6
    {
        return Animation::Display;
    }
    // Even a smaller build can serialize with a cross-adapter copy.
    // Require a measured missed slot first, then remember it only while
    // the sustained build cost remains. Never promote light scrolling.
    if build(&last) >= budget / 8.
        && (overlap || recent().any(|f| f.wait_ms > budget * 1.5))
        && recent().filter(|f| build(f) >= budget / 8.).count() >= 6
    {
        return Animation::Overlap;
    }
    Animation::Normal
}

#[cfg(test)]
mod tests {
    use super::{Animation, AnimationHistory, SlotPacing, schedule};
    use kui_core::{FrameSample, FrameStats};

    #[test]
    fn changing_refresh_or_skipping_frames_requires_fresh_evidence() {
        let mut history = AnimationHistory::default();
        let mut stats = FrameStats::default();
        for _ in 0..8 {
            history.choose(&stats, 16., false, None);
            stats.push(FrameSample {
                view_ms: 0.7,
                wait_ms: 14.,
                ..Default::default()
            });
        }
        for _ in 0..8 {
            assert_eq!(history.choose(&stats, 4., true, None), Animation::Normal);
            stats.push(FrameSample {
                view_ms: 2.4,
                ..Default::default()
            });
        }
        assert_eq!(history.choose(&stats, 4., false, None), Animation::Overlap);
        stats.push(FrameSample {
            view_ms: 2.4,
            ..Default::default()
        });
        assert_eq!(
            history.choose(&stats, 4., true, Some(1)),
            Animation::Display
        );
        for _ in 0..2 {
            stats.push(FrameSample {
                view_ms: 2.4,
                ..Default::default()
            });
        }
        assert_eq!(history.choose(&stats, 4., true, None), Animation::Normal);
    }

    #[test]
    fn overlap_requires_sustained_build_work_and_stops_when_it_drops() {
        let mut stats = FrameStats::default();
        let heavy = FrameSample {
            view_ms: 1.,
            layout_ms: 1.4,
            ..Default::default()
        };
        let text = FrameSample {
            view_ms: 0.2,
            layout_ms: 0.4,
            maintenance_ms: 3.,
            ..Default::default()
        };
        for _ in 0..8 {
            stats.push(text);
        }
        assert_eq!(schedule(&stats, 4., false), Animation::Display);
        stats.push(heavy);
        assert_eq!(schedule(&stats, 4., false), Animation::Normal);
        for _ in 0..7 {
            stats.push(heavy);
        }
        assert_eq!(schedule(&stats, 4., false), Animation::Overlap);
        assert_eq!(schedule(&stats, 8., false), Animation::Normal);
        stats.push(text);
        assert_eq!(schedule(&stats, 4., false), Animation::Normal);
    }

    #[test]
    fn smaller_build_needs_a_missed_slot_and_returns_to_light_scrolling() {
        let mut stats = FrameStats::default();
        let medium = FrameSample {
            layout_ms: 0.7,
            ..Default::default()
        };
        for _ in 0..8 {
            stats.push(medium);
        }
        assert_eq!(schedule(&stats, 4., false), Animation::Normal);
        stats.push(FrameSample {
            wait_ms: 7.,
            ..medium
        });
        assert_eq!(schedule(&stats, 4., false), Animation::Overlap);
        for _ in 0..8 {
            stats.push(medium);
        }
        assert_eq!(schedule(&stats, 4., true), Animation::Overlap);
        stats.push(FrameSample {
            view_ms: 0.15,
            wait_ms: 7.,
            ..Default::default()
        });
        assert_eq!(schedule(&stats, 4., true), Animation::Normal);
    }

    #[test]
    fn sustained_slot_misses_change_only_the_current_animation() {
        let mut pacing = SlotPacing::default();
        let mut stats = FrameStats::default();
        let frame = |wait_ms| FrameSample {
            view_ms: 0.4,
            wait_ms,
            ..Default::default()
        };
        let budget = 1000. / 240.;
        // A single miss, then a run of light frames at half refresh.
        for wait in [3.6, 7.6, 3.7, 7.5, 7.9] {
            stats.push(frame(wait));
            assert!(!pacing.defer_wait(&stats, budget));
        }
        stats.push(frame(7.8));
        assert!(pacing.defer_wait(&stats, budget));
        // Success must not switch back every few frames.
        for _ in 0..16 {
            stats.push(frame(3.6));
            assert!(pacing.defer_wait(&stats, budget));
        }
        stats.push(frame(3.5));
        assert!(!pacing.defer_wait(&stats, 1000. / 120.));
        for _ in 0..5 {
            stats.push(frame(7.6));
            assert!(!pacing.defer_wait(&stats, 1000. / 120.));
        }
        for _ in 0..4 {
            stats.push(frame(7.6));
            pacing.defer_wait(&stats, budget);
        }
        // A non-animating frame didn't call the early-wait hook.
        stats.push(frame(0.));
        stats.push(frame(0.));
        assert!(!pacing.defer_wait(&stats, budget));
    }
}

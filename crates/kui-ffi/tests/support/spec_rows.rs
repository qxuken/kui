//! Matched C frames for the rows bench and allocation tests. Only the
//! declaration changes. The image, labels and two stops live across frames.
use super::ks;
use kui_ffi::*;
use std::ffi::c_void;

#[derive(Clone, Copy)]
pub enum Shape {
    Box,
    Image,
}

pub const ROWS: usize = 1000;

pub struct Rows {
    ctx: *mut KuiCtx,
    image: u64,
    shape: Shape,
    keyframes: bool,
    labels: Vec<String>,
    stops: [KuiKeyframe; 2],
}

impl Rows {
    pub fn new(shape: Shape, keyframes: bool) -> Self {
        let ctx = kui_ctx_new();
        let image = kui_image_add(ctx, 1, 1, [255; 4].as_ptr());
        assert_ne!(image, 0);
        let stops = [0.8, 1.0].map(|opacity| {
            let mut stop: KuiKeyframe = unsafe { std::mem::zeroed() };
            stop.set = KUI_KF_OPACITY;
            stop.opacity = opacity;
            stop
        });
        Self {
            ctx,
            image,
            shape,
            keyframes,
            labels: (0..ROWS).map(|i| format!("Row {i}")).collect(),
            stops,
        }
    }

    pub fn begin(&self) {
        kui_frame_begin(self.ctx, 1280., 1200., 1.);
        let mut root: KuiSpec = unsafe { std::mem::zeroed() };
        root.width = KuiSizing { tag: 1, value: 1. };
        root.height = root.width;
        kui_root(self.ctx, &root);
    }

    pub fn build(&self, memo: bool) -> i32 {
        extern "C" fn body(data: *mut c_void, ctx: *mut KuiCtx) {
            // SAFETY: Called synchronously by build, with a shared Rows.
            let rows = unsafe { &*data.cast::<Rows>() };
            let mut spec: KuiSpec = unsafe { std::mem::zeroed() };
            spec.width = KuiSizing { tag: 2, value: 20. };
            spec.height = KuiSizing { tag: 2, value: 1. };
            spec.bg = 0x20202aff;
            spec.hover_bg = 0x30303cff;
            spec.enter.set = KUI_ENTER_OPACITY;
            spec.enter.opacity = 0.8;
            if rows.keyframes {
                spec.keyframes = rows.stops.as_ptr();
                spec.keyframes_len = rows.stops.len();
                spec.scale = 0.95;
            }
            for label in &rows.labels {
                spec.label = ks(label);
                match rows.shape {
                    Shape::Box => {
                        kui_open(ctx, &spec, std::ptr::null_mut());
                        kui_close(ctx);
                    }
                    Shape::Image => kui_image(ctx, rows.image, &spec),
                }
            }
        }
        let user = std::ptr::from_ref(self).cast_mut().cast();
        if memo {
            kui_memo(self.ctx, ks("icons"), std::ptr::null(), body, user)
        } else {
            body(user, self.ctx);
            1
        }
    }

    pub fn finish(&self) {
        kui_frame_finish(self.ctx);
    }

    pub fn warm(&self, memo: bool) {
        for frame in 0..4 {
            self.begin();
            assert_eq!(self.build(memo), i32::from(!memo || frame == 0));
            self.finish();
        }
        let mut draw = KuiDrawData::default();
        kui_draw_data(self.ctx, &mut draw);
        assert!(draw.quad_count >= ROWS);
    }
}

impl Drop for Rows {
    fn drop(&mut self) {
        kui_ctx_free(self.ctx);
    }
}

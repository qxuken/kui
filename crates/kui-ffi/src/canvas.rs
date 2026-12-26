//! Canvas objects belong to the caller, independent of any temporary
//! callback context. Finished drawings and placed layers retain their inputs.
use super::*;
use kui_core::{ImageId, Recorder, SpriteBuffer, VertexShader};
use std::{ptr, sync::Arc};

pub struct KuiDrawing(Option<Recorder>, Option<kui_core::Drawing>);
pub struct KuiSpriteBuffer(Arc<SpriteBuffer>);
pub struct KuiVertexShader(VertexShader);

// The caller promises a readable array for the duration of the call.
unsafe fn input<'a, T>(p: *const T, n: usize) -> Option<&'a [T]> {
    if n == 0 {
        Some(&[])
    } else if p.is_null() || n > isize::MAX as usize / size_of::<T>().max(1) {
        None
    } else {
        Some(unsafe { std::slice::from_raw_parts(p, n) })
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn kui_drawing_new() -> *mut KuiDrawing {
    guard(ptr::null_mut(), || {
        Box::into_raw(Box::new(KuiDrawing(Some(Recorder::default()), None)))
    })
}

fn record(drawing: *mut KuiDrawing, f: impl FnOnce(&mut Recorder) -> bool) -> bool {
    guard(false, || {
        let Some(d) = (unsafe { drawing.as_mut() }) else {
            return false;
        };
        let Some(pen) = d.0.as_mut() else {
            return false;
        };
        if !f(pen) {
            d.0 = None;
            return false;
        }
        true
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn kui_draw_rect(
    drawing: *mut KuiDrawing,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rgba: u32,
    radius: f32,
) -> bool {
    record(drawing, |p| {
        p.rounded_rect(Rect::new(x, y, w, h), Color::hex(rgba), radius);
        true
    })
}
#[unsafe(no_mangle)]
pub extern "C" fn kui_draw_segment(
    drawing: *mut KuiDrawing,
    x: f32,
    y: f32,
    u: f32,
    v: f32,
    width: f32,
    rgba: u32,
) -> bool {
    record(drawing, |p| {
        p.segment(Vec2::new(x, y), Vec2::new(u, v), width, Color::hex(rgba));
        true
    })
}
#[unsafe(no_mangle)]
pub extern "C" fn kui_draw_sprite(
    drawing: *mut KuiDrawing,
    image: u64,
    sx: u32,
    sy: u32,
    sw: u32,
    sh: u32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) -> bool {
    record(drawing, |p| {
        p.sprite(
            ImageId::from_ffi(image),
            [sx, sy, sw, sh],
            Rect::new(x, y, w, h),
        );
        true
    })
}
// Both flat sprite entry points accept the same two caller-owned arrays.
unsafe fn sprite_arrays<'a>(
    frames: *const f32,
    frames_len: usize,
    items: *const f32,
    items_len: usize,
) -> Option<(&'a [f32], &'a [f32])> {
    if frames_len > 6 * Recorder::LIMIT || items_len > 3 * Recorder::LIMIT {
        return None;
    }
    let frames = unsafe { input(frames, frames_len) }?;
    let items = unsafe { input(items, items_len) }?;
    Some((frames, items))
}

#[unsafe(no_mangle)]
pub extern "C" fn kui_draw_sprites(
    drawing: *mut KuiDrawing,
    image: u64,
    frames: *const f32,
    frames_len: usize,
    items: *const f32,
    items_len: usize,
) -> bool {
    record(drawing, |p| {
        let Some((frames, items)) =
            (unsafe { sprite_arrays(frames, frames_len, items, items_len) })
        else {
            return false;
        };
        p.sprites_flat(ImageId::from_ffi(image), frames, items);
        true
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn kui_sprite_buffer_new(
    frames: *const f32,
    frames_len: usize,
    items: *const f32,
    items_len: usize,
) -> *mut KuiSpriteBuffer {
    guard(None, || {
        let (frames, items) = unsafe { sprite_arrays(frames, frames_len, items, items_len) }?;
        let buf = SpriteBuffer::from_flat(frames, items).ok()?;
        Some(Box::into_raw(Box::new(KuiSpriteBuffer(Arc::new(buf)))))
    })
    .unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "C" fn kui_vertex_shader_new(wgsl: KuiStr) -> *mut KuiVertexShader {
    kui_vertex_shader_compile(wgsl, ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "C" fn kui_vertex_shader_compile(
    wgsl: KuiStr,
    error: *mut *mut KuiValue,
) -> *mut KuiVertexShader {
    guard(ptr::null_mut(), || {
        let error = unsafe { error.as_mut() };
        match VertexShader::new(&kstr(wgsl)) {
            Ok(s) => {
                if let Some(out) = error {
                    *out = ptr::null_mut();
                }
                Box::into_raw(Box::new(KuiVertexShader(s)))
            }
            Err(message) => {
                if let Some(out) = error {
                    *out = Box::into_raw(Box::new(KuiValue(Value::Str(message))));
                }
                ptr::null_mut()
            }
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn kui_draw_buffer(
    drawing: *mut KuiDrawing,
    image: u64,
    buffer: *const KuiSpriteBuffer,
    shader: *const KuiVertexShader,
    params: *const f32,
    count: usize,
) -> bool {
    record(drawing, |p| {
        let mut values = kui_core::vertex::SpriteParams::default();
        if count > values.len() {
            return false;
        }
        let (Some(buf), Some(params)) =
            (unsafe { buffer.as_ref() }, unsafe { input(params, count) })
        else {
            return false;
        };
        values[..params.len()].copy_from_slice(params);
        let shader = unsafe { shader.as_ref() }
            .map(|s| s.0.clone())
            .unwrap_or_default();
        p.buffer(ImageId::from_ffi(image), buf.0.clone(), shader, values);
        true
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn kui_drawing_finish(drawing: *mut KuiDrawing) -> bool {
    guard(false, || {
        let Some(d) = (unsafe { drawing.as_mut() }) else {
            return false;
        };
        let Some(pen) = d.0.take() else { return false };
        d.1 = pen.finish().ok();
        d.1.is_some()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn kui_canvas(
    ptr: *mut KuiCtx,
    key: KuiStr,
    layers: *mut *mut KuiDrawing,
    count: usize,
    spec: *const KuiSpec,
) -> bool {
    kui_canvas_with(ptr, key, layers, count, spec, NONE, NONE, NONE, NONE)
}

#[unsafe(no_mangle)]
pub extern "C" fn kui_canvas_with(
    ptr: *mut KuiCtx,
    key: KuiStr,
    layers: *mut *mut KuiDrawing,
    count: usize,
    spec: *const KuiSpec,
    on_click: *mut KuiValue,
    on_drag: *mut KuiValue,
    on_key: *mut KuiValue,
    on_hover: *mut KuiValue,
) -> bool {
    guard(false, || {
        let Some(s) = (unsafe { spec.as_ref() }) else {
            for message in [on_click, on_drag, on_key, on_hover] {
                drop(take_msg(message));
            }
            return false;
        };
        // Consume handlers even on a failed placement, as in kui_open_with.
        let spec = leaf_spec_of(s, on_click, on_drag, on_key, on_hover);
        let (Some(c), Some(layers)) = (unsafe { ctx(ptr) }, unsafe { input(layers, count) }) else {
            return false;
        };
        let Some(drawings) = layers
            .iter()
            .map(|&p| unsafe { p.as_ref() }?.1.clone())
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        let mut ui = kui_core::Ui::wrap(c.core());
        let key = kstr(key);
        if key.is_empty() {
            ui.canvas(&drawings, spec)
        } else {
            ui.canvas_keyed(&key, &drawings, spec)
        }
        true
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn kui_drawing_free(drawing: *mut KuiDrawing) {
    guard((), || {
        if !drawing.is_null() {
            drop(unsafe { Box::from_raw(drawing) })
        }
    })
}
#[unsafe(no_mangle)]
pub extern "C" fn kui_sprite_buffer_free(buffer: *mut KuiSpriteBuffer) {
    guard((), || {
        if !buffer.is_null() {
            drop(unsafe { Box::from_raw(buffer) })
        }
    })
}
#[unsafe(no_mangle)]
pub extern "C" fn kui_vertex_shader_free(shader: *mut KuiVertexShader) {
    guard((), || {
        if !shader.is_null() {
            drop(unsafe { Box::from_raw(shader) })
        }
    })
}

#[test]
fn flat_sprite_inputs_have_the_same_limits_for_both_paths() {
    let frames = [0., 0., 1., 1., 1., 1.];
    let items = [0., 0., 0.];
    for (f, nf, i, ni, valid) in [
        (frames.as_ptr(), 6, items.as_ptr(), 3, true),
        (ptr::null(), 6, items.as_ptr(), 3, false),
        (frames.as_ptr(), 6, ptr::null(), 3, false),
        (frames.as_ptr(), 5, items.as_ptr(), 3, false),
        (frames.as_ptr(), 6, items.as_ptr(), 2, false),
    ] {
        let buffer = kui_sprite_buffer_new(f, nf, i, ni);
        assert_eq!(!buffer.is_null(), valid);
        kui_sprite_buffer_free(buffer);
        let drawing = kui_drawing_new();
        kui_draw_sprites(drawing, 1, f, nf, i, ni);
        assert_eq!(kui_drawing_finish(drawing), valid);
        kui_drawing_free(drawing);
    }
}

#[test]
fn layer_slice_length_is_independent_of_the_drawing_budget() {
    let layers = vec![ptr::null_mut::<KuiDrawing>(); Recorder::LIMIT + 1];
    assert_eq!(
        unsafe { input(layers.as_ptr(), layers.len()) }
            .unwrap()
            .len(),
        layers.len()
    );
    assert!(unsafe { input(layers.as_ptr(), usize::MAX) }.is_none());
}

#[test]
fn checked_vertex_shader_returns_an_owned_guest_diagnostic() {
    let mut error = ptr::null_mut();
    let shader = kui_vertex_shader_compile(KuiStr::from_static("fn vertex(v: Bad) {}"), &mut error);
    assert!(shader.is_null());
    let mut message = KuiStr::from_static("");
    assert!(kui_value_as_str(error, &mut message));
    assert!(kstr(message).contains("wgsl:1:"));
    kui_value_free(error);
    let shader = kui_vertex_shader_compile(
        KuiStr::from_static(
            "fn vertex(v: SpriteVertex, p: array<vec4f, 4>) -> SpriteVertex { return v; }",
        ),
        &mut error,
    );
    assert!(!shader.is_null() && error.is_null());
    kui_vertex_shader_free(shader);
}

//! Drive the same slider along both axes. Use integer tenths for the
//! keyboard oracle so fractional steps cannot accumulate rounding errors.
use kui_core::{
    Value, Vec2,
    slider::{SliderMove, SliderRange, SliderTrack},
    spec::AccessSpec,
};

pub fn run(data: &[u8]) {
    let &[start, step, count, ref ops @ ..] = data else {
        return;
    };
    let min = i32::from(start as i8);
    let step = i32::from(step % 31 + 1);
    let count = i32::from(count) + 1;
    let tick = |n: i32| f64::from(min + step * n) / 10.;
    let range = SliderRange::of(&AccessSpec {
        value_min: Some(tick(0) as f32),
        value_max: Some(tick(count) as f32),
        value_step: Some(step as f32 / 10.),
        ..Default::default()
    })
    .unwrap();
    let horizontal = SliderTrack {
        start: 16.,
        len: 192.,
        vertical: false,
        range,
        tag: Value::Null,
    };
    let vertical = SliderTrack {
        vertical: true,
        ..horizontal.clone()
    };
    let mut n = 0;
    for &op in ops.iter().take(64) {
        let (mv, next) = match op % 8 {
            0 => (SliderMove::Home, 0),
            1 => (SliderMove::End, count),
            2 => (SliderMove::Step(1), n + 1),
            3 => (SliderMove::Step(-1), n - 1),
            4 => (SliderMove::Page(1), n + 10),
            5 => (SliderMove::Page(-1), n - 10),
            _ => {
                let x = f32::from(op);
                let p = Vec2::new(x, 224. - x);
                let v = horizontal.value_at(p);
                // Exactly halfway between ticks either neighbour is valid.
                let pos = (i32::from(op) - 16).clamp(0, 192) * count;
                for value in [v, vertical.value_at(p)] {
                    assert!(
                        value == tick((pos + 96) / 192)
                            || (pos % 192 == 96 && value == tick(pos / 192))
                    );
                }
                n = ((v * 10. - min as f64) / step as f64).round() as i32;
                continue;
            }
        };
        let moved = range.moved(Some(tick(n) as f32), mv);
        n = next.clamp(0, count);
        assert_eq!(moved, tick(n));
    }
}

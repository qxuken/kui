//! Check the virtual list's incremental prefix sums and last-row search
//! against a linear scan after changes to measurements, width and length.
use kui_core::widgets::RowHeights;

pub fn run(data: &[u8]) {
    let [count, seed, ops @ ..] = data else {
        return;
    };
    let seed = f32::from(*seed).max(1.);
    let mut model = vec![None; usize::from(count % 65)];
    let mut heights = RowHeights::new(model.len(), seed);
    let mut width: Option<f32> = None;
    for &[op, index, amount] in ops.as_chunks::<3>().0.iter().take(64) {
        let i = usize::from(index % 65);
        let h = f32::from(amount);
        match op % 8 {
            0 => {
                heights.set_len(i);
                model.resize(i, None);
            }
            1 => {
                heights.clear();
                model.fill(None);
            }
            2 => {
                let w = h / 4.;
                let changed = w > 0. && width.is_none_or(|old| (w - old).abs() >= 0.5);
                assert_eq!(heights.set_width(w), changed);
                if changed {
                    width = Some(w);
                    model.fill(None);
                }
            }
            3 => {} // Query without changing the measurements.
            _ => {
                heights.set(i, h);
                if let Some(row) = model.get_mut(i) {
                    *row = Some(h);
                }
            }
        }
        let n = model.iter().flatten().count();
        let mean = if n == 0 {
            seed
        } else {
            model.iter().flatten().sum::<f32>() / n as f32
        };
        assert_eq!(heights.estimate(), mean);
        assert_eq!(heights.measured(i), model.get(i).copied().flatten());
        // Count unmeasured rows separately so boundaries round only once.
        let (mut sum, mut missing) = (0., 0);
        let mut expected = 0;
        let y = f32::from(index) * h / 4.;
        for (row, measurement) in model.iter().enumerate() {
            let top = sum + missing as f32 * mean;
            if row == i {
                assert_eq!(heights.offset_of(i), top);
            }
            if y > 0. && top <= y {
                expected = row;
            }
            match measurement {
                Some(value) => sum += value,
                None => missing += 1,
            }
        }
        assert_eq!(heights.total(), sum + missing as f32 * mean);
        assert_eq!(heights.row_at(y), expected);
    }
}

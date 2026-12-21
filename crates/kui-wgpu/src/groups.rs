//! GPU targets for opacity groups. Planning is shared with D3D11.
pub(crate) use kui_core::gpu::groups::*;

/// The two textures groups are drawn into, kept while frames draw groups
/// and grown in steps of 256 px, so a group that moves or grows a little
/// does not make one each frame.
#[derive(Default)]
pub(crate) struct Targets {
    tex: [Option<Target>; 2],
}

struct Target {
    view: wgpu::TextureView,
    size: (u32, u32),
}

impl Targets {
    /// Fits each texture to `sizes`: made or grown where it is too small,
    /// dropped where nothing is drawn into it.
    pub fn fit(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        sizes: [(u32, u32); 2],
        max: u32,
    ) {
        for (slot, (w, h)) in self.tex.iter_mut().zip(sizes) {
            if w == 0 || h == 0 {
                *slot = None;
                continue;
            }
            if slot
                .as_ref()
                .is_some_and(|t| t.size.0 >= w && t.size.1 >= h)
            {
                continue;
            }
            let have = slot.as_ref().map_or((0, 0), |t| t.size);
            let step = |n: u32, had: u32| n.max(had).next_multiple_of(256).min(max);
            let size = (step(w, have.0), step(h, have.1));
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("kui.groups"),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            *slot = Some(Target { view, size });
        }
    }

    pub fn view(&self, t: usize) -> Option<&wgpu::TextureView> {
        self.tex[t].as_ref().map(|t| &t.view)
    }

    /// Both dropped: a frame with no group.
    pub fn clear(&mut self) {
        self.tex = [None, None];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kui_core::{Color, Quad, QuadKind, Rect};

    fn q(kind: QuadKind, r: Rect) -> Quad {
        Quad {
            rect: r,
            color: Color::WHITE,
            border_color: Color::TRANSPARENT,
            radius: [0.0; 4],
            border_w: 0.0,
            blur: 0.0,
            kind,
            clip: 0,
            uv: [0; 4],
        }
    }

    #[test]
    fn nested_groups_plan_inner_first_each_drawn_into_the_one_around_it() {
        let outer = Rect::new(10.0, 10.0, 100.0, 50.0);
        let a = Rect::new(12.0, 12.0, 20.0, 10.0);
        let b = Rect::new(40.0, 12.0, 30.0, 10.0);
        let quads = vec![
            q(QuadKind::GroupBegin, outer),
            q(QuadKind::Solid, outer),
            q(QuadKind::GroupBegin, a),
            q(QuadKind::Solid, a),
            q(QuadKind::GroupEnd, a),
            q(QuadKind::GroupBegin, b),
            q(QuadKind::Solid, b),
            q(QuadKind::GroupEnd, b),
            q(QuadKind::GroupEnd, outer),
            q(QuadKind::GroupBegin, a),
            q(QuadKind::GroupEnd, a),
        ];
        let mut plans = Vec::new();
        plan(&quads, &mut plans, &mut Vec::new());
        let got: Vec<(u32, u32, u32, u32)> = plans
            .iter()
            .map(|p| (p.begin, p.end, p.depth, p.parent))
            .collect();
        assert_eq!(
            got,
            vec![
                (2, 4, 1, 2),
                (5, 7, 1, 2),
                (0, 8, 0, FRAME),
                (9, 10, 0, FRAME)
            ]
        );
        let mut order = Order::default();
        order.build(&plans, plans.len() + 1, |p| {
            (p.parent as usize).min(plans.len())
        });
        assert_eq!(order.get(2), &[0, 1]);
        assert_eq!(order.get(plans.len()), &[2, 3]);
        order.build(&plans, 2, |p| p.depth as usize);
        assert_eq!(order.get(0), &[2, 3]);
        assert_eq!(order.get(1), &[0, 1]);
        let sizes = pack(&mut plans, 64, 8192).expect("fits");
        // Depth 1 in texture 1, side by side; depth 0 in texture 0.
        assert_eq!((plans[0].at, plans[1].at), ((0, 0), (20, 0)));
        assert_eq!(sizes[1], (50, 10));
        assert_eq!(plans[2].at, (0, 0));
        assert_eq!(plans[3].at, (0, 50), "the outer is wider than a row");
        assert_eq!(sizes[0], (100, 60));
        assert_eq!(plans[1].offset(), [20.0 - 40.0, 0.0 - 12.0]);
    }

    #[test]
    fn a_texture_past_the_device_s_limit_does_not_pack() {
        let r = Rect::new(0.0, 0.0, 100.0, 100.0);
        let quads: Vec<Quad> = (0..3)
            .flat_map(|_| [q(QuadKind::GroupBegin, r), q(QuadKind::GroupEnd, r)])
            .collect();
        let mut plans = Vec::new();
        plan(&quads, &mut plans, &mut Vec::new());
        assert!(
            pack(&mut plans, 100, 250).is_none(),
            "three rows of 100 in 250"
        );
        assert!(pack(&mut plans, 100, 300).is_some());
    }
}

//! Compare actual Lua view construction, layout, paint and instance packing.
//! No window or GPU. See examples/lua/apps/solar-shift for a windowed run.
use kui_core::{Core, Extension, Instance, OriginId, Size, gpu};
use kui_lua::LuaExtension;
use std::{hint::black_box, time::Instant};

const VIEW: &str = r#"
local t = column { width = 1000, height = 1000, clip = true }
local tick = 0
function view(env)
  tick = (tick + 1) % 6
  START
  for i = 1, COUNT do
    local x, y = ((i-1)%100)*10 + (tick*i)%6, ((i-1)//100)*10
    BODY
  end
  END
end
"#;
const CASES: [(&str, &str); 3] = [
    (
        "fresh nodes",
        "t[i] = column { width=4, height=4, bg=0x4682b4ff, float={dx=x,dy=y} }",
    ),
    (
        "reused nodes",
        r#"if not t[i] then
      t[i] = column { width=4, height=4, bg=0x4682b4ff, float={dx=x,dy=y} }
    else
      t[i].float.dx, t[i].float.dy = x, y
    end"#,
    ),
    ("canvas", "p:rect(x,y,4,4,0x4682b4ff)"),
];

struct Scene {
    core: Core,
    script: LuaExtension,
    packed: Vec<gpu::Instance>,
    samples: Vec<u128>,
}

impl Scene {
    fn new(n: usize, body: &str) -> Self {
        let record = body.contains("p:");
        let source = VIEW
            .replace(
                "START",
                if record {
                    "local layer = drawing(function(p)"
                } else {
                    ""
                },
            )
            .replace(
                "END",
                if record {
                    "end) return canvas {width=1000,height=1000,layers={layer}}"
                } else {
                    "return t"
                },
            )
            .replace("COUNT", &n.to_string())
            .replace("BODY", body);
        let script = LuaExtension::from_source("probe", &source).unwrap();
        Self {
            core: Core::new(),
            script,
            packed: vec![],
            samples: vec![],
        }
    }

    fn frame(&mut self) {
        let mut ui = self.core.frame(Size::new(1000., 1000.), 1.);
        ui.set_origin(OriginId(1));
        self.script.view(&Instance::root(), &mut ui).unwrap();
        ui.finish();
        let list = self.core.output().0;
        self.packed.clear();
        self.packed.extend(
            list.quads
                .iter()
                .map(|q| gpu::instance_of(q, &list.clips, &list.textures)),
        );
        black_box(&self.packed);
    }
}

fn main() {
    for n in [1000, 10000] {
        let mut scenes = CASES.map(|(_, body)| Scene::new(n, body));
        for pass in 0..120 {
            for j in 0..scenes.len() {
                let scene = &mut scenes[(pass + j) % scenes.len()];
                let start = Instant::now();
                scene.frame();
                let us = start.elapsed().as_micros();
                if pass >= 20 {
                    scene.samples.push(us);
                }
                assert!(scene.core.take_warnings().is_empty());
                assert_eq!(scene.packed.len(), n);
            }
            for scene in &scenes[1..] {
                for (a, b) in scenes[0].packed.iter().zip(&scene.packed) {
                    assert_eq!(a, b);
                }
            }
        }
        for ((name, ..), mut scene) in CASES.into_iter().zip(scenes) {
            scene.samples.sort_unstable();
            println!(
                "{n:5} {name:12} p50 {:6} us   p95 {:6} us",
                scene.samples[49], scene.samples[94]
            );
        }
    }
}

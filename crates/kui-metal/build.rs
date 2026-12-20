//! Build-time translation of the same quad shader used by wgpu. No
//! Metal SDK or host GPU is required, including on cross builds.
use naga::back::msl;
use std::fmt::Write;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let mut out = String::from("match (dual, plain) {");
    for dual in [false, true] {
        for plain in [false, true] {
            let shader = translate(dual, plain);
            writeln!(out, "({dual}, {plain}) => {shader:?},").unwrap();
        }
    }
    out.push('}');
    let path = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(path.join("quads_msl.rs"), out).unwrap();
}

// A well-formed WGSL module can still expect attributes omitted by the
// compact descriptor. Check both layouts before emitting Metal source.
fn check_layout(module: &naga::Module, plain: bool) {
    use kui_core::gpu::{INSTANCE_ATTRIBUTES, INSTANCE_STRIDE, Instance};
    let stride = if plain {
        std::mem::offset_of!(Instance, xform)
    } else {
        INSTANCE_STRIDE
    };
    let vertex = module
        .entry_points
        .iter()
        .find(|ep| ep.name == "vs_main")
        .unwrap();
    let input = vertex
        .function
        .arguments
        .iter()
        .find(|arg| arg.binding.is_none())
        .unwrap();
    let naga::TypeInner::Struct { members, .. } = &module.types[input.ty].inner else {
        panic!("expected an instance struct")
    };
    let attributes = INSTANCE_ATTRIBUTES
        .iter()
        .filter(|(_, _, offset)| *offset < stride);
    assert_eq!(
        members.len(),
        attributes.clone().count(),
        "instance attribute count"
    );
    for (member, &(index, count, offset)) in members.iter().zip(attributes) {
        assert!(
            matches!(member.binding, Some(naga::Binding::Location { location, .. }) if location == index)
        );
        let naga::TypeInner::Vector { size, scalar } = module.types[member.ty].inner else {
            panic!("expected a vertex vector at location {index}")
        };
        assert_eq!(scalar, naga::Scalar::F32);
        assert_eq!(size as u32, count);
        assert_eq!(member.offset as usize, offset);
    }
}

fn translate(dual: bool, plain: bool) -> (String, String, String) {
    // Translate the exact stock quad shader, including dual-source
    // coverage. Resolve KUI_KIND to its default (general) variant.
    let mut shader = kui_core::gpu::shader(dual);
    if plain {
        // Keep the reduced vertex layout and fragment shader in lockstep.
        // A template edit must fail the build rather than silently enabling
        // inner clipping on vertices that no longer supply those values.
        const FLAG: &str = "const KUI_PLAIN: bool = false;";
        assert_eq!(shader.matches(FLAG).count(), 1, "expected one {FLAG}");
        shader = shader.replace(FLAG, "const KUI_PLAIN: bool = true;");
        let mut full = false;
        let mut compact = String::with_capacity(shader.len());
        for line in shader.lines() {
            match line.trim() {
                "//BEGIN_FULL" => {
                    assert!(!full, "nested //BEGIN_FULL");
                    full = true;
                }
                "//END_FULL" => {
                    assert!(full, "unmatched //END_FULL");
                    full = false;
                }
                _ if !full => writeln!(compact, "{line}").unwrap(),
                _ => {}
            }
        }
        assert!(!full, "missing //END_FULL");
        shader = compact;
    }
    let module = naga::front::wgsl::parse_str(&shader).unwrap();
    check_layout(&module, plain);
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .unwrap();
    let (module, info) = naga::back::pipeline_constants::process_overrides(
        &module,
        &info,
        None,
        &Default::default(),
    )
    .unwrap();
    let resources = msl::EntryPointResources {
        resources: [
            msl::BindTarget {
                buffer: Some(0),
                ..Default::default()
            },
            msl::BindTarget {
                texture: Some(0),
                ..Default::default()
            },
            msl::BindTarget {
                sampler: Some(msl::BindSamplerTarget::Resource(0)),
                ..Default::default()
            },
        ]
        .into_iter()
        .enumerate()
        .map(|(binding, target)| {
            (
                naga::ResourceBinding {
                    group: 0,
                    binding: binding as u32,
                },
                target,
            )
        })
        .collect(),
        ..Default::default()
    };
    let options = msl::Options {
        lang_version: (2, 1),
        fake_missing_bindings: false,
        per_entry_point_map: [
            ("vs_main".into(), resources.clone()),
            ("fs_main".into(), resources),
        ]
        .into(),
        ..Default::default()
    };
    let (source, names) = msl::write_string(
        &module,
        &info,
        &options,
        &msl::PipelineOptions {
            vertex_pulling_transform: false,
            ..Default::default()
        },
    )
    .unwrap();

    let entry_name = |entry: &str| {
        let i = module
            .entry_points
            .iter()
            .position(|ep| ep.name == entry)
            .unwrap();
        names.entry_point_names[i].as_ref().unwrap().clone()
    };
    (source, entry_name("vs_main"), entry_name("fs_main"))
}

//! Common lowering for the build-time shaders and registered fragments.
use naga::back::hlsl;

pub struct Shader {
    pub text: String,
    pub entries: Vec<(String, String)>,
}

pub fn translate(wgsl: &str) -> Result<Shader, String> {
    let module = naga::front::wgsl::parse_str(wgsl).map_err(|e| e.to_string())?;
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .map_err(|e| e.to_string())?;
    let (module, info) = naga::back::pipeline_constants::process_overrides(
        &module,
        &info,
        None,
        &Default::default(),
    )
    .map_err(|e| e.to_string())?;
    let mut opt = hlsl::Options {
        shader_model: hlsl::ShaderModel::V5_0,
        ..Default::default()
    };
    // SM5 has no descriptor spaces. The fragment parameter block is b1.
    opt.binding_map.insert(
        naga::ResourceBinding {
            group: 1,
            binding: 0,
        },
        hlsl::BindTarget {
            register: 1,
            ..Default::default()
        },
    );
    let mut source = String::new();
    let opts = hlsl::PipelineOptions { entry_point: None };
    let mut writer = hlsl::Writer::new(&mut source, &opt, &opts);
    let names = writer
        .write(&module, &info, None)
        .map_err(|e| e.to_string())?
        .entry_point_names;
    let mut entries = Vec::new();
    for (ep, name) in module.entry_points.iter().zip(names) {
        entries.push((ep.name.clone(), name.map_err(|e| format!("{e:?}"))?));
    }
    // Naga emits a DX12 sampler heap even for SM5.0. Only the fixed
    // bindings in the core shaders and fragment prelude are permitted.
    let mut text = String::with_capacity(source.len());
    for line in source.lines() {
        if line.starts_with("SamplerState nagaSamplerHeap[")
            || line.starts_with("SamplerComparisonState nagaComparisonSamplerHeap[")
            || line.starts_with("StructuredBuffer<uint> nagaGroup0SamplerIndexArray")
        {
            continue;
        }
        if let Some(rest) = line.strip_prefix("static const SamplerState ")
            && let Some((name, binding)) =
                rest.split_once(" = nagaSamplerHeap[nagaGroup0SamplerIndexArray[")
        {
            let slot = match binding {
                "2]];" => 0,
                "3]];" if name == "smp" => 0, // backdrop
                "3]];" => 1,
                _ => return Err(format!("unexpected sampler {name} at {binding}")),
            };
            text.push_str(&format!("SamplerState {name} : register(s{slot});\n"));
        } else {
            text.push_str(line);
            text.push('\n');
        }
    }
    if text.contains("nagaSamplerHeap[") || text.contains("nagaGroup0SamplerIndexArray") {
        return Err("unexpected shader resource layout".into());
    }
    Ok(Shader { text, entries })
}

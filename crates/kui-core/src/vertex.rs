//! A validated sprite vertex function. The host owns projection, clips,
//! texture bindings and blending, even when a guest moves every corner.
use crate::fragment::validate_module;
use std::sync::{Arc, OnceLock};

const INPUT: &str = r#"
struct SpriteVertex {
    index: u32,
    frame: u32,
    time: f32,
    canvas: vec2<f32>,
    position: vec2<f32>,
    size: vec2<f32>,
    corner: vec2<f32>,
    source: vec2<f32>,
}
"#;
const IDENTITY: &str =
    "fn vertex(v: SpriteVertex, p: array<vec4<f32>, 4>) -> SpriteVertex { return v; }";

/// Four WGSL vec4s. Bindings write the supplied prefix into a zeroed default.
pub type SpriteParams = [f32; 16];

/// Immutable, shareable WGSL. Equality by source allows separate users of
/// the same program to share a pipeline in the renderer.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct VertexShader(Arc<str>);

impl Default for VertexShader {
    fn default() -> Self {
        static DEFAULT: OnceLock<VertexShader> = OnceLock::new();
        DEFAULT.get_or_init(|| Self(IDENTITY.into())).clone()
    }
}

impl VertexShader {
    /// Whether this is the built-in pass-through function. It never reads the clock.
    pub fn is_identity(&self) -> bool {
        self.source() == IDENTITY
    }

    /// Compile-check the guest in isolation first, so it cannot reference
    /// the renderer's globals, declare bindings or install entry points.
    pub fn new(source: &str) -> Result<Self, String> {
        let user = format!("{INPUT}\n{source}");
        let module = validate_module(&user, INPUT, source)?;
        if !module.global_variables.is_empty()
            || !module.entry_points.is_empty()
            || !module.overrides.is_empty()
        {
            return Err("sprite shaders cannot declare globals, entry points or overrides".into());
        }
        let shader = Self(source.into());
        validate_module(&shader.module_source(), INPUT, source)?;
        Ok(shader)
    }

    pub fn source(&self) -> &str {
        &self.0
    }

    /// The same complete WGSL module for validation and wgpu.
    pub fn module_source(&self) -> String {
        format!(
            "{INPUT}\n{}\n{}\n{}",
            self.0,
            crate::gpu::shader(false),
            include_str!("gpu/sprites.wgsl")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vertex_diagnostics_use_guest_line_numbers() {
        for source in ["fn vertex(v: Unknown) {}", "fn unused() {}"] {
            let err = VertexShader::new(source).unwrap_err();
            assert!(err.contains("wgsl:1:"), "{err}");
        }
    }

    #[test]
    fn vertex_contract() {
        VertexShader::new(IDENTITY).unwrap();
        for invalid in [
            "fn unused() {}",
            "fn vertex() {}",
            "struct Other { position: vec2f, size: vec2f, corner: vec2f, source: vec2f }
             fn vertex(v: SpriteVertex, p: array<vec4f, 4>) -> Other {
                 return Other(v.position, v.size, v.corner, v.source);
             }",
            "@vertex fn arbitrary() {}",
            "var<private> a: f32;",
        ] {
            assert!(VertexShader::new(invalid).is_err());
        }
        assert!(VertexShader::new(&format!("var<private> a:f32; {IDENTITY}")).is_err());
    }
}

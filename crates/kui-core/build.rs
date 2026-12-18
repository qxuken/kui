// Compile the same sources, wrapper and validator the runtime uses. A bad
// built-in must fail every build, including cross builds and cargo publish.
#[allow(dead_code)]
#[path = "src/fragment/shader.rs"]
mod shader;

#[cfg(feature = "metal-shaders")]
#[path = "src/gpu/metal.rs"]
mod metal;
#[cfg(feature = "metal-shaders")]
#[path = "src/gpu/preprocess.rs"]
mod preprocess;

fn main() {
    #[cfg(feature = "metal-shaders")]
    #[expect(
        clippy::disallowed_methods,
        reason = "Cargo supplies the cross-build target to build scripts"
    )]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        metal::generate();
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/fragment/shader.rs");
    for builtin in shader::Builtin::ALL {
        shader::validate(builtin.source()).unwrap_or_else(|error| {
            panic!("built-in {builtin:?} fragment failed WGSL validation:\n{error}")
        });
    }
}

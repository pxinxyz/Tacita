mod compiler;

fn main() {
    for file in [
        "compiler.rs",
        "gui.vert.hlsl",
        "blue_noise.hlsl",
        "gui.frag.hlsl",
        "surface.hlsl",
    ] {
        println!("cargo:rerun-if-changed={file}");
    }
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    for (mode, managed) in [("legacy", false), ("srgb", true)] {
        let [vertex, quad] = compiler::vertex(compiler::VERTEX_SHADER_SOURCE, managed)
            .unwrap_or_else(|e| panic!("{mode} vertex shader: {e}"));
        let pixel = compiler::pixel(compiler::PIXEL_SHADER_SOURCE, managed)
            .unwrap_or_else(|e| panic!("{mode} pixel shader: {e}"));
        for (stage, bytes) in [("vertex", vertex), ("quad", quad), ("pixel", pixel)] {
            std::fs::write(out.join(format!("{mode}-{stage}.dxbc")), bytes).unwrap();
        }
    }
}

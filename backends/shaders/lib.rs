use std::borrow::Cow;

#[cfg(feature = "shader-reload")]
mod compiler;
#[cfg(feature = "shader-reload")]
mod shader_interface;

#[cfg(feature = "shader-reload")]
pub use compiler::{PIXEL_SHADER_SOURCE, VERTEX_SHADER_SOURCE};

pub struct Variant {
    pub vertex: Cow<'static, [u8]>,
    pub quad: Cow<'static, [u8]>,
    pub pixel: Cow<'static, [u8]>,
}

macro_rules! embedded {
    ($mode:literal) => {
        Variant {
            vertex: Cow::Borrowed(include_bytes!(concat!(
                env!("OUT_DIR"),
                "/",
                $mode,
                "-vertex.dxbc"
            ))),
            quad: Cow::Borrowed(include_bytes!(concat!(
                env!("OUT_DIR"),
                "/",
                $mode,
                "-quad.dxbc"
            ))),
            pixel: Cow::Borrowed(include_bytes!(concat!(
                env!("OUT_DIR"),
                "/",
                $mode,
                "-pixel.dxbc"
            ))),
        }
    };
}

pub const BUILTIN: [Variant; 2] = [embedded!("legacy"), embedded!("srgb")];

#[cfg(feature = "shader-reload")]
pub fn compile_pair(vertex: &str, pixel: &str) -> Result<[Variant; 2], String> {
    if vertex.len() > 1024 * 1024 || pixel.len() > 1024 * 1024 {
        return Err("source exceeds 1 MiB".into());
    }
    let compile = |managed| -> Result<Variant, String> {
        let [vertex, quad] = compiler::vertex(vertex, managed)?;
        let pixel = compiler::pixel(pixel, managed)?;
        let reference = &BUILTIN[usize::from(managed)];
        shader_interface::compare(&reference.vertex, &vertex)?;
        shader_interface::compare(&reference.quad, &quad)?;
        shader_interface::compare(&reference.pixel, &pixel)?;
        Ok(Variant {
            vertex: vertex.into(),
            quad: quad.into(),
            pixel: pixel.into(),
        })
    };
    Ok([compile(false)?, compile(true)?])
}

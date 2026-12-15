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

pub struct ShaderSet {
    pub variants: [Variant; 2],
    #[cfg(feature = "shader-reload")]
    vertex: Cow<'static, str>,
    #[cfg(feature = "shader-reload")]
    pixel: Cow<'static, str>,
}

pub const BUILTIN: ShaderSet = ShaderSet {
    variants: [embedded!("legacy"), embedded!("srgb")],
    #[cfg(feature = "shader-reload")]
    vertex: Cow::Borrowed(VERTEX_SHADER_SOURCE),
    #[cfg(feature = "shader-reload")]
    pixel: Cow::Borrowed(PIXEL_SHADER_SOURCE),
};

#[cfg(feature = "shader-reload")]
impl ShaderSet {
    pub fn candidate(&self, vertex: &str, pixel: &str) -> Result<Option<Self>, String> {
        if vertex.len() > 1024 * 1024 || pixel.len() > 1024 * 1024 {
            return Err("source exceeds 1 MiB".into());
        }
        if vertex == self.vertex && pixel == self.pixel {
            return Ok(None);
        }
        let mut next = BUILTIN;
        for (i, variant) in next.variants.iter_mut().enumerate() {
            if vertex == self.vertex {
                variant.vertex = self.variants[i].vertex.clone();
                variant.quad = self.variants[i].quad.clone();
            } else if vertex != VERTEX_SHADER_SOURCE {
                let [main, quad] = compiler::vertex(vertex, i != 0)?;
                shader_interface::compare(&variant.vertex, &main)?;
                shader_interface::compare(&variant.quad, &quad)?;
                variant.vertex = main.into();
                variant.quad = quad.into();
            }
            if pixel == self.pixel {
                variant.pixel = self.variants[i].pixel.clone();
            } else if pixel != PIXEL_SHADER_SOURCE {
                let bytes = compiler::pixel(pixel, i != 0)?;
                shader_interface::compare(&variant.pixel, &bytes)?;
                variant.pixel = bytes.into();
            }
        }
        if vertex != VERTEX_SHADER_SOURCE {
            next.vertex = Cow::Owned(vertex.to_owned());
        }
        if pixel != PIXEL_SHADER_SOURCE {
            next.pixel = Cow::Owned(pixel.to_owned());
        }
        Ok(Some(next))
    }
}

#[cfg(all(test, feature = "shader-reload"))]
mod tests {
    use super::*;

    #[test]
    fn reload_compiles_only_changed_stages() {
        let vertex = format!("{VERTEX_SHADER_SOURCE}\n");
        let pixel = format!("{PIXEL_SHADER_SOURCE}\n");
        compiler::COMPILES.set(0);
        let changed = BUILTIN
            .candidate(&vertex, PIXEL_SHADER_SOURCE)
            .unwrap()
            .unwrap();
        assert_eq!(compiler::COMPILES.get(), 4);
        let changed = changed.candidate(&vertex, &pixel).unwrap().unwrap();
        assert_eq!(compiler::COMPILES.get(), 6);
        assert!(changed.candidate(&vertex, &pixel).unwrap().is_none());
        let restored = changed
            .candidate(VERTEX_SHADER_SOURCE, PIXEL_SHADER_SOURCE)
            .unwrap()
            .unwrap();
        assert!(restored
            .variants
            .iter()
            .all(|v| matches!(v.pixel, Cow::Borrowed(_))
                && matches!(v.vertex, Cow::Borrowed(_))
                && matches!(v.quad, Cow::Borrowed(_))));
        assert_eq!(compiler::COMPILES.get(), 6);
    }

    #[test]
    fn rejects_changed_semantics_in_unused_quad_entry() {
        let vertex = VERTEX_SHADER_SOURCE.replace("POSITION3", "TEXCOORD9");
        let error = BUILTIN
            .candidate(&vertex, PIXEL_SHADER_SOURCE)
            .err()
            .unwrap();
        assert!(error.contains("interface"));
    }
}

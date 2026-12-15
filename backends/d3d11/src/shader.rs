use super::*;

#[test]
fn shader_objects_are_created_on_demand_and_reused() {
    let (mut backend, device, _) = D3d11Backend::create_device().unwrap();
    let cache = &mut backend.pipeline.shaders;
    assert!(cache.pixels.iter().all(Option::is_none));
    assert!(cache.geometry.iter().flatten().all(Option::is_none));
    let vertex = cache
        .geometry(&device, ColorMode::Legacy, false)
        .unwrap()
        .vertex
        .clone();
    assert_eq!(
        cache
            .geometry(&device, ColorMode::Legacy, false)
            .unwrap()
            .vertex,
        vertex
    );
    assert_eq!(cache.geometry.iter().flatten().flatten().count(), 1);
    cache.geometry(&device, ColorMode::Srgb, true).unwrap();
    cache.pixel(&device, ColorMode::Srgb).unwrap();
    assert_eq!(cache.geometry.iter().flatten().flatten().count(), 2);
    assert_eq!(cache.pixels.iter().flatten().count(), 1);
}

pub(super) struct Geometry {
    pub vertex: ID3D11VertexShader,
    pub layout: ID3D11InputLayout,
}

pub(super) struct Cache {
    program: tacita_shaders::ShaderSet,
    pixels: [Option<ID3D11PixelShader>; 2],
    geometry: [[Option<Geometry>; 2]; 2],
}

impl Cache {
    pub fn new(program: tacita_shaders::ShaderSet) -> Self {
        Self {
            program,
            pixels: Default::default(),
            geometry: Default::default(),
        }
    }

    pub fn pixel(
        &mut self,
        device: &Device,
        mode: ColorMode,
    ) -> Result<&ID3D11PixelShader, BackendError> {
        let index = usize::from(mode == ColorMode::Srgb);
        let slot = &mut self.pixels[index];
        if let Some(shader) = slot {
            return Ok(shader);
        }
        let mut shader = None;
        unsafe {
            device.CreatePixelShader(&self.program.variants[index].pixel, None, Some(&mut shader))
        }
        .map_err(|e| BackendError::StateCreation("pixel shader", e))?;
        Ok(slot.insert(compositor::required(shader)?))
    }

    pub fn geometry(
        &mut self,
        device: &Device,
        mode: ColorMode,
        instanced: bool,
    ) -> Result<&Geometry, BackendError> {
        let index = usize::from(mode == ColorMode::Srgb);
        let slot = &mut self.geometry[index][usize::from(instanced)];
        if let Some(program) = slot {
            return Ok(program);
        }
        let variant = &self.program.variants[index];
        let bytes = if instanced {
            &variant.quad
        } else {
            &variant.vertex
        };
        let mut shader = None;
        unsafe { device.CreateVertexShader(bytes, None, Some(&mut shader)) }
            .map_err(|e| BackendError::StateCreation("vertex shader", e))?;
        let vertex = compositor::required(shader)?;
        let layout = if instanced {
            rendering_options::quad_layout(device, bytes)?
        } else {
            let mut layout = None;
            unsafe { device.CreateInputLayout(&INPUT_LAYOUT, bytes, Some(&mut layout)) }
                .map_err(|e| BackendError::StateCreation("input layout", e))?;
            compositor::required(layout)?
        };
        Ok(slot.insert(Geometry { vertex, layout }))
    }

    #[cfg(feature = "shader-reload")]
    pub fn reload(
        &mut self,
        device: &Device,
        vertex: &str,
        pixel: &str,
    ) -> Result<(), BackendError> {
        let Some(program) = self
            .program
            .candidate(vertex, pixel)
            .map_err(BackendError::ShaderCompile)?
        else {
            return Ok(());
        };
        let mut next = Self::new(program);
        for (index, mode) in [ColorMode::Legacy, ColorMode::Srgb].into_iter().enumerate() {
            if self.pixels[index].is_some() {
                next.pixel(device, mode)?;
            }
            for (kind, program) in self.geometry[index].iter().enumerate() {
                if program.is_some() {
                    next.geometry(device, mode, kind != 0)?;
                }
            }
        }
        *self = next;
        Ok(())
    }
}

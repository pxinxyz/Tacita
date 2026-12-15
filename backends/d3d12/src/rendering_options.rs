use super::*;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

pub(super) struct PsoConfig {
    pub samples: u32,
    pub alpha: AlphaMode,
    pub instanced: bool,
    pub view: DXGI_FORMAT,
}
pub(super) struct Shaders {
    vertex: ID3DBlob,
    quad: ID3DBlob,
    pixel: ID3DBlob,
}

impl Shaders {
    pub(super) fn compile_pair(vertex: &str, pixel: &str) -> Result<[Self; 2], BackendError> {
        let compile = |managed: u8| -> Result<Self, BackendError> {
            let vs = format!("#define GUI_MANAGED_SRGB {managed}\n{vertex}");
            let ps = format!("#define GUI_MANAGED_SRGB {managed}\n{pixel}");
            Ok(Self {
                vertex: shader::compile(&vs, shader::VS_ENTRY, shader::VS_TARGET)?,
                quad: shader::compile(&vs, c"quad_main", shader::VS_TARGET)?,
                pixel: shader::compile(&ps, shader::PS_ENTRY, shader::PS_TARGET)?,
            })
        };
        Ok([compile(0)?, compile(1)?])
    }
}

pub(super) struct RasterSet {
    format: TargetFormat,
    samples: u32,
    alpha: AlphaMode,
    pipelines: [ID3D12PipelineState; 12],
}

impl RasterSet {
    pub(super) fn new(
        device: &Device,
        root: &ID3D12RootSignature,
        shaders: &[Shaders; 2],
        format: TargetFormat,
        samples: u32,
        alpha: AlphaMode,
    ) -> Result<Self, BackendError> {
        let shader = &shaders[usize::from(format.managed)];
        let mut pipelines = Vec::with_capacity(12);
        for instanced in [false, true] {
            let vs = if instanced {
                &shader.quad
            } else {
                &shader.vertex
            };
            for mode in 0..6 {
                pipelines.push(create_pso(
                    device,
                    root,
                    mode,
                    vs,
                    &shader.pixel,
                    PsoConfig {
                        samples,
                        alpha,
                        instanced,
                        view: format.view,
                    },
                )?);
            }
        }
        Ok(Self {
            format,
            samples,
            alpha,
            pipelines: pipelines
                .try_into()
                .map_err(|_| BackendError::ShaderCompile("incomplete raster set".into()))?,
        })
    }
    pub(super) fn pipeline(&self, instance: bool, mode: usize) -> &ID3D12PipelineState {
        &self.pipelines[usize::from(instance) * 6 + mode]
    }
}
pub(super) fn texture_alpha(modes: &[(TextureId, AlphaMode)], id: TextureId) -> AlphaMode {
    modes
        .iter()
        .find(|(key, _)| *key == id)
        .map_or(AlphaMode::Straight, |(_, mode)| *mode)
}
pub(super) fn instance_bytes(values: &[tacita::rendering::QuadInstance]) -> &[u8] {
    unsafe {
        std::slice::from_raw_parts(values.as_ptr().cast::<u8>(), core::mem::size_of_val(values))
    }
}
fn check_samples(device: &Device, samples: u32, view: DXGI_FORMAT) -> Result<(), BackendError> {
    if !tacita::rendering::valid_sample_count(samples) {
        return Err(BackendError::InvalidTextureData(
            "sample count must be 1, 2, 4 or 8".into(),
        ));
    }
    for format in [view, DXGI_FORMAT_D24_UNORM_S8_UINT] {
        let mut quality = D3D12_FEATURE_DATA_MULTISAMPLE_QUALITY_LEVELS {
            Format: format,
            SampleCount: samples,
            ..Default::default()
        };
        unsafe {
            device.CheckFeatureSupport(
                D3D12_FEATURE_MULTISAMPLE_QUALITY_LEVELS,
                (&mut quality as *mut D3D12_FEATURE_DATA_MULTISAMPLE_QUALITY_LEVELS).cast(),
                core::mem::size_of_val(&quality) as u32,
            )
        }
        .map_err(BackendError::TextureCreation)?;
        if quality.NumQualityLevels == 0 {
            return Err(BackendError::InvalidTextureData(
                "unsupported color/stencil sample count".into(),
            ));
        }
    }
    Ok(())
}
impl Pipeline {
    pub(crate) fn draw_optimization(&self) -> DrawOptimization {
        self.optimization
    }
    pub(crate) fn set_draw_optimization(&mut self, options: DrawOptimization) {
        self.optimization = options;
    }
    pub(crate) fn set_alpha_mode(&mut self, mode: AlphaMode) {
        self.alpha_mode = mode;
    }
    pub(crate) fn alpha_mode(&self) -> AlphaMode {
        self.alpha_mode
    }
    pub(crate) fn set_texture_alpha_mode(
        &mut self,
        id: TextureId,
        mode: AlphaMode,
    ) -> Result<(), BackendError> {
        if id.0 < 2 || self.textures.srv_for(id).is_none() {
            return Err(BackendError::InvalidTextureData(
                "alpha mode needs a registered host texture".into(),
            ));
        }
        self.texture_alpha.retain(|(key, _)| *key != id);
        if mode != AlphaMode::Straight {
            self.texture_alpha.push((id, mode));
        }
        Ok(())
    }
    pub(crate) fn ensure_raster(
        &mut self,
        samples: u32,
        format: TargetFormat,
    ) -> Result<usize, BackendError> {
        if let Some(index) = self.rasters.iter().position(|set| {
            set.format == format && set.samples == samples && set.alpha == self.alpha_mode
        }) {
            return Ok(index);
        }
        check_samples(&self.device, samples, format.view)?;
        let set = RasterSet::new(
            &self.device,
            &self.root_signature,
            &self.shaders,
            format,
            samples,
            self.alpha_mode,
        )?;
        self.rasters.push(set);
        Ok(self.rasters.len() - 1)
    }
    pub(crate) fn reload_shaders(
        &mut self,
        sync: &FrameSync,
        vertex: &str,
        pixel: &str,
    ) -> Result<(), BackendError> {
        if vertex.len() > 1024 * 1024 || pixel.len() > 1024 * 1024 {
            return Err(BackendError::ShaderCompile("source exceeds 1 MiB".into()));
        }
        shader::interface::validate(vertex, pixel)?;
        let shaders = Shaders::compile_pair(vertex, pixel)?;
        let mut sets = Vec::with_capacity(self.rasters.len());
        for old in &self.rasters {
            sets.push(RasterSet::new(
                &self.device,
                &self.root_signature,
                &shaders,
                old.format,
                old.samples,
                old.alpha,
            )?);
        }
        let fence = sync.last_signaled_value();
        for old in core::mem::replace(&mut self.rasters, sets) {
            for pso in old.pipelines {
                self.retired.push_back(Retired {
                    fence,
                    kind: RetiredKind::PipelineState(pso),
                });
            }
        }
        self.shaders = shaders;
        Ok(())
    }
}

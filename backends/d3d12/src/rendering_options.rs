use super::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

#[test]
fn draws_create_only_the_active_pipeline_states() {
    let (mut backend, device, queue) = crate::D3d12Backend::create_device().unwrap();
    let target = crate::OffscreenTarget::new(&device, 16, 16).unwrap();
    let packet =
        tacita::effects::FilterPacket::new([16, 16], TextureId::WHITE, Default::default()).unwrap();
    let count = |backend: &crate::D3d12Backend| {
        backend
            .pipeline
            .rasters
            .iter()
            .flat_map(|set| set.pipelines.iter().flatten())
            .count()
    };
    assert_eq!(count(&backend), 0);
    backend.set_sample_count(1).unwrap();
    assert_eq!(count(&backend), 0);
    for (alpha, expected) in [
        (AlphaMode::Straight, 1),
        (AlphaMode::Straight, 1),
        (AlphaMode::Premultiplied, 2),
        (AlphaMode::Straight, 2),
    ] {
        backend.set_alpha_mode(alpha);
        backend
            .render(
                &packet.draw_data(),
                target.resource(),
                target.rtv(),
                [16.; 2],
            )
            .unwrap();
        assert_eq!(count(&backend), expected);
    }
    backend.sync_mut().signal_and_wait(&queue).unwrap();
}

pub(super) struct PsoConfig {
    pub samples: u32,
    pub alpha: AlphaMode,
    pub instanced: bool,
    pub view: DXGI_FORMAT,
}
pub(super) struct RasterSet {
    format: TargetFormat,
    samples: u32,
    alpha: AlphaMode,
    pipelines: [Option<ID3D12PipelineState>; 12],
}

impl RasterSet {
    fn new(format: TargetFormat, samples: u32, alpha: AlphaMode) -> Self {
        Self {
            format,
            samples,
            alpha,
            pipelines: Default::default(),
        }
    }

    pub(super) fn pipeline(
        &mut self,
        device: &Device,
        root: &ID3D12RootSignature,
        shaders: &tacita_shaders::ShaderSet,
        instanced: bool,
        mode: usize,
    ) -> Result<&ID3D12PipelineState, BackendError> {
        let slot = &mut self.pipelines[usize::from(instanced) * 6 + mode];
        if let Some(state) = slot {
            return Ok(state);
        }
        let shader = &shaders.variants[usize::from(self.format.managed)];
        let vs = if instanced {
            &shader.quad
        } else {
            &shader.vertex
        };
        let state = create_pso(
            device,
            root,
            mode,
            vs,
            &shader.pixel,
            PsoConfig {
                samples: self.samples,
                alpha: self.alpha,
                instanced,
                view: self.format.view,
            },
        )?;
        Ok(slot.insert(state))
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
pub(crate) fn check_samples(
    device: &Device,
    samples: u32,
    view: DXGI_FORMAT,
) -> Result<(), BackendError> {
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
    pub(crate) fn set_texture_sampling(
        &mut self,
        id: TextureId,
        mode: tacita::rendering::TextureSampling,
    ) -> Result<(), BackendError> {
        if id.0 < 2 || self.textures.srv_for(id).is_none() {
            return Err(BackendError::InvalidTextureData(
                "sampling needs a registered host texture".into(),
            ));
        }
        self.filters.set(id, mode);
        Ok(())
    }
    pub fn texture_sampling(&self, id: TextureId) -> tacita::rendering::TextureSampling {
        self.filters.get(id)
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
        self.rasters
            .push(RasterSet::new(format, samples, self.alpha_mode));
        Ok(self.rasters.len() - 1)
    }
    #[cfg(feature = "shader-reload")]
    pub(crate) fn reload_shaders(
        &mut self,
        sync: &FrameSync,
        vertex: &str,
        pixel: &str,
    ) -> Result<(), BackendError> {
        let Some(shaders) = self
            .shaders
            .candidate(vertex, pixel)
            .map_err(BackendError::ShaderCompile)?
        else {
            return Ok(());
        };
        let mut sets = Vec::with_capacity(self.rasters.len());
        for old in &self.rasters {
            let mut next = RasterSet::new(old.format, old.samples, old.alpha);
            for (index, state) in old.pipelines.iter().enumerate() {
                if state.is_some() {
                    next.pipeline(
                        &self.device,
                        &self.root_signature,
                        &shaders,
                        index >= 6,
                        index % 6,
                    )?;
                }
            }
            sets.push(next);
        }
        let fence = sync.last_signaled_value();
        for old in core::mem::replace(&mut self.rasters, sets) {
            for pso in old.pipelines.into_iter().flatten() {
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

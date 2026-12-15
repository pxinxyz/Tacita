mod compositor;
mod offscreen;
pub use compositor::{BackdropCapture, PostProcessor, RenderTexture};
pub use tacita::rendering::{
    AlphaMode, ColorMode, DrawOptimization, RenderStats, TextureEncoding, TextureSampling,
    UploadStrategy,
};
mod pipeline;
mod shader;
mod texture;
mod timing;

use std::fmt;

use tacita::draw::{DrawData, TextureId};
use windows::Win32::Foundation::{CloseHandle, E_UNEXPECTED, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::{
    D3D12CreateDevice, ID3D12Fence, ID3D12GraphicsCommandList, ID3D12Resource,
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC, D3D12_COMMAND_QUEUE_FLAG_NONE,
    D3D12_CPU_DESCRIPTOR_HANDLE, D3D12_FENCE_FLAG_NONE, D3D12_RESOURCE_STATES,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_TYPELESS, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_FORMAT_B8G8R8A8_UNORM_SRGB, DXGI_FORMAT_R10G10B10A2_TYPELESS,
    DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
    DXGI_FORMAT_R16G16B16A16_TYPELESS, DXGI_FORMAT_R8G8B8A8_TYPELESS, DXGI_FORMAT_R8G8B8A8_UNORM,
    DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};

pub use offscreen::OffscreenTarget;
pub use windows::Win32::Graphics::Direct3D12::{
    ID3D12CommandQueue as Queue, ID3D12Device as Device,
};

#[derive(Debug)]
pub enum BackendError {
    DeviceCreation(windows::core::Error),
    DeviceRemoved(windows::core::Error),
    CommandQueueCreation(windows::core::Error),
    FenceCreation(windows::core::Error),
    EventCreation(windows::core::Error),
    CommandAllocatorCreation(windows::core::Error),
    CommandListCreation(windows::core::Error),
    CommandRecording(&'static str, windows::core::Error),
    ShaderCompile(String),
    StateCreation(&'static str, windows::core::Error),
    TextureCreation(windows::core::Error),
    BufferCreation(windows::core::Error),
    DescriptorHeapCreation(windows::core::Error),
    MapFailed(windows::core::Error),
    SignalFailed(windows::core::Error),
    WaitFailed(String),
    ReservedTextureId(u64),
    InvalidTextureData(String),
    DescriptorHeapExhausted(u32),
}

impl BackendError {
    fn with_device_reason(self, device: &Device) -> Self {
        if matches!(self, Self::DeviceRemoved(_)) {
            return self;
        }
        match unsafe { device.GetDeviceRemovedReason() } {
            Err(reason) => Self::DeviceRemoved(reason),
            Ok(()) => self,
        }
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BackendError::DeviceCreation(e) => write!(f, "D3D12 device creation failed: {e}"),
            BackendError::DeviceRemoved(e) => write!(f, "D3D12 device removed: {e}"),
            BackendError::CommandQueueCreation(e) => {
                write!(f, "command queue creation failed: {e}")
            }
            BackendError::FenceCreation(e) => write!(f, "fence creation failed: {e}"),
            BackendError::EventCreation(e) => write!(f, "fence event creation failed: {e}"),
            BackendError::CommandAllocatorCreation(e) => {
                write!(f, "command allocator creation failed: {e}")
            }
            BackendError::CommandListCreation(e) => {
                write!(f, "command list creation failed: {e}")
            }
            BackendError::CommandRecording(what, e) => write!(f, "{what} failed: {e}"),
            BackendError::ShaderCompile(msg) => write!(f, "shader compilation failed: {msg}"),
            BackendError::StateCreation(what, e) => write!(f, "{what} creation failed: {e}"),
            BackendError::TextureCreation(e) => write!(f, "texture creation failed: {e}"),
            BackendError::BufferCreation(e) => write!(f, "buffer creation failed: {e}"),
            BackendError::DescriptorHeapCreation(e) => {
                write!(f, "descriptor heap creation failed: {e}")
            }
            BackendError::MapFailed(e) => write!(f, "map failed: {e}"),
            BackendError::SignalFailed(e) => write!(f, "fence signal failed: {e}"),
            BackendError::WaitFailed(msg) => write!(f, "fence wait failed: {msg}"),
            BackendError::ReservedTextureId(id) => write!(
                f,
                "texture id {id} is reserved for the built-in font atlas (FONT = 0, WHITE = 1)"
            ),
            BackendError::InvalidTextureData(msg) => write!(f, "invalid texture data: {msg}"),
            BackendError::DescriptorHeapExhausted(capacity) => {
                write!(f, "SRV descriptor heap exhausted ({capacity} slots)")
            }
        }
    }
}

impl std::error::Error for BackendError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            BackendError::DeviceCreation(e)
            | BackendError::DeviceRemoved(e)
            | BackendError::CommandQueueCreation(e)
            | BackendError::FenceCreation(e)
            | BackendError::EventCreation(e)
            | BackendError::CommandAllocatorCreation(e)
            | BackendError::CommandListCreation(e)
            | BackendError::CommandRecording(_, e)
            | BackendError::StateCreation(_, e)
            | BackendError::TextureCreation(e)
            | BackendError::BufferCreation(e)
            | BackendError::DescriptorHeapCreation(e)
            | BackendError::MapFailed(e)
            | BackendError::SignalFailed(e) => Some(e),
            BackendError::ShaderCompile(_)
            | BackendError::WaitFailed(_)
            | BackendError::ReservedTextureId(_)
            | BackendError::InvalidTextureData(_)
            | BackendError::DescriptorHeapExhausted(_) => None,
        }
    }
}

pub const FRAMES_IN_FLIGHT: usize = 2;
pub const DEFAULT_SRV_CAPACITY: u32 = 1024;

#[test]
fn target_view_inference_keeps_the_resource_family() {
    for (resource, linear, srgb) in [
        (
            DXGI_FORMAT_R8G8B8A8_TYPELESS,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
        ),
        (
            DXGI_FORMAT_B8G8R8A8_TYPELESS,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
        ),
    ] {
        for (mode, view) in [(ColorMode::Legacy, linear), (ColorMode::Srgb, srgb)] {
            assert_eq!(TargetFormat::infer(resource, mode), view);
            assert_eq!(TargetFormat::infer(linear, mode), view);
            assert_eq!(TargetFormat::infer(srgb, mode), srgb);
            assert!(TargetFormat::resolve(resource, srgb, mode).unwrap().managed);
            assert!(
                !TargetFormat::resolve(resource, linear, mode)
                    .unwrap()
                    .managed
            );
            assert!(TargetFormat::resolve(resource, resource, mode).is_err());
        }
    }
    for (resource, view) in [
        (
            DXGI_FORMAT_R10G10B10A2_TYPELESS,
            DXGI_FORMAT_R10G10B10A2_UNORM,
        ),
        (
            DXGI_FORMAT_R16G16B16A16_TYPELESS,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
        ),
    ] {
        assert_eq!(TargetFormat::infer(resource, ColorMode::Legacy), view);
        assert!(TargetFormat::resolve(resource, view, ColorMode::Legacy).is_ok());
        assert!(
            TargetFormat::resolve(resource, DXGI_FORMAT_R8G8B8A8_UNORM, ColorMode::Legacy).is_err()
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct TargetFormat {
    view: DXGI_FORMAT,
    managed: bool,
}

impl TargetFormat {
    fn rgba8(mode: ColorMode) -> Self {
        match mode {
            ColorMode::Legacy => Self {
                view: DXGI_FORMAT_R8G8B8A8_UNORM,
                managed: false,
            },
            ColorMode::Srgb => Self {
                view: DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
                managed: true,
            },
        }
    }

    fn infer(resource: DXGI_FORMAT, mode: ColorMode) -> DXGI_FORMAT {
        match resource {
            DXGI_FORMAT_R8G8B8A8_TYPELESS | DXGI_FORMAT_R8G8B8A8_UNORM => Self::rgba8(mode).view,
            DXGI_FORMAT_B8G8R8A8_TYPELESS | DXGI_FORMAT_B8G8R8A8_UNORM => match mode {
                ColorMode::Legacy => DXGI_FORMAT_B8G8R8A8_UNORM,
                ColorMode::Srgb => DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
            },
            DXGI_FORMAT_R10G10B10A2_TYPELESS => DXGI_FORMAT_R10G10B10A2_UNORM,
            DXGI_FORMAT_R16G16B16A16_TYPELESS => DXGI_FORMAT_R16G16B16A16_FLOAT,
            _ => resource,
        }
    }

    fn resolve(
        resource: DXGI_FORMAT,
        view: DXGI_FORMAT,
        mode: ColorMode,
    ) -> Result<Self, BackendError> {
        let (valid, managed) = match view {
            DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => (
                matches!(
                    resource,
                    DXGI_FORMAT_R8G8B8A8_TYPELESS
                        | DXGI_FORMAT_R8G8B8A8_UNORM
                        | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
                ),
                view == DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
            ),
            DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => (
                matches!(
                    resource,
                    DXGI_FORMAT_B8G8R8A8_TYPELESS
                        | DXGI_FORMAT_B8G8R8A8_UNORM
                        | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
                ),
                view == DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
            ),
            DXGI_FORMAT_R10G10B10A2_UNORM => (
                matches!(
                    resource,
                    DXGI_FORMAT_R10G10B10A2_TYPELESS | DXGI_FORMAT_R10G10B10A2_UNORM
                ),
                mode == ColorMode::Srgb,
            ),
            DXGI_FORMAT_R16G16B16A16_FLOAT => (
                matches!(
                    resource,
                    DXGI_FORMAT_R16G16B16A16_TYPELESS | DXGI_FORMAT_R16G16B16A16_FLOAT
                ),
                mode == ColorMode::Srgb,
            ),
            _ => (false, false),
        };
        if !valid {
            return Err(BackendError::InvalidTextureData(format!(
                "unsupported render target resource {resource:?} with view {view:?}"
            )));
        }
        Ok(Self { view, managed })
    }
}

pub struct FrameSync {
    device: Device,
    fence: ID3D12Fence,
    event: HANDLE,
    next_value: u64,
    batching: bool,
    pending: Vec<Option<windows::Win32::Graphics::Direct3D12::ID3D12CommandList>>,
    pending_queue: Option<Queue>,
}

impl FrameSync {
    pub fn new(device: &Device) -> Result<Self, BackendError> {
        unsafe { device.GetDeviceRemovedReason() }.map_err(BackendError::DeviceRemoved)?;
        let fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
            .map_err(|e| BackendError::FenceCreation(e).with_device_reason(device))?;
        let event = unsafe { CreateEventW(None, false, false, None) }
            .map_err(BackendError::EventCreation)?;
        Ok(Self {
            device: device.clone(),
            fence,
            event,
            next_value: 1,
            batching: false,
            pending: Vec::new(),
            pending_queue: None,
        })
    }

    fn submit(
        &mut self,
        queue: &Queue,
        list: windows::Win32::Graphics::Direct3D12::ID3D12CommandList,
    ) -> Result<u64, BackendError> {
        if self.next_value == u64::MAX || self.pending_queue.as_ref().is_some_and(|q| q != queue) {
            return Err(BackendError::SignalFailed(
                windows::core::Error::from_hresult(E_UNEXPECTED),
            ));
        }
        self.pending_queue.get_or_insert_with(|| queue.clone());
        self.pending.push(Some(list));
        if self.batching {
            Ok(self.next_value)
        } else {
            self.signal(queue)
        }
    }

    fn retirement_fence(&self) -> u64 {
        if self.pending.is_empty() {
            self.last_signaled_value()
        } else {
            self.next_value
        }
    }

    fn flush(&mut self, queue: &Queue) -> Result<(), BackendError> {
        if !self.pending.is_empty() {
            self.signal(queue)?;
        }
        Ok(())
    }

    pub fn signal(&mut self, queue: &Queue) -> Result<u64, BackendError> {
        let value = self.next_value;
        if value == u64::MAX || self.pending_queue.as_ref().is_some_and(|q| q != queue) {
            return Err(BackendError::SignalFailed(
                windows::core::Error::from_hresult(E_UNEXPECTED),
            ));
        }
        if !self.pending.is_empty() {
            unsafe { queue.ExecuteCommandLists(&self.pending) };
            self.pending.clear();
            self.pending_queue = None;
        }
        unsafe { queue.Signal(&self.fence, value) }
            .map_err(|e| BackendError::SignalFailed(e).with_device_reason(&self.device))?;
        self.completed_value()?;
        self.next_value += 1;
        Ok(value)
    }

    pub fn wait(&self, value: u64) -> Result<(), BackendError> {
        if value >= self.next_value && !self.pending.is_empty() {
            return Err(BackendError::WaitFailed("frame is still recording".into()));
        }
        while self.completed_value()? < value {
            unsafe { self.fence.SetEventOnCompletion(value, self.event) }.map_err(|e| {
                BackendError::WaitFailed(format!("SetEventOnCompletion: {e}"))
                    .with_device_reason(&self.device)
            })?;
            let result = unsafe { WaitForSingleObject(self.event, INFINITE) };
            if result != WAIT_OBJECT_0 {
                return Err(BackendError::WaitFailed(format!(
                    "WaitForSingleObject returned {result:?}"
                ))
                .with_device_reason(&self.device));
            }
        }
        Ok(())
    }

    pub fn signal_and_wait(&mut self, queue: &Queue) -> Result<(), BackendError> {
        let value = self.signal(queue)?;
        self.wait(value)
    }

    pub fn completed_value(&self) -> Result<u64, BackendError> {
        match unsafe { self.fence.GetCompletedValue() } {
            u64::MAX => {
                unsafe { self.device.GetDeviceRemovedReason() }
                    .map_err(BackendError::DeviceRemoved)?;
                Err(BackendError::DeviceRemoved(
                    windows::core::Error::from_hresult(DXGI_ERROR_DEVICE_REMOVED),
                ))
            }
            value => Ok(value),
        }
    }

    pub fn last_signaled_value(&self) -> u64 {
        self.next_value - 1
    }
}

impl Drop for FrameSync {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.event);
        }
    }
}

pub struct D3d12Backend {
    sample_count: u32,
    color_mode: ColorMode,
    scale_factor: f32,
    device: Device,
    queue: Queue,
    sync: FrameSync,
    pipeline: pipeline::Pipeline,
}

impl D3d12Backend {
    pub fn new(device: &Device, queue: &Queue) -> Result<Self, BackendError> {
        Self::new_with_srv_capacity(device, queue, DEFAULT_SRV_CAPACITY)
    }

    pub fn new_with_srv_capacity(
        device: &Device,
        queue: &Queue,
        capacity: u32,
    ) -> Result<Self, BackendError> {
        use windows::Win32::Graphics::Direct3D12::D3D12_MAX_SHADER_VISIBLE_DESCRIPTOR_HEAP_SIZE_TIER_1 as MAX;
        if !(2..=MAX).contains(&capacity) {
            return Err(BackendError::InvalidTextureData(format!(
                "SRV capacity must be between 2 and {MAX}"
            )));
        }
        let mut sync = FrameSync::new(device)?;
        let pipeline = pipeline::Pipeline::new(device, queue, &mut sync, capacity)
            .map_err(|e| e.with_device_reason(device))?;
        Ok(Self {
            device: device.clone(),
            queue: queue.clone(),
            sync,
            pipeline,
            color_mode: ColorMode::Legacy,
            scale_factor: 1.,
            sample_count: 1,
        })
    }

    pub fn create_device() -> Result<(Self, Device, Queue), BackendError> {
        Self::create_device_with_srv_capacity(DEFAULT_SRV_CAPACITY)
    }

    pub fn create_device_with_srv_capacity(
        capacity: u32,
    ) -> Result<(Self, Device, Queue), BackendError> {
        let mut device: Option<Device> = None;
        unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device) }
            .map_err(BackendError::DeviceCreation)?;
        let device = device.ok_or_else(|| {
            BackendError::DeviceCreation(windows::core::Error::from_hresult(E_UNEXPECTED))
        })?;

        let queue_desc = D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
            Priority: 0,
            Flags: D3D12_COMMAND_QUEUE_FLAG_NONE,
            NodeMask: 0,
        };
        let queue: Queue = unsafe { device.CreateCommandQueue(&queue_desc) }
            .map_err(|e| BackendError::CommandQueueCreation(e).with_device_reason(&device))?;

        let backend = Self::new_with_srv_capacity(&device, &queue, capacity)?;
        Ok((backend, device, queue))
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    pub fn queue(&self) -> &Queue {
        &self.queue
    }

    pub fn record_frame<T>(
        &mut self,
        record: impl FnOnce(&mut Self) -> Result<T, BackendError>,
    ) -> Result<T, BackendError> {
        if self.sync.batching {
            return record(self);
        }
        self.pipeline.begin_stats();
        self.sync.batching = true;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| record(self)));
        self.sync.batching = false;
        self.pipeline.finish_stats();
        let flushed = self.sync.flush(&self.queue);
        match result {
            Ok(output) => flushed.and(output),
            Err(payload) => std::panic::resume_unwind(payload),
        }
    }

    pub fn sync(&self) -> &FrameSync {
        &self.sync
    }

    pub fn sync_mut(&mut self) -> &mut FrameSync {
        &mut self.sync
    }

    pub fn upload_atlas(
        &mut self,
        pixels: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), BackendError> {
        self.pipeline
            .upload_atlas(&mut self.sync, pixels, width, height)
            .map_err(|e| e.with_device_reason(&self.device))
    }

    pub fn add_host_texture(
        &mut self,
        id: TextureId,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), BackendError> {
        self.pipeline
            .add_host_texture(&mut self.sync, id, rgba, width, height)
            .map_err(|e| e.with_device_reason(&self.device))
    }

    pub fn remove_texture(&mut self, id: TextureId) -> Result<bool, BackendError> {
        self.pipeline.remove_texture(&self.sync, id)
    }

    pub fn add_gpu_texture(
        &mut self,
        id: TextureId,
        resource: &ID3D12Resource,
    ) -> Result<(), BackendError> {
        self.pipeline
            .add_gpu_texture(&mut self.sync, id, resource)
            .map_err(|e| e.with_device_reason(&self.device))
    }

    pub fn set_scale_factor(&mut self, scale: f32) -> Result<(), BackendError> {
        if !scale.is_finite() || scale <= 0. || scale > 8. {
            return Err(BackendError::InvalidTextureData(
                "invalid pixel density".into(),
            ));
        }
        self.scale_factor = scale;
        Ok(())
    }
    pub fn scale_factor(&self) -> f32 {
        self.scale_factor
    }

    pub fn upload_strategy(&self) -> UploadStrategy {
        UploadStrategy::PersistentMapped
    }
    pub fn stats(&self) -> RenderStats {
        self.pipeline.stats()
    }
    pub fn reserve_upload_capacity(&mut self, bytes: u64) -> Result<(), BackendError> {
        self.pipeline.reserve_upload_capacity(bytes)
    }
    pub fn set_upload_capacity(&mut self, bytes: u64) -> Result<(), BackendError> {
        self.pipeline.set_upload_capacity(bytes)
    }
    pub fn trim_upload_pool(&mut self) {
        self.pipeline.trim_upload_pool();
    }

    pub fn set_draw_optimization(&mut self, options: DrawOptimization) {
        self.pipeline.set_draw_optimization(options);
    }
    pub fn draw_optimization(&self) -> DrawOptimization {
        self.pipeline.draw_optimization()
    }
    pub fn set_alpha_mode(&mut self, mode: AlphaMode) {
        self.pipeline.set_alpha_mode(mode);
    }
    pub fn alpha_mode(&self) -> AlphaMode {
        self.pipeline.alpha_mode()
    }
    pub fn set_texture_sampling(
        &mut self,
        id: TextureId,
        mode: TextureSampling,
    ) -> Result<(), BackendError> {
        self.pipeline.set_texture_sampling(id, mode)
    }
    pub fn texture_sampling(&self, id: TextureId) -> TextureSampling {
        self.pipeline.texture_sampling(id)
    }
    pub fn set_texture_alpha_mode(
        &mut self,
        id: TextureId,
        mode: AlphaMode,
    ) -> Result<(), BackendError> {
        self.pipeline.set_texture_alpha_mode(id, mode)
    }
    pub fn set_sample_count(&mut self, samples: u32) -> Result<(), BackendError> {
        self.sync.completed_value()?;
        self.pipeline
            .ensure_raster(samples, TargetFormat::rgba8(self.color_mode))
            .map_err(|e| e.with_device_reason(&self.device))?;
        self.sample_count = samples;
        Ok(())
    }
    pub fn sample_count(&self) -> u32 {
        self.sample_count
    }
    #[cfg(feature = "shader-reload")]
    pub fn shader_sources() -> (&'static str, &'static str) {
        (
            tacita_shaders::VERTEX_SHADER_SOURCE,
            tacita_shaders::PIXEL_SHADER_SOURCE,
        )
    }
    #[cfg(feature = "shader-reload")]
    pub fn reload_shaders(&mut self, vertex: &str, pixel: &str) -> Result<(), BackendError> {
        self.sync.completed_value()?;
        self.pipeline
            .reload_shaders(&self.sync, vertex, pixel)
            .map_err(|e| e.with_device_reason(&self.device))
    }
    pub fn set_color_mode(&mut self, mode: ColorMode) {
        self.color_mode = mode;
    }
    pub fn color_mode(&self) -> ColorMode {
        self.color_mode
    }
    pub fn upload_color_font_atlas(
        &mut self,
        font: &tacita::font::Font,
    ) -> Result<(), BackendError> {
        let Some(id) = font.color_atlas_texture() else {
            return Ok(());
        };
        let (rgba, w, h) = font.color_atlas_pixels();
        if rgba.is_empty() {
            return Ok(());
        }
        let encoding = if self.color_mode == ColorMode::Srgb {
            TextureEncoding::Srgb
        } else {
            TextureEncoding::Linear
        };
        self.pipeline
            .upload_host(&mut self.sync, id, rgba, [w, h], encoding, true)
            .map_err(|e| e.with_device_reason(&self.device))
    }
    pub fn add_host_texture_encoded(
        &mut self,
        id: TextureId,
        rgba: &[u8],
        width: u32,
        height: u32,
        encoding: TextureEncoding,
    ) -> Result<(), BackendError> {
        self.pipeline
            .add_host_texture_encoded(&mut self.sync, id, rgba, width, height, encoding)
            .map_err(|e| e.with_device_reason(&self.device))
    }

    pub fn render(
        &mut self,
        draw_data: &DrawData,
        target: &ID3D12Resource,
        rtv: D3D12_CPU_DESCRIPTOR_HANDLE,
        viewport_size: [f32; 2],
    ) -> Result<(), BackendError> {
        self.render_to_view(draw_data, target, rtv, None, viewport_size)
    }

    pub fn render_with_format(
        &mut self,
        draw_data: &DrawData,
        target: &ID3D12Resource,
        rtv: D3D12_CPU_DESCRIPTOR_HANDLE,
        view_format: DXGI_FORMAT,
        viewport_size: [f32; 2],
    ) -> Result<(), BackendError> {
        self.render_to_view(draw_data, target, rtv, Some(view_format), viewport_size)
    }

    fn render_to_view(
        &mut self,
        draw_data: &DrawData,
        target: &ID3D12Resource,
        rtv: D3D12_CPU_DESCRIPTOR_HANDLE,
        view_format: Option<DXGI_FORMAT>,
        viewport_size: [f32; 2],
    ) -> Result<(), BackendError> {
        use windows::Win32::Graphics::Direct3D12::{
            D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        };
        let desc = unsafe { target.GetDesc() };
        let view = view_format.unwrap_or_else(|| TargetFormat::infer(desc.Format, self.color_mode));
        let target_format = TargetFormat::resolve(desc.Format, view, self.color_mode)?;
        if rtv.ptr == 0
            || desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
            || !desc.Flags.contains(D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)
            || desc.DepthOrArraySize != 1
            || desc.MipLevels != 1
        {
            return Err(BackendError::InvalidTextureData(
                "rendering requires a non-null RTV and a single-mip, single-layer 2D render target"
                    .into(),
            ));
        }
        if desc.SampleDesc.Count != self.sample_count || desc.SampleDesc.Quality != 0 {
            return Err(BackendError::InvalidTextureData(format!(
                "render target uses {} samples at quality {}, expected {} at quality 0",
                desc.SampleDesc.Count, desc.SampleDesc.Quality, self.sample_count
            )));
        }
        let size = [desc.Width as u32, desc.Height];
        if viewport_size
            .iter()
            .zip(size)
            .any(|(&v, limit)| !v.is_finite() || v < 0. || v > limit as f32)
        {
            return Err(BackendError::InvalidTextureData(
                "viewport outside render target".into(),
            ));
        }
        let mut owner: Option<Device> = None;
        unsafe { target.GetDevice(&mut owner) }
            .map_err(|e| BackendError::TextureCreation(e).with_device_reason(&self.device))?;
        if owner.as_ref() != Some(&self.device) {
            return Err(BackendError::InvalidTextureData(
                "render target device mismatch".into(),
            ));
        }
        self.pipeline
            .render(
                &mut self.sync,
                draw_data,
                rtv,
                viewport_size,
                pipeline::RenderOptions {
                    target_format,
                    attachment_size: Some(size),
                    scale_factor: self.scale_factor,
                    sample_count: self.sample_count,
                    ..Default::default()
                },
            )
            .map_err(|e| e.with_device_reason(&self.device))?;
        if !self.sync.pending.is_empty() {
            self.pipeline
                .retain_target(target, self.sync.retirement_fence());
        }
        Ok(())
    }

    pub fn retirement_queue_len(&self) -> usize {
        self.pipeline.retirement_queue_len()
    }

    pub fn full_idle_wait_count(&self) -> u64 {
        self.pipeline.full_idle_wait_count()
    }
}

impl Drop for D3d12Backend {
    fn drop(&mut self) {
        let _ = self.sync.flush(&self.queue);
        let _ = self.sync.wait(self.sync.last_signaled_value());
    }
}

pub(crate) fn record_transition_barrier(
    list: &ID3D12GraphicsCommandList,
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_RESOURCE_BARRIER, D3D12_RESOURCE_BARRIER_0, D3D12_RESOURCE_BARRIER_FLAG_NONE,
        D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, D3D12_RESOURCE_TRANSITION_BARRIER,
    };
    let barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: std::mem::ManuallyDrop::new(Some(resource.clone())),
                Subresource: 0,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    };
    unsafe {
        list.ResourceBarrier(std::slice::from_ref(&barrier));
        let transition = std::mem::ManuallyDrop::into_inner(barrier.Anonymous.Transition);
        drop(std::mem::ManuallyDrop::into_inner(transition.pResource));
    }
}

pub(crate) fn expect_resource(
    resource: Option<ID3D12Resource>,
    error: impl FnOnce(windows::core::Error) -> BackendError,
) -> Result<ID3D12Resource, BackendError> {
    resource.ok_or_else(|| {
        error(windows::core::Error::from_hresult(
            windows::Win32::Foundation::E_UNEXPECTED,
        ))
    })
}

use std::collections::{HashMap, VecDeque};

use tacita::draw::TextureId;
use windows::Win32::Graphics::Direct3D12::{
    ID3D12CommandAllocator, ID3D12DescriptorHeap, ID3D12GraphicsCommandList, ID3D12Resource,
    D3D12_CPU_DESCRIPTOR_HANDLE, D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
    D3D12_DESCRIPTOR_HEAP_DESC, D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
    D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, D3D12_GPU_DESCRIPTOR_HANDLE, D3D12_HEAP_FLAG_NONE,
    D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_NONE,
    D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
    D3D12_SHADER_RESOURCE_VIEW_DESC, D3D12_SHADER_RESOURCE_VIEW_DESC_0,
    D3D12_SRV_DIMENSION_TEXTURE2D, D3D12_TEX2D_SRV, D3D12_TEXTURE_COPY_LOCATION,
    D3D12_TEXTURE_COPY_LOCATION_0, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
    D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_LAYOUT_UNKNOWN,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};

use crate::pipeline::{Retired, RetiredKind};
use crate::{expect_resource, record_transition_barrier, BackendError, Device, FrameSync, Queue};

const FIRST_HOST_SLOT: u32 = 1;

struct Texture {
    resource: ID3D12Resource,
    width: u32,
    height: u32,
}

struct HostTexture {
    color: Option<Box<(crate::TextureEncoding, tacita::rendering::AtlasCache)>>,
    _texture: Texture,
    slot: u32,
}

pub(crate) struct UploadContext<'a> {
    pub(crate) device: &'a Device,
    pub(crate) queue: &'a Queue,
    pub(crate) sync: &'a mut FrameSync,
    pub(crate) transfers: &'a mut crate::pipeline::TransferPool,
    pub(crate) retired: &'a mut VecDeque<Retired>,
}

impl UploadContext<'_> {
    fn retire_recording(
        &mut self,
        allocator: ID3D12CommandAllocator,
        list: ID3D12GraphicsCommandList,
    ) {
        self.retired.push_back(Retired {
            fence: self.sync.retirement_fence(),
            kind: RetiredKind::CommandRecording(allocator, list),
        });
    }

    fn retire_texture_slot(&mut self, resource: ID3D12Resource, slot: u32) {
        self.retired.push_back(Retired {
            fence: self.sync.retirement_fence(),
            kind: RetiredKind::TextureSlot(resource, slot),
        });
    }
}

pub(crate) struct TextureSet {
    heap: ID3D12DescriptorHeap,
    capacity: u32,
    descriptor_size: u32,
    cpu_start: D3D12_CPU_DESCRIPTOR_HANDLE,
    gpu_start: D3D12_GPU_DESCRIPTOR_HANDLE,
    atlas: Texture,
    coverage: tacita::rendering::AtlasCache,
    atlas_slot: u32,
    host: HashMap<u64, HostTexture>,
    free_slots: Vec<u32>,
    next_fresh_slot: u32,
}

impl TextureSet {
    pub(crate) fn remove(&mut self, id: TextureId) -> Option<(ID3D12Resource, u32)> {
        self.host
            .remove(&id.0)
            .map(|t| (t._texture.resource, t.slot))
    }

    pub(crate) fn resource_for(&self, id: TextureId) -> Option<&ID3D12Resource> {
        if id.0 < 2 {
            Some(&self.atlas.resource)
        } else {
            self.host.get(&id.0).map(|t| &t._texture.resource)
        }
    }
    pub(crate) fn size_for(&self, id: TextureId) -> Option<[u32; 2]> {
        let t = if id.0 < 2 {
            &self.atlas
        } else {
            &self.host.get(&id.0)?._texture
        };
        Some([t.width, t.height])
    }
    pub(crate) fn add_gpu_texture(
        &mut self,
        ctx: &mut UploadContext,
        id: TextureId,
        resource: &ID3D12Resource,
    ) -> Result<(), BackendError> {
        if id.0 < 2 {
            return Err(BackendError::ReservedTextureId(id.0));
        }
        let desc = unsafe { resource.GetDesc() };
        if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
            || desc.Width == 0
            || desc.Width > 16384
            || desc.Height == 0
            || desc.Height > 16384
            || desc.SampleDesc.Count != 1
            || desc.DepthOrArraySize != 1
            || desc.MipLevels != 1
            || desc.Flags.0
                & windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE.0
                != 0
            || !matches!(
                desc.Format,
                DXGI_FORMAT_R8G8B8A8_UNORM
                    | windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM
                    | windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
                    | windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
            )
        {
            return Err(BackendError::InvalidTextureData(
                "GPU texture must be sampleable single-mip RGBA8/BGRA8 UNORM".into(),
            ));
        }
        let mut owner: Option<Device> = None;
        unsafe { resource.GetDevice(&mut owner) }.map_err(BackendError::TextureCreation)?;
        if owner.as_ref() != Some(ctx.device) {
            return Err(BackendError::InvalidTextureData(
                "GPU texture belongs to another device".into(),
            ));
        }
        let slot = self.take_slot()?;
        self.create_srv(ctx.device, resource, slot);
        let texture = Texture {
            resource: resource.clone(),
            width: desc.Width as u32,
            height: desc.Height,
        };
        if let Some(old) = self.host.insert(
            id.0,
            HostTexture {
                color: None,
                _texture: texture,
                slot,
            },
        ) {
            ctx.retire_texture_slot(old._texture.resource, old.slot);
        }
        Ok(())
    }

    pub(crate) fn new(ctx: &mut UploadContext, capacity: u32) -> Result<Self, BackendError> {
        let desc = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: capacity,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 0,
        };
        let heap: ID3D12DescriptorHeap = unsafe { ctx.device.CreateDescriptorHeap(&desc) }
            .map_err(BackendError::DescriptorHeapCreation)?;
        let descriptor_size = unsafe {
            ctx.device
                .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
        };
        let cpu_start = unsafe { heap.GetCPUDescriptorHandleForHeapStart() };
        let gpu_start = unsafe { heap.GetGPUDescriptorHandleForHeapStart() };

        let white = [255u8];
        let atlas = upload_texture(
            ctx,
            None,
            &white,
            [0, 0, 1, 1],
            crate::TextureEncoding::Linear,
        )?;
        let set = Self {
            heap,
            capacity,
            descriptor_size,
            cpu_start,
            gpu_start,
            atlas,
            coverage: Default::default(),
            atlas_slot: 0,
            host: HashMap::new(),
            free_slots: Vec::new(),
            next_fresh_slot: FIRST_HOST_SLOT,
        };
        set.create_srv(ctx.device, &set.atlas.resource, set.atlas_slot);
        Ok(set)
    }

    pub(crate) fn heap(&self) -> &ID3D12DescriptorHeap {
        &self.heap
    }

    fn take_slot(&mut self) -> Result<u32, BackendError> {
        if let Some(slot) = self.free_slots.pop() {
            return Ok(slot);
        }
        if self.next_fresh_slot >= self.capacity {
            return Err(BackendError::DescriptorHeapExhausted(self.capacity));
        }
        let slot = self.next_fresh_slot;
        self.next_fresh_slot += 1;
        Ok(slot)
    }

    pub(crate) fn return_slot(&mut self, slot: u32) {
        self.free_slots.push(slot);
    }

    pub(crate) fn srv_for(&self, id: TextureId) -> Option<D3D12_GPU_DESCRIPTOR_HANDLE> {
        match id {
            TextureId::FONT | TextureId::WHITE => Some(self.gpu_handle(self.atlas_slot)),
            _ => self.host.get(&id.0).map(|t| self.gpu_handle(t.slot)),
        }
    }

    pub(crate) fn upload_atlas(
        &mut self,
        ctx: &mut UploadContext,
        pixels: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), BackendError> {
        let expected = pixel_count(width, height)?;
        if pixels.len() != expected {
            return Err(BackendError::InvalidTextureData(format!(
                "atlas pixel data is {} bytes, expected width * height = \
                 {width} * {height} = {expected}",
                pixels.len()
            )));
        }
        let mut coverage = std::mem::take(&mut self.coverage);
        let result = coverage.update_native(pixels, [width, height], |region, rgba| {
            if self.atlas.width == width && self.atlas.height == height {
                upload_texture(
                    ctx,
                    Some(&self.atlas),
                    rgba,
                    region,
                    crate::TextureEncoding::Linear,
                )?;
                return Ok(());
            }
            let slot = self.take_slot()?;
            let atlas =
                match upload_texture(ctx, None, rgba, region, crate::TextureEncoding::Linear) {
                    Ok(atlas) => atlas,
                    Err(e) => {
                        self.free_slots.push(slot);
                        return Err(e);
                    }
                };
            self.create_srv(ctx.device, &atlas.resource, slot);
            let old = std::mem::replace(&mut self.atlas, atlas);
            let old_slot = std::mem::replace(&mut self.atlas_slot, slot);
            ctx.retire_texture_slot(old.resource, old_slot);
            Ok(())
        });
        self.coverage = coverage;
        result
    }

    pub(crate) fn upload_color_atlas(
        &mut self,
        ctx: &mut UploadContext,
        id: TextureId,
        rgba: &[u8],
        size: [u32; 2],
        encoding: crate::TextureEncoding,
    ) -> Result<(), BackendError> {
        if let Some(host) = self.host.get_mut(&id.0) {
            if let Some((_, cache)) = host.color.as_deref_mut().filter(|(mode, _)| {
                *mode == encoding && size == [host._texture.width, host._texture.height]
            }) {
                return cache.update(rgba, size, |region, data| {
                    upload_texture(ctx, Some(&host._texture), data, region, encoding).map(|_| ())
                });
            }
        }
        self.add_host_texture_encoded(ctx, id, rgba, size[0], size[1], encoding)?;
        self.host.get_mut(&id.0).unwrap().color = Some(Box::new((
            encoding,
            tacita::rendering::AtlasCache::from_rgba(rgba, size),
        )));
        Ok(())
    }

    pub(crate) fn add_host_texture_encoded(
        &mut self,
        ctx: &mut UploadContext,
        id: TextureId,
        rgba: &[u8],
        width: u32,
        height: u32,
        encoding: crate::TextureEncoding,
    ) -> Result<(), BackendError> {
        if id == TextureId::FONT || id == TextureId::WHITE {
            return Err(BackendError::ReservedTextureId(id.0));
        }
        let expected = pixel_count(width, height)? * 4;
        if rgba.len() != expected {
            return Err(BackendError::InvalidTextureData(format!(
                "host texture data is {} bytes, expected width * height * 4 = \
                 {width} * {height} * 4 = {expected}",
                rgba.len()
            )));
        }
        let slot = self.take_slot()?;
        let texture = match upload_texture(ctx, None, rgba, [0, 0, width, height], encoding) {
            Ok(texture) => texture,
            Err(e) => {
                self.free_slots.push(slot);
                return Err(e);
            }
        };
        self.create_srv(ctx.device, &texture.resource, slot);
        if let Some(old) = self.host.insert(
            id.0,
            HostTexture {
                color: None,
                _texture: texture,
                slot,
            },
        ) {
            ctx.retire_texture_slot(old._texture.resource, old.slot);
        }
        Ok(())
    }

    fn create_srv(&self, device: &Device, resource: &ID3D12Resource, slot: u32) {
        let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: unsafe { resource.GetDesc() }.Format,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV {
                    MostDetailedMip: 0,
                    MipLevels: 1,
                    PlaneSlice: 0,
                    ResourceMinLODClamp: 0.0,
                },
            },
        };
        unsafe { device.CreateShaderResourceView(resource, Some(&desc), self.cpu_handle(slot)) };
    }

    fn cpu_handle(&self, slot: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: self.cpu_start.ptr + (slot * self.descriptor_size) as usize,
        }
    }

    fn gpu_handle(&self, slot: u32) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        D3D12_GPU_DESCRIPTOR_HANDLE {
            ptr: self.gpu_start.ptr + (slot * self.descriptor_size) as u64,
        }
    }
}

fn upload_texture(
    ctx: &mut UploadContext,
    existing: Option<&Texture>,
    rgba: &[u8],
    [x, y, width, height]: [u32; 4],
    encoding: crate::TextureEncoding,
) -> Result<Texture, BackendError> {
    let texture = match existing {
        Some(texture) => texture.resource.clone(),
        None => create_texture_resource(
            ctx.device,
            width,
            height,
            encoding,
            rgba.len() == width as usize * height as usize,
        )?,
    };

    let mut desc = unsafe { texture.GetDesc() };
    let size = [desc.Width as u32, desc.Height];
    desc.Width = u64::from(width);
    desc.Height = height;
    let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
    let mut rows = 0;
    let mut row_bytes = 0;
    let mut total_bytes = 0;
    unsafe {
        ctx.device.GetCopyableFootprints(
            &desc,
            0,
            1,
            0,
            Some(&mut footprint),
            Some(&mut rows),
            Some(&mut row_bytes),
            Some(&mut total_bytes),
        );
    }
    if total_bytes == u64::MAX
        || rows != height
        || row_bytes
            != u64::from(width)
                * if desc.Format == windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8_UNORM {
                    1
                } else {
                    4
                }
        || row_bytes * u64::from(rows) != rgba.len() as u64
    {
        return Err(BackendError::InvalidTextureData(
            "incompatible texture upload footprint".into(),
        ));
    }
    let row_pitch = footprint.Footprint.RowPitch as usize;
    let (allocator, list) = ctx.transfers.acquire(ctx.device)?;
    let (page, offset) =
        ctx.transfers
            .stage(ctx.device, total_bytes, ctx.sync.retirement_fence())?;
    footprint.Offset += offset;
    let staging = &page.ring;
    unsafe {
        for (row, bytes) in rgba.chunks_exact(row_bytes as usize).enumerate() {
            std::ptr::copy_nonoverlapping(
                bytes.as_ptr(),
                staging
                    .mapped
                    .add(footprint.Offset as usize + row * row_pitch),
                bytes.len(),
            );
        }

        if existing.is_some() {
            record_transition_barrier(
                &list,
                &texture,
                D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_COPY_DEST,
            );
        }
        let dst = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::ManuallyDrop::new(Some(texture.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: 0,
            },
        };
        let src = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::ManuallyDrop::new(Some(staging.buffer.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: footprint,
            },
        };
        list.CopyTextureRegion(&dst, x, y, 0, &src, None);
        drop(std::mem::ManuallyDrop::into_inner(dst.pResource));
        drop(std::mem::ManuallyDrop::into_inner(src.pResource));

        record_transition_barrier(
            &list,
            &texture,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
        );
        list.Close()
            .map_err(|e| BackendError::CommandRecording("command list close", e))?;
    }
    page.fence = ctx.sync.submit(ctx.queue, list.clone().into())?;
    ctx.transfers.pending_bytes += rgba.len() as u64;
    ctx.retire_recording(allocator, list);
    Ok(Texture {
        resource: texture,
        width: size[0],
        height: size[1],
    })
}

fn create_texture_resource(
    device: &Device,
    width: u32,
    height: u32,
    encoding: crate::TextureEncoding,
    coverage: bool,
) -> Result<ID3D12Resource, BackendError> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: width as u64,
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: if coverage {
            windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8_UNORM
        } else if encoding == crate::TextureEncoding::Srgb {
            windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
        } else {
            DXGI_FORMAT_R8G8B8A8_UNORM
        },
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: D3D12_RESOURCE_FLAG_NONE,
    };
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let mut texture: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_COPY_DEST,
            None,
            &mut texture,
        )
    }
    .map_err(BackendError::TextureCreation)?;
    expect_resource(texture, BackendError::TextureCreation)
}

fn pixel_count(width: u32, height: u32) -> Result<usize, BackendError> {
    use windows::Win32::Graphics::Direct3D12::D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION as MAX;
    if !(1..=MAX).contains(&width) || !(1..=MAX).contains(&height) {
        return Err(BackendError::InvalidTextureData(
            "invalid texture dimensions".into(),
        ));
    }
    Ok(width as usize * height as usize)
}

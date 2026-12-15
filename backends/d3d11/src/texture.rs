use std::collections::HashMap;

use tacita::draw::TextureId;
use windows::Win32::Foundation::E_UNEXPECTED;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11ShaderResourceView, ID3D11Texture2D,
    D3D11_BIND_SHADER_RESOURCE, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_IMMUTABLE,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};

use crate::BackendError;

struct Texture {
    color: Option<Box<(crate::TextureEncoding, tacita::rendering::AtlasCache)>>,
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    width: u32,
    height: u32,
}

fn create_texture(
    device: &ID3D11Device,
    rgba: &[u8],
    width: u32,
    height: u32,
    usage: D3D11_USAGE,
    encoding: crate::TextureEncoding,
) -> Result<Texture, BackendError> {
    let coverage = rgba.len() == width as usize * height as usize;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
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
        Usage: usage,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: rgba.as_ptr().cast(),
        SysMemPitch: if coverage { width } else { width * 4 },
        SysMemSlicePitch: 0,
    };
    let mut texture = None;
    unsafe { device.CreateTexture2D(&desc, Some(&data), Some(&mut texture)) }
        .map_err(BackendError::TextureCreation)?;
    let texture = texture.ok_or_else(|| {
        BackendError::TextureCreation(windows::core::Error::from_hresult(E_UNEXPECTED))
    })?;

    let mut srv = None;
    unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut srv)) }
        .map_err(|e| BackendError::StateCreation("shader resource view", e))?;
    let srv = srv.ok_or_else(|| {
        BackendError::StateCreation(
            "shader resource view",
            windows::core::Error::from_hresult(E_UNEXPECTED),
        )
    })?;

    Ok(Texture {
        color: None,
        texture,
        srv,
        width,
        height,
    })
}

fn update_region(
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    [x, y, w, h]: [u32; 4],
    rgba: &[u8],
) {
    let region = windows::Win32::Graphics::Direct3D11::D3D11_BOX {
        left: x,
        top: y,
        front: 0,
        right: x + w,
        bottom: y + h,
        back: 1,
    };
    unsafe {
        context.UpdateSubresource(
            texture,
            0,
            Some(&region),
            rgba.as_ptr().cast(),
            (rgba.len() / h as usize) as u32,
            0,
        );
    }
}

pub(crate) struct TextureSet {
    pub(crate) pending_bytes: u64,
    atlas: Texture,
    coverage: tacita::rendering::AtlasCache,
    host: HashMap<u64, Texture>,
}

impl TextureSet {
    pub(crate) fn resource_for(&self, id: TextureId) -> Option<&ID3D11Texture2D> {
        if id.0 < 2 {
            Some(&self.atlas.texture)
        } else {
            self.host.get(&id.0).map(|t| &t.texture)
        }
    }
    pub(crate) fn size_for(&self, id: TextureId) -> Option<[u32; 2]> {
        let t = if id.0 < 2 {
            &self.atlas
        } else {
            self.host.get(&id.0)?
        };
        Some([t.width, t.height])
    }
    pub(crate) fn add_gpu_texture(
        &mut self,
        device: &ID3D11Device,
        id: TextureId,
        texture: &ID3D11Texture2D,
    ) -> Result<(), BackendError> {
        if id.0 < 2 {
            return Err(BackendError::ReservedTextureId(id.0));
        }
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            texture.GetDesc(&mut desc);
        }
        if desc.Width == 0
            || desc.Height == 0
            || desc.SampleDesc.Count != 1
            || desc.ArraySize != 1
            || desc.MipLevels != 1
            || desc.BindFlags & D3D11_BIND_SHADER_RESOURCE.0 as u32 == 0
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
        let owner: ID3D11Device =
            unsafe { texture.GetDevice() }.map_err(BackendError::TextureCreation)?;
        if owner != *device {
            return Err(BackendError::InvalidTextureData(
                "GPU texture belongs to another device".into(),
            ));
        }
        let mut srv = None;
        unsafe { device.CreateShaderResourceView(texture, None, Some(&mut srv)) }
            .map_err(|e| BackendError::StateCreation("GPU texture SRV", e))?;
        self.host.insert(
            id.0,
            Texture {
                color: None,
                texture: texture.clone(),
                srv: crate::compositor::required(srv)?,
                width: desc.Width,
                height: desc.Height,
            },
        );
        Ok(())
    }

    pub(crate) fn new(device: &ID3D11Device) -> Result<Self, BackendError> {
        let atlas = create_texture(
            device,
            &[255],
            1,
            1,
            D3D11_USAGE_DEFAULT,
            crate::TextureEncoding::Linear,
        )?;
        Ok(Self {
            atlas,
            coverage: Default::default(),
            pending_bytes: 0,
            host: HashMap::new(),
        })
    }

    pub(crate) fn upload_atlas(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        pixels: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), BackendError> {
        let expected = width as usize * height as usize;
        if width == 0 || height == 0 || pixels.len() != expected {
            return Err(BackendError::InvalidTextureData(format!(
                "atlas pixel data is {} bytes, expected width * height = \
                 {width} * {height} = {expected}",
                pixels.len()
            )));
        }
        self.coverage
            .update_native(pixels, [width, height], |region, rgba| {
                if self.atlas.width == width && self.atlas.height == height {
                    update_region(context, &self.atlas.texture, region, rgba);
                } else {
                    self.atlas = create_texture(
                        device,
                        rgba,
                        width,
                        height,
                        D3D11_USAGE_DEFAULT,
                        crate::TextureEncoding::Linear,
                    )?;
                }
                self.pending_bytes += rgba.len() as u64;
                Ok(())
            })
    }

    pub(crate) fn upload_color_atlas(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        id: TextureId,
        rgba: &[u8],
        size: [u32; 2],
        encoding: crate::TextureEncoding,
    ) -> Result<(), BackendError> {
        if id == TextureId::FONT || id == TextureId::WHITE {
            return Err(BackendError::ReservedTextureId(id.0));
        }
        if let Some(host) = self.host.get_mut(&id.0) {
            if let Some((_, cache)) = host
                .color
                .as_deref_mut()
                .filter(|(mode, _)| *mode == encoding && size == [host.width, host.height])
            {
                return cache.update(rgba, size, |region, data| {
                    update_region(context, &host.texture, region, data);
                    self.pending_bytes += data.len() as u64;
                    Ok(())
                });
            }
        }
        let mut texture = create_texture(
            device,
            rgba,
            size[0],
            size[1],
            D3D11_USAGE_DEFAULT,
            encoding,
        )?;
        texture.color = Some(Box::new((
            encoding,
            tacita::rendering::AtlasCache::from_rgba(rgba, size),
        )));
        self.pending_bytes += rgba.len() as u64;
        self.host.insert(id.0, texture);
        Ok(())
    }

    pub(crate) fn add_host_texture(
        &mut self,
        device: &ID3D11Device,
        id: TextureId,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), BackendError> {
        self.add_host_texture_encoded(
            device,
            id,
            rgba,
            width,
            height,
            crate::TextureEncoding::Linear,
        )
    }
    pub(crate) fn add_host_texture_encoded(
        &mut self,
        device: &ID3D11Device,
        id: TextureId,
        rgba: &[u8],
        width: u32,
        height: u32,
        encoding: crate::TextureEncoding,
    ) -> Result<(), BackendError> {
        if id == TextureId::FONT || id == TextureId::WHITE {
            return Err(BackendError::ReservedTextureId(id.0));
        }
        let expected = width as usize * height as usize * 4;
        if width == 0 || height == 0 || rgba.len() != expected {
            return Err(BackendError::InvalidTextureData(format!(
                "host texture data is {} bytes, expected width * height * 4 = \
                 {width} * {height} * 4 = {expected}",
                rgba.len()
            )));
        }
        let texture = create_texture(device, rgba, width, height, D3D11_USAGE_IMMUTABLE, encoding)?;
        self.pending_bytes += rgba.len() as u64;
        self.host.insert(id.0, texture);
        Ok(())
    }

    pub(crate) fn srv_for(&self, id: TextureId) -> Option<&ID3D11ShaderResourceView> {
        match id {
            TextureId::FONT | TextureId::WHITE => Some(&self.atlas.srv),
            _ => self.host.get(&id.0).map(|t| &t.srv),
        }
    }
}

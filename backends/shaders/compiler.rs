use windows::core::PCSTR;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;

pub const VERTEX_SHADER_SOURCE: &str = include_str!("gui.vert.hlsl");

pub const PIXEL_SHADER_SOURCE: &str = concat!(
    include_str!("blue_noise.hlsl"),
    include_str!("gui.frag.hlsl"),
    include_str!("surface.hlsl")
);

pub fn vertex(source: &str, managed: bool) -> Result<[Vec<u8>; 2], String> {
    let source = format!("#define GUI_MANAGED_SRGB {}\n{source}", u8::from(managed));
    Ok([
        compile(&source, c"main", c"vs_4_0")?,
        compile(&source, c"quad_main", c"vs_4_0")?,
    ])
}

pub fn pixel(source: &str, managed: bool) -> Result<Vec<u8>, String> {
    let source = format!("#define GUI_MANAGED_SRGB {}\n{source}", u8::from(managed));
    compile(&source, c"main", c"ps_4_0")
}

#[cfg(test)]
thread_local! {
    pub static COMPILES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn compile(
    source: &str,
    entry: &std::ffi::CStr,
    target: &std::ffi::CStr,
) -> Result<Vec<u8>, String> {
    #[cfg(test)]
    COMPILES.set(COMPILES.get() + 1);
    let mut blob = None;
    let mut errors = None;
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR::from_raw(entry.as_ptr().cast()),
            PCSTR::from_raw(target.as_ptr().cast()),
            0,
            0,
            &mut blob,
            Some(&mut errors),
        )
    };
    result.map_err(|e| {
        let detail = shader_error_text(errors);
        if detail.is_empty() {
            e.to_string()
        } else {
            detail
        }
    })?;
    let blob = blob.ok_or("D3DCompile succeeded without a blob")?;
    let bytes = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    };
    Ok(bytes.to_vec())
}

fn shader_error_text(errors: Option<ID3DBlob>) -> String {
    let Some(blob) = errors else {
        return String::new();
    };
    unsafe {
        let ptr = blob.GetBufferPointer().cast::<u8>();
        let len = blob.GetBufferSize();
        if ptr.is_null() || len == 0 {
            return String::new();
        }
        let bytes = std::slice::from_raw_parts(ptr, len);
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(len);
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    }
}

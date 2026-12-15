use windows::Win32::Graphics::Direct3D::ID3DBlob;

pub(crate) fn error_blob_text(errors: Option<ID3DBlob>) -> String {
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

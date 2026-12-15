use super::*;

pub(super) fn vertex(device: &Device, bytes: &[u8]) -> Result<ID3D11VertexShader, BackendError> {
    let mut shader = None;
    unsafe { device.CreateVertexShader(bytes, None, Some(&mut shader)) }
        .map_err(|e| BackendError::StateCreation("vertex shader", e))?;
    compositor::required(shader)
}

pub(super) fn pixel(device: &Device, bytes: &[u8]) -> Result<ID3D11PixelShader, BackendError> {
    let mut shader = None;
    unsafe { device.CreatePixelShader(bytes, None, Some(&mut shader)) }
        .map_err(|e| BackendError::StateCreation("pixel shader", e))?;
    compositor::required(shader)
}

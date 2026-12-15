use std::error::Error;
use std::sync::mpsc;
use std::time::Duration;
use tacita::draw::{DrawData, TextureId};
use tacita_d3d12::{BackendError, D3d12Backend, Device, FrameSync, OffscreenTarget, Queue};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::{
    D3D12CreateDevice, ID3D12Device5, D3D12_COMMAND_QUEUE_DESC,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, IDXGIAdapter, IDXGIFactory4};

#[test]
fn removal_wakes_waiters_and_preserves_pending_retirements() {
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(Default::default()) }.unwrap();
    let warp: IDXGIAdapter = unsafe { factory.EnumWarpAdapter() }.unwrap();
    let mut device: Option<Device> = None;
    unsafe { D3D12CreateDevice(&warp, D3D_FEATURE_LEVEL_11_0, &mut device) }.unwrap();
    let device = device.unwrap();
    let control: ID3D12Device5 = device.cast().unwrap();
    let queue: Queue =
        unsafe { device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()) }.unwrap();
    let mut backend = D3d12Backend::new(&device, &queue).unwrap();
    assert!(matches!(
        backend.add_host_texture(TextureId::WHITE, &[255; 4], 1, 1),
        Err(BackendError::ReservedTextureId(_))
    ));
    let target = OffscreenTarget::new(&device, 4, 4).unwrap();
    backend
        .add_host_texture(TextureId(2), &[255; 4], 1, 1)
        .unwrap();
    let pending = backend.retirement_queue_len();
    assert!(pending > 0);
    let last = backend.sync().last_signaled_value();
    backend.sync().wait(last).unwrap();

    let other = device.clone();
    let (ready, started) = mpsc::sync_channel(0);
    let (done, result) = mpsc::channel();
    let waiter = std::thread::spawn(move || {
        let sync = FrameSync::new(&other).unwrap();
        ready.send(()).unwrap();
        done.send(sync.wait(1)).unwrap();
    });
    started.recv().unwrap();
    assert!(matches!(
        result.recv_timeout(Duration::from_millis(50)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    unsafe { control.RemoveDevice() };
    let reason = unsafe { device.GetDeviceRemovedReason() }
        .unwrap_err()
        .code();
    let check = |error: BackendError| {
        assert_eq!(
            error
                .source()
                .unwrap()
                .downcast_ref::<windows::core::Error>()
                .unwrap()
                .code(),
            reason
        );
        assert!(matches!(error, BackendError::DeviceRemoved(_)));
    };
    check(
        result
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap_err(),
    );
    waiter.join().unwrap();
    check(backend.sync().completed_value().unwrap_err());
    check(backend.sync().wait(last).unwrap_err());
    check(backend.sync_mut().signal(&queue).unwrap_err());
    check(FrameSync::new(&device).err().unwrap());
    check(OffscreenTarget::new(&device, 4, 4).err().unwrap());
    check(
        tacita_d3d12::RenderTexture::new(&mut backend, TextureId(4), [4, 4])
            .err()
            .unwrap(),
    );
    check(backend.set_sample_count(1).unwrap_err());
    #[cfg(feature = "shader-reload")]
    {
        let (vertex, pixel) = D3d12Backend::shader_sources();
        check(backend.reload_shaders(vertex, pixel).unwrap_err());
    }
    let mut capture = tacita_d3d12::BackdropCapture::new(TextureId(5)).unwrap();
    check(
        capture
            .capture(&mut backend, target.resource())
            .unwrap_err(),
    );
    check(
        backend
            .add_host_texture(TextureId(3), &[255; 4], 1, 1)
            .unwrap_err(),
    );
    let draw = DrawData {
        vertices: &[],
        indices: &[],
        effects: &[],
        commands: &[],
    };
    check(
        backend
            .render(&draw, target.resource(), target.rtv(), [4., 4.])
            .unwrap_err(),
    );
    check(target.readback(&queue, backend.sync_mut()).unwrap_err());
    check(
        target
            .clear(&queue, backend.sync_mut(), [0.; 4])
            .unwrap_err(),
    );
    assert_eq!(backend.sync().last_signaled_value(), last);
    assert_eq!(backend.retirement_queue_len(), pending);
}

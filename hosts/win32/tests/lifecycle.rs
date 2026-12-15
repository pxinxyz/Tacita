#![cfg(windows)]
use tacita::{context::Context, ScrollFlags};
use tacita_win32_host::Host;
use windows::Win32::UI::WindowsAndMessaging::*;

#[test]
fn resize_recreate_and_present() {
    let mut host = Host::new("Tacita lifecycle", [480, 360], false).unwrap();
    let mut ctx =
        Context::new(include_bytes!("../../../core/tests/assets/DejaVuSans.ttf")).unwrap();
    let panel = |c: &mut Context, _: &mut tacita_d3d11::D3d11Backend, _: u64| {
        c.ui()
            .window("Test", ScrollFlags::NONE, |ui| ui.label("Device lifecycle"));
    };
    host.frame(&mut ctx, panel).unwrap();
    let before = host.metrics().unwrap();
    unsafe {
        SetWindowPos(host.hwnd(), None, 0, 0, 660, 480, SWP_NOMOVE | SWP_NOZORDER).unwrap();
    }
    host.frame(&mut ctx, panel).unwrap();
    assert_ne!(before.physical_size, host.metrics().unwrap().physical_size);
    host.frame_at_scale(&mut ctx, 0.75, |ctx, backend, generation| {
        assert_eq!(ctx.font().raster_scale(), 0.75);
        assert_eq!(backend.scale_factor(), 0.75);
        panel(ctx, backend, generation);
    })
    .unwrap();
    assert!(host.frame_at_scale(&mut ctx, f32::NAN, panel).is_err());
    host.recreate_device().unwrap();
    assert_eq!(host.generation(), 2);
    host.frame(&mut ctx, panel).unwrap();
    assert_eq!(ctx.font().raster_scale(), host.metrics().unwrap().scale);
}

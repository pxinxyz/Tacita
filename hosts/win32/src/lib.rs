#![cfg(windows)]

use std::{
    error::Error,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::{Duration, Instant},
};
use tacita::{
    context::Context,
    display::DisplayMetrics,
    pacing::{FramePacer, FramePacing},
};
use tacita_d3d11::D3d11Backend;
use tacita_win32::Win32InputAdapter;
use windows::{
    core::{w, Interface, HSTRING, PCWSTR},
    Win32::{
        Foundation::{
            ERROR_CLASS_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, RECT,
            WAIT_FAILED, WAIT_OBJECT_0, WPARAM,
        },
        Graphics::{
            Direct3D11::{ID3D11RenderTargetView, ID3D11Texture2D},
            Dxgi::{Common::*, *},
            Gdi::*,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::*,
            Input::KeyboardAndMouse::{GetFocus, ReleaseCapture, SetCapture},
            WindowsAndMessaging::*,
        },
    },
};

pub type HostResult<T> = Result<T, Box<dyn Error>>;

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_DPICHANGED && l.0 != 0 {
        let rect = *(l.0 as *const RECT);
        let _ = SetWindowPos(
            hwnd,
            None,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, w, l)
}

struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(Some(self.0)).as_bool() {
                let _ = DestroyWindow(self.0);
            }
        }
    }
}

struct Graphics {
    backend: D3d11Backend,
    target: Option<ID3D11RenderTargetView>,
    chain: IDXGISwapChain,
    frame_event: Option<OwnedHandle>,
    size: [u32; 2],
    atlas: Option<u64>,
}

impl Graphics {
    fn new(hwnd: HWND, low_latency: bool) -> HostResult<Self> {
        let (backend, device, _) = D3d11Backend::create_device()?;
        let dxgi: IDXGIDevice = device.cast()?;
        let factory: IDXGIFactory = unsafe { dxgi.GetAdapter()?.GetParent()? };
        let desc = DXGI_SWAP_CHAIN_DESC {
            BufferDesc: DXGI_MODE_DESC {
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                ..Default::default()
            },
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: if low_latency { 3 } else { 2 },
            Flags: if low_latency {
                DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32
            } else {
                0
            },
            OutputWindow: hwnd,
            Windowed: true.into(),
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        };
        let mut chain = None;
        unsafe {
            factory.CreateSwapChain(&device, &desc, &mut chain).ok()?;
            factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER)?;
        }
        let chain = chain.ok_or("swap chain unavailable")?;
        let frame_event = if low_latency {
            let swap: IDXGISwapChain2 = chain.cast()?;
            let handle = unsafe {
                swap.SetMaximumFrameLatency(1)?;
                swap.GetFrameLatencyWaitableObject()
            };
            if handle.is_invalid() {
                return Err("missing DXGI frame latency handle".into());
            }
            Some(unsafe { OwnedHandle::from_raw_handle(handle.0) })
        } else {
            None
        };
        Ok(Self {
            backend,
            target: None,
            chain,
            frame_event,
            size: [0; 2],
            atlas: None,
        })
    }

    fn resize(&mut self, size: [u32; 2]) -> HostResult<()> {
        if self.size == size && self.target.is_some() {
            return Ok(());
        }
        self.target = None;
        unsafe {
            self.backend.context().OMSetRenderTargets(None, None);
            self.chain.ResizeBuffers(
                0,
                size[0],
                size[1],
                DXGI_FORMAT_UNKNOWN,
                if self.frame_event.is_some() {
                    DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT
                } else {
                    DXGI_SWAP_CHAIN_FLAG(0)
                },
            )?;
            if self.frame_event.is_some() {
                let desc = self.chain.GetDesc()?;
                let latency = self
                    .chain
                    .cast::<IDXGISwapChain2>()?
                    .GetMaximumFrameLatency()?;
                if desc.BufferCount != 3
                    || latency != 1
                    || desc.Flags & DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32 == 0
                {
                    return Err("unexpected low-latency swap chain configuration".into());
                }
            }
            let buffer: ID3D11Texture2D = self.chain.GetBuffer(0)?;
            self.backend
                .device()
                .CreateRenderTargetView(&buffer, None, Some(&mut self.target))?;
        }
        self.size = size;
        Ok(())
    }

    fn present(
        &mut self,
        ctx: &mut Context,
        size: [u32; 2],
        clear: [f32; 4],
        vsync: bool,
    ) -> HostResult<()> {
        let draw = ctx.render();
        self.resize(size)?;
        let target = self.target.as_ref().ok_or("missing backbuffer")?;
        unsafe {
            self.backend.context().ClearRenderTargetView(target, &clear);
        }
        self.backend.render(&draw, target, size.map(|v| v as f32))?;
        unsafe {
            self.chain.Present(u32::from(vsync), DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }
}
impl Drop for Graphics {
    fn drop(&mut self) {
        self.target = None;
        unsafe {
            self.backend.context().ClearState();
            self.backend.context().Flush();
        }
    }
}

pub struct Host {
    graphics: Option<Graphics>,
    low_latency: bool,
    window: Window,
    input: Win32InputAdapter,
    pacing: FramePacer,
    epoch: Instant,
    last: Instant,
    dirty: bool,
    generation: u64,
    monitor: HMONITOR,
    refresh: Option<u32>,
    pub settings: FramePacing,
    pub clear: [f32; 4],
}

impl Host {
    pub fn new(title: &str, size: [u32; 2], visible: bool) -> HostResult<Self> {
        Self::create(title, size, visible, false)
    }

    pub fn new_low_latency(title: &str, size: [u32; 2], visible: bool) -> HostResult<Self> {
        Self::create(title, size, visible, true)
    }

    fn create(title: &str, size: [u32; 2], visible: bool, low_latency: bool) -> HostResult<Self> {
        let window = unsafe {
            let instance = HINSTANCE::from(GetModuleHandleW(None)?);
            let name = w!("Tacita.Win32Host");
            let class = WNDCLASSW {
                hInstance: instance,
                lpszClassName: name,
                lpfnWndProc: Some(window_proc),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                let error = windows::core::Error::from_thread();
                if error.code() != ERROR_CLASS_ALREADY_EXISTS.to_hresult() {
                    return Err(error.into());
                }
            }
            let previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let result = CreateWindowExW(
                Default::default(),
                name,
                &HSTRING::from(title),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                i32::try_from(size[0]).unwrap_or(i32::MAX).max(1),
                i32::try_from(size[1]).unwrap_or(i32::MAX).max(1),
                None,
                None,
                Some(instance),
                None,
            );
            if !previous.is_invalid() {
                let _ = SetThreadDpiAwarenessContext(previous);
            }
            Window(result?)
        };
        let graphics = Some(Graphics::new(window.0, low_latency)?);
        if visible {
            unsafe {
                let _ = ShowWindow(window.0, SW_SHOW);
            }
        }
        let now = Instant::now();
        Ok(Self {
            graphics,
            low_latency,
            window,
            input: Win32InputAdapter::new(),
            pacing: Default::default(),
            epoch: now,
            last: now,
            dirty: true,
            generation: 1,
            monitor: Default::default(),
            refresh: None,
            settings: Default::default(),
            clear: [0., 0., 0., 1.],
        })
    }

    pub fn wait_for_frame(&self) -> HostResult<bool> {
        let graphics = self.graphics.as_ref().ok_or("device unavailable")?;
        let Some(event) = &graphics.frame_event else {
            return Ok(true);
        };
        let handle = HANDLE(event.as_raw_handle());
        let result = unsafe {
            MsgWaitForMultipleObjectsEx(Some(&[handle]), 100, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };
        if result == WAIT_FAILED {
            return Err(windows::core::Error::from_thread().into());
        }
        Ok(result == WAIT_OBJECT_0)
    }

    pub fn hwnd(&self) -> HWND {
        self.window.0
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn invalidate(&mut self) {
        self.dirty = true;
    }
    pub fn recreate_device(&mut self) -> HostResult<()> {
        self.graphics = None;
        self.graphics = Some(Graphics::new(self.hwnd(), self.low_latency)?);
        self.generation += 1;
        self.invalidate();
        Ok(())
    }

    pub fn metrics(&self) -> HostResult<DisplayMetrics> {
        let mut rect = RECT::default();
        unsafe {
            GetClientRect(self.hwnd(), &mut rect)?;
        }
        let dpi = unsafe { GetDpiForWindow(self.hwnd()) };
        Ok(DisplayMetrics {
            physical_size: [rect.right.max(0) as u32, rect.bottom.max(0) as u32],
            scale: if dpi == 0 { 1. } else { dpi as f32 / 96. },
        })
    }

    pub fn refresh_millihertz(&self) -> Option<u32> {
        unsafe {
            let monitor = MonitorFromWindow(self.hwnd(), MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = std::mem::size_of_val(&info) as u32;
            if !GetMonitorInfoW(monitor, &mut info.monitorInfo).as_bool() {
                return None;
            }
            let mut mode = DEVMODEW {
                dmSize: std::mem::size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            if EnumDisplaySettingsW(
                PCWSTR(info.szDevice.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut mode,
            )
            .as_bool()
                && mode.dmDisplayFrequency > 1
            {
                mode.dmDisplayFrequency.checked_mul(1000)
            } else {
                None
            }
        }
    }

    fn pump(&mut self) -> bool {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return false;
                }
                if msg.hwnd == self.hwnd() {
                    self.input
                        .handle_message(msg.message, msg.wParam.0, msg.lParam.0);
                    match msg.message {
                        WM_DISPLAYCHANGE => self.monitor = Default::default(),
                        WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_RBUTTONDOWN => {
                            SetCapture(msg.hwnd);
                        }
                        WM_LBUTTONUP | WM_MBUTTONUP | WM_RBUTTONUP => {
                            let _ = ReleaseCapture();
                        }
                        _ => {}
                    }
                    self.invalidate();
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if GetFocus() != self.hwnd() {
                self.input.clear_held();
            }
            IsWindow(Some(self.hwnd())).as_bool()
        }
    }

    pub fn frame(
        &mut self,
        ctx: &mut Context,
        declare: impl FnOnce(&mut Context, &mut D3d11Backend, u64),
    ) -> HostResult<()> {
        self.frame_with_metrics(ctx, self.metrics()?, declare)
    }

    pub fn frame_at_scale(
        &mut self,
        ctx: &mut Context,
        scale: f32,
        declare: impl FnOnce(&mut Context, &mut D3d11Backend, u64),
    ) -> HostResult<()> {
        let metrics = DisplayMetrics {
            scale,
            ..self.metrics()?
        };
        self.frame_with_metrics(ctx, metrics, declare)
    }

    fn frame_with_metrics(
        &mut self,
        ctx: &mut Context,
        metrics: DisplayMetrics,
        declare: impl FnOnce(&mut Context, &mut D3d11Backend, u64),
    ) -> HostResult<()> {
        if metrics.physical_size.contains(&0) {
            return Ok(());
        }
        let start = Instant::now();
        ctx.update_display_metrics(metrics)
            .map_err(|e| e.to_string())?;
        let frame = self.input.begin_frame();
        let mut input = frame.input_state();
        input.mouse_pos = input.mouse_pos.map(|x| x / metrics.scale);
        input.viewport_size = metrics.physical_size.map(|x| x as f32 / metrics.scale);
        ctx.set_input(input);
        self.input.end_frame(frame);
        let g = self.graphics.as_mut().ok_or("device unavailable")?;
        g.backend.set_scale_factor(metrics.scale)?;
        ctx.new_frame((start - self.last).as_secs_f32().clamp(0.0001, 0.25));
        declare(ctx, &mut g.backend, self.generation);
        let font = ctx.font();
        let generation = font.atlas_generation();
        let upload = (|| {
            if g.atlas != Some(generation) {
                let (pixels, w, h) = font.atlas_pixels();
                g.backend.upload_atlas(pixels, w, h)?;
                g.atlas = Some(generation);
            }
            g.backend.upload_color_font_atlas(font)
        })();
        let result = match upload {
            Ok(()) => g.present(ctx, metrics.physical_size, self.clear, self.settings.vsync),
            Err(e) => {
                ctx.render();
                Err(e.into())
            }
        };
        self.last = start;
        if let Err(error) = result {
            let lost = unsafe { g.backend.device().GetDeviceRemovedReason().is_err() }
                || error
                    .downcast_ref::<windows::core::Error>()
                    .is_some_and(|e| {
                        matches!(
                            e.code(),
                            DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET
                        )
                    });
            if !lost {
                return Err(error);
            }
            return self.recreate_device();
        }
        self.dirty = false;
        let monitor = unsafe { MonitorFromWindow(self.hwnd(), MONITOR_DEFAULTTONEAREST) };
        if self.monitor != monitor {
            self.refresh = self.refresh_millihertz();
            self.monitor = monitor;
        }
        self.pacing.presented(
            start - self.epoch,
            self.settings,
            self.refresh,
            ctx.next_redraw_in()
                .and_then(|v| Duration::try_from_secs_f32(v).ok()),
        );
        Ok(())
    }

    pub fn run(
        &mut self,
        ctx: &mut Context,
        mut declare: impl FnMut(&mut Context, &mut D3d11Backend, u64),
    ) -> HostResult<()> {
        while self.pump() {
            let delay = if unsafe { IsIconic(self.hwnd()).as_bool() }
                || self.metrics()?.physical_size.contains(&0)
            {
                None
            } else {
                self.pacing.delay(self.epoch.elapsed(), self.dirty)
            };
            if delay == Some(Duration::ZERO) {
                if self.wait_for_frame()? {
                    self.frame(ctx, &mut declare)?;
                }
                continue;
            }
            let timeout = delay.map_or(u32::MAX, |d| {
                d.as_nanos()
                    .div_ceil(1_000_000)
                    .min(u128::from(u32::MAX - 1)) as u32
            });
            unsafe {
                let _ =
                    MsgWaitForMultipleObjectsEx(None, timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            }
        }
        Ok(())
    }
}

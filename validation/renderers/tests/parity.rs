#![cfg(windows)]

use std::{sync::Mutex, time::Instant};
use tacita::{
    draw::{DrawCmd, DrawData, DrawVert, TextureId},
    rendering::{ColorMode, RenderStats},
};
use tacita_d3d11 as d11;
use tacita_d3d12 as d12;
use tacita_wgpu::Renderer;

static DEVICE_ACCESS: Mutex<()> = Mutex::new(());

const IMAGE: TextureId = TextureId(12);
const TARGET: TextureId = TextureId(17);
const CLEAR: [f32; 4] = [0., 0., 0., 1.];

struct Scene {
    vertices: Vec<DrawVert>,
    indices: Vec<u32>,
    commands: Vec<DrawCmd>,
    image: Vec<u8>,
    atlas: [u8; 35],
    width: u32,
    phase: u32,
    scale: f32,
    size: [u32; 2],
}

impl Scene {
    fn new(scale: f32, phase: u32) -> Self {
        let width = 3 + 2 * (phase % 4);
        let mut frame = Self {
            scale,
            phase,
            size: [(64. * scale) as u32, (48. * scale) as u32],
            vertices: Vec::new(),
            indices: Vec::new(),
            commands: Vec::new(),
            width,
            image: Vec::new(),
            atlas: [255; 35],
        };
        frame.atlas[17] = (phase * 19 % 192 + 32) as u8;
        for i in 0..width * 3 {
            frame
                .image
                .extend_from_slice(&[(phase * 29) as u8, 140, (i * 11) as u8, 255]);
        }
        frame.quad(TextureId::WHITE, [4., 4., 28., 20.], [28, 192, 67, 255]);
        frame.quad(IMAGE, [32., 4., 60., 20.], [255; 4]);
        frame.quad(TextureId::FONT, [4., 24., 28., 44.], [255; 4]);
        let offset = phase as f32 % 8.;
        for pos in [
            [32.17, 24.13],
            [59.71, 29.23 + offset],
            [40.19 + offset, 42.63],
        ] {
            frame.indices.push(frame.vertices.len() as u32);
            frame.vertices.push(DrawVert {
                pos,
                uv: [0.; 2],
                col: [210, 80, 170, 255],
            });
        }
        frame.commands.push(DrawCmd {
            texture: TextureId::WHITE,
            effects: 0,
            elem_count: 3,
            clip_rect: [32., 24., 56., 40.],
        });
        frame
    }

    fn quad(&mut self, id: TextureId, [x, y, r, b]: [f32; 4], col: [u8; 4]) {
        let base = self.vertices.len() as u32;
        for pos in [[x, y], [r, y], [r, b], [x, b]] {
            let uv = if id == TextureId::WHITE {
                [0.; 2]
            } else {
                [0.5; 2]
            };
            self.vertices.push(DrawVert { pos, uv, col });
        }
        self.indices.extend([0, 1, 2, 0, 2, 3].map(|v| base + v));
        self.commands.push(DrawCmd {
            texture: id,
            elem_count: 6,
            effects: 0,
            clip_rect: [0., 0., 64., 48.],
        });
    }

    fn draw(&self) -> DrawData<'_> {
        DrawData {
            vertices: &self.vertices,
            indices: &self.indices,
            commands: &self.commands,
            effects: &[],
        }
    }

    fn verify(&self, bytes: &[u8]) {
        let pixel = |x: usize, y: usize| {
            let ix = ((y as f32 * self.scale) as usize * self.size[0] as usize
                + (x as f32 * self.scale) as usize)
                * 4;
            &bytes[ix..ix + 4]
        };
        assert_eq!(bytes.len(), (self.size[0] * self.size[1] * 4) as usize);
        assert_eq!(pixel(1, 1), [0, 0, 0, 255]);
        assert_eq!(pixel(12, 12), [28, 192, 67, 255]);
        assert_eq!(
            pixel(46, 10),
            [
                (self.phase * 29) as u8,
                140,
                ((self.width * 3 / 2) * 11) as u8,
                255
            ]
        );
        assert!(pixel(12, 32)[0].abs_diff(self.atlas[17]) <= 1);
        assert_eq!(pixel(42, 31), [210, 80, 170, 255]);
        assert_eq!(pixel(58, 30), [0, 0, 0, 255]);
    }
}

type Eleven = (
    d11::D3d11Backend,
    d11::Device,
    d11::Context,
    Option<d11::OffscreenTarget>,
);
type Twelve = (
    d12::D3d12Backend,
    d12::Device,
    d12::Queue,
    Option<d12::OffscreenTarget>,
);

enum Backend {
    Eleven(Box<Eleven>),
    Twelve(Box<Twelve>),
    Wgpu(Box<Renderer>),
}

impl Backend {
    fn new(index: usize) -> Self {
        match index {
            0 => {
                let (b, d, c) = d11::D3d11Backend::create_device().unwrap();
                Self::Eleven(Box::new((b, d, c, None)))
            }
            1 => {
                let (b, d, q) = d12::D3d12Backend::create_device().unwrap();
                Self::Twelve(Box::new((b, d, q, None)))
            }
            _ => Self::Wgpu(Box::new(pollster::block_on(Renderer::headless()).unwrap())),
        }
    }
    fn run(&mut self, s: &Scene) -> (Vec<u8>, RenderStats) {
        let [w, h] = s.size;
        let size = s.size.map(|v| v as f32);
        let draw = s.draw();
        match self {
            Self::Eleven(state) => {
                let (b, d, c, t) = state.as_mut();
                if t.as_ref().is_none_or(|t| [t.width(), t.height()] != s.size) {
                    *t = Some(d11::OffscreenTarget::new(d, w, h).unwrap());
                }
                let target = t.as_ref().unwrap();
                b.set_scale_factor(s.scale).unwrap();
                target.clear(c, CLEAR);
                b.record_frame(|b| {
                    b.upload_atlas(&s.atlas, 7, 5)?;
                    b.add_host_texture(IMAGE, &s.image, s.width, 3)?;
                    b.render(&draw, target.rtv(), size)
                })
                .unwrap();
                (target.readback(c).unwrap(), b.stats())
            }
            Self::Twelve(state) => {
                let (b, d, q, t) = state.as_mut();
                if t.as_ref().is_none_or(|t| [t.width(), t.height()] != s.size) {
                    *t = Some(d12::OffscreenTarget::new(d, w, h).unwrap());
                }
                let target = t.as_ref().unwrap();
                b.set_scale_factor(s.scale).unwrap();
                target.clear(q, b.sync_mut(), CLEAR).unwrap();
                b.record_frame(|b| {
                    b.upload_atlas(&s.atlas, 7, 5)?;
                    b.add_host_texture(IMAGE, &s.image, s.width, 3)?;
                    b.render(&draw, target.resource(), target.rtv(), size)
                })
                .unwrap();
                let bytes = target.readback(q, b.sync_mut()).unwrap();
                assert!(b.retirement_queue_len() <= 12);
                (bytes, b.stats())
            }
            Self::Wgpu(b) => {
                b.sync_atlas(&s.atlas, 7, 5, u64::from(s.phase));
                b.add_host_texture(IMAGE, &s.image, s.width, 3);
                b.render_to_texture(
                    TARGET,
                    s.size,
                    ColorMode::Legacy,
                    s.scale,
                    &draw,
                    CLEAR.map(f64::from),
                )
                .unwrap();
                (b.read_target(TARGET).unwrap(), b.stats())
            }
        }
    }
}

#[test]
fn fractional_dpi_animation_geometry_and_churn() {
    let _access = DEVICE_ACCESS.lock().unwrap_or_else(|e| e.into_inner());
    let wgpu = Backend::new(2);
    let mut backends = [Backend::new(0), Backend::new(1), wgpu];
    for phase in 0..25 {
        let scale = [1., 1.25, 1.5, 1.75, 2.][phase % 5];
        let scene = Scene::new(scale, phase as u32);
        let mut reference = Vec::new();
        for (index, b) in backends.iter_mut().enumerate() {
            let (rgba, stats) = b.run(&scene);
            scene.verify(&rgba);
            assert_eq!(stats.draw_calls, 4);
            assert!(stats.uploaded_bytes >= scene.image.len() as u64);
            if index == 0 {
                reference = rgba;
                continue;
            }
            let delta = rgba
                .chunks_exact(4)
                .zip(reference.chunks_exact(4))
                .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 1))
                .count();
            assert!(
                delta <= 2,
                "backend {index}, phase {phase}, scale {scale}: {delta} differing pixels"
            );
        }
    }
}

#[test]
fn recovery_recreates_targets_and_reuploads_images() {
    let _access = DEVICE_ACCESS.lock().unwrap_or_else(|e| e.into_inner());
    use windows::{
        core::Interface,
        Win32::Graphics::{Direct3D::D3D_FEATURE_LEVEL_11_0, Direct3D12::*, Dxgi::*},
    };
    let scene = Scene::new(1.25, 3);
    for index in 0..3 {
        let mut backend = if index == 1 {
            let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(Default::default()) }.unwrap();
            let warp: IDXGIAdapter = unsafe { factory.EnumWarpAdapter() }.unwrap();
            let mut device: Option<d12::Device> = None;
            unsafe { D3D12CreateDevice(&warp, D3D_FEATURE_LEVEL_11_0, &mut device) }.unwrap();
            let device = device.unwrap();
            let queue: d12::Queue =
                unsafe { device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()) }.unwrap();
            let backend12 = d12::D3d12Backend::new(&device, &queue).unwrap();
            Backend::Twelve(Box::new((backend12, device, queue, None)))
        } else {
            Backend::new(index)
        };
        let (before, _) = backend.run(&scene);
        scene.verify(&before);
        if let Backend::Twelve(state) = &mut backend {
            let control: ID3D12Device5 = state.1.cast().unwrap();
            unsafe { control.RemoveDevice() };
            assert!(state.0.sync().completed_value().is_err());
        }
        drop(backend);
        let (after, _) = Backend::new(index).run(&scene);
        scene.verify(&after);
        assert!(
            before
                .iter()
                .zip(after)
                .filter(|(a, b)| a.abs_diff(*b) > 1)
                .count()
                <= 8
        );
    }
}

fn percentile(samples: &[u128], percent: usize) -> u128 {
    samples[(samples.len() * percent).div_ceil(100) - 1]
}

#[test]
#[ignore = "run in release mode on an idle graphics device"]
fn frame_time_percentiles() {
    let _access = DEVICE_ACCESS.lock().unwrap_or_else(|e| e.into_inner());
    assert!(!std::hint::black_box(cfg!(debug_assertions)));
    let frames: Vec<_> = (0..200).map(|n| Scene::new(1.5, n)).collect();
    for (index, name) in ["d3d11", "d3d12", "wgpu"].into_iter().enumerate() {
        let mut backend = Backend::new(index);
        let mut samples = Vec::with_capacity(180);
        let mut initial = 0;
        let mut last = RenderStats::default();
        for (n, scene) in frames.iter().enumerate() {
            let start = Instant::now();
            let (pixels, stats) = backend.run(scene);
            let elapsed = start.elapsed().as_nanos();
            scene.verify(&pixels);
            if n == 19 {
                initial = stats.allocations;
            }
            if n >= 20 {
                samples.push(elapsed);
            }
            last = stats;
        }
        samples.sort_unstable();
        println!("{name} samples={} p50={}ns p95={}ns p99={}ns pool={}B tracked_allocations_after_warmup={}",samples.len(),percentile(&samples,50),percentile(&samples,95),percentile(&samples,99),last.pool_bytes,last.allocations-initial);
        assert_eq!(last.allocations, initial);
    }
}

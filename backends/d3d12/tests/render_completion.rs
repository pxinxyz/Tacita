#![cfg(windows)]
use tacita_d3d12::{D3d12Backend as Backend, OffscreenTarget, Queue, RenderTexture};
use windows::Win32::Graphics::Dxgi::Common::*;

#[test]
fn render_target_formats_follow_the_view_across_switches() {
    let (mut backend, device, queue) = Backend::create_device().unwrap();
    let (mut vertices, indices, commands) = full_quad(TextureId::WHITE);
    for vertex in &mut vertices {
        vertex.col = [255, 102, 0, 255];
    }
    let draw = DrawData {
        vertices: &vertices,
        indices: &indices,
        commands: &commands,
        effects: &[],
    };
    let formats = [
        DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_B8G8R8A8_UNORM,
        DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
        DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
        DXGI_FORMAT_R10G10B10A2_UNORM,
        DXGI_FORMAT_R16G16B16A16_FLOAT,
        DXGI_FORMAT_R8G8B8A8_UNORM,
    ];
    for optimized in [false, true] {
        backend.set_draw_optimization(DrawOptimization {
            instance_quads: optimized,
            ..Default::default()
        });
        backend.set_alpha_mode(if optimized {
            AlphaMode::Premultiplied
        } else {
            AlphaMode::Straight
        });
        for format in formats {
            let target = OffscreenTarget::new_with_format(&device, 13, 9, format).unwrap();
            let size = [13., 9.];
            target.clear(&queue, backend.sync_mut(), [0.; 4]).unwrap();
            if optimized {
                backend
                    .render_with_format(&draw, target.resource(), target.rtv(), format, size)
                    .unwrap();
            } else {
                backend
                    .render(&draw, target.resource(), target.rtv(), size)
                    .unwrap();
            }
            let data = target.readback(&queue, backend.sync_mut()).unwrap();
            let stride = if format == DXGI_FORMAT_R16G16B16A16_FLOAT {
                8
            } else {
                4
            };
            assert_eq!(data.len(), 13 * 9 * stride);
            let pixel = &data[data.len() - stride..];
            match format {
                DXGI_FORMAT_R16G16B16A16_FLOAT => assert_eq!(pixel, [0, 60, 102, 54, 0, 0, 0, 60]),
                DXGI_FORMAT_R10G10B10A2_UNORM => {
                    let packed = u32::from_le_bytes(pixel.try_into().unwrap());
                    assert_eq!(packed, 1023 | (409 << 10) | (3 << 30));
                }
                _ => {
                    let (red, blue) = if matches!(
                        format,
                        DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
                    ) {
                        (2, 0)
                    } else {
                        (0, 2)
                    };
                    assert_eq!((pixel[red], pixel[blue], pixel[3]), (255, 0, 255));
                    assert!(pixel[1].abs_diff(102) <= 1, "{format:?} {pixel:?}");
                }
            }
        }
    }
    let target = OffscreenTarget::new(&device, 13, 9).unwrap();
    for invalid in [
        DXGI_FORMAT_UNKNOWN,
        DXGI_FORMAT_B8G8R8A8_UNORM,
        DXGI_FORMAT_D32_FLOAT,
    ] {
        assert!(backend
            .render_with_format(&draw, target.resource(), target.rtv(), invalid, [13., 9.])
            .is_err());
    }
    let hdr =
        OffscreenTarget::new_with_format(&device, 13, 9, DXGI_FORMAT_R16G16B16A16_FLOAT).unwrap();
    backend.set_color_mode(ColorMode::Srgb);
    backend
        .render(&draw, hdr.resource(), hdr.rtv(), [13., 9.])
        .unwrap();
    let linear = hdr.readback(&queue, backend.sync_mut()).unwrap();
    let green = u16::from_le_bytes([linear[2], linear[3]]);
    assert!((0x303f..=0x3042).contains(&green), "{green:#06x}");
    assert!(OffscreenTarget::new_with_format(&device, 13, 9, DXGI_FORMAT_D32_FLOAT).is_err());
}

struct Harness {
    backend: Backend,
    queue: Queue,
    target: OffscreenTarget,
}
impl Harness {
    fn new() -> Self {
        let (backend, device, queue) = Backend::create_device().unwrap();
        let target = OffscreenTarget::new(&device, 64, 64).unwrap();
        Self {
            backend,
            queue,
            target,
        }
    }
    fn render(&mut self, draw: &DrawData) -> Vec<u8> {
        self.target
            .clear(&self.queue, self.backend.sync_mut(), [0., 0., 0.25, 1.])
            .unwrap();
        self.backend
            .render(draw, self.target.resource(), self.target.rtv(), [64.; 2])
            .unwrap();
        self.target
            .readback(&self.queue, self.backend.sync_mut())
            .unwrap()
    }
}

use tacita::{
    draw::{DrawCmd, DrawData, DrawVert, TextureId},
    effects::{DrawEffects, MaskOp, MaskStack, SdfShape},
    rendering::{AlphaMode, ColorMode, DrawOptimization},
};
fn scene(overlap: bool) -> (Vec<DrawVert>, Vec<u32>, Vec<DrawCmd>) {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for i in 0..3 {
        let x = if overlap {
            4. + i as f32 * 3.
        } else {
            3. + i as f32 * 18.
        };
        let base = vertices.len() as u32;
        for (j, (pos, uv)) in [
            ([x, 3.], [0., 0.]),
            ([x + 14., 4.], [1., 0.]),
            ([x + 14., 30.], [1., 1.]),
            ([x, 30.], [0., 1.]),
        ]
        .into_iter()
        .enumerate()
        {
            vertices.push(DrawVert {
                pos,
                uv,
                col: [
                    (80 + i * 60) as u8,
                    (255 - j * 40) as u8,
                    200,
                    (90 + j * 35) as u8,
                ],
            });
        }
        indices.extend([0, 1, 2, 0, 2, 3].map(|index| base + index));
    }
    let commands = [2, 3, 2]
        .map(|id| DrawCmd {
            elem_count: 6,
            clip_rect: [0., 0., 64., 64.],
            texture: TextureId(id),
            effects: 0,
        })
        .to_vec();
    (vertices, indices, commands)
}
fn pixel(bytes: &[u8], x: usize, y: usize) -> [u8; 4] {
    bytes[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4]
        .try_into()
        .unwrap()
}
fn full_quad(id: TextureId) -> ([DrawVert; 4], [u32; 6], [DrawCmd; 1]) {
    let vertices = [[0., 0.], [64., 0.], [64., 64.], [0., 64.]].map(|pos| DrawVert {
        pos,
        uv: [0.; 2],
        col: [255, 220, 255, 160],
    });
    (
        vertices,
        [0, 1, 2, 0, 2, 3],
        [DrawCmd {
            elem_count: 6,
            clip_rect: [0., 0., 64., 64.],
            texture: id,
            effects: 0,
        }],
    )
}
#[test]
fn odd_width_uploads_preserve_padded_rows_and_texture_encoding() {
    use tacita_d3d12::TextureEncoding;
    let mut h = Harness::new();
    let id = TextureId(77);
    let data: Vec<_> = (0..3)
        .flat_map(|y| (0..65).flat_map(move |x| [x * 2, y * 64, 128, 255]))
        .collect();
    let (mut vertices, indices, commands) = full_quad(id);
    for vertex in &mut vertices {
        vertex.uv = vertex.pos.map(|p| p / 64.);
        vertex.col = [255; 4];
    }
    let draw = DrawData {
        vertices: &vertices,
        indices: &indices,
        commands: &commands,
        effects: &[],
    };
    for (encoding, mid) in [(TextureEncoding::Linear, 128), (TextureEncoding::Srgb, 55)] {
        h.backend
            .add_host_texture_encoded(id, &data, 65, 3, encoding)
            .unwrap();
        let pixels = h.render(&draw);
        assert!(pixel(&pixels, 0, 0)[2].abs_diff(mid) <= 1);
        let last = pixel(&pixels, 63, 63);
        assert!(last[..3].iter().all(|v| v.abs_diff(mid) <= 1), "{last:?}");
        assert_eq!(last[3], 255);
    }
    assert!(h
        .backend
        .add_host_texture(id, &[], u32::MAX, u32::MAX)
        .is_err());
}

#[test]
fn optimized_quads_match_original_interpolation_order_and_mixed_triangles() {
    let mut h = Harness::new();
    let rgba: Vec<u8> = (0..64 * 64)
        .flat_map(|p| {
            if (p % 64 / 8 + p / 64 / 8) % 2 == 0 {
                [255, 100, 60, 220]
            } else {
                [60, 190, 255, 170]
            }
        })
        .collect();
    for id in [2, 3] {
        h.backend
            .add_host_texture(TextureId(id), &rgba, 64, 64)
            .unwrap();
    }
    for overlap in [false, true] {
        let (mut vertices, mut indices, mut commands) = scene(overlap);
        let base = vertices.len() as u32;
        vertices.extend([[5., 40.], [50., 43.], [15., 59.]].map(|pos| DrawVert {
            pos,
            uv: [0.; 2],
            col: [150, 230, 170, 180],
        }));
        indices.extend([base, base + 1, base + 2]);
        commands.push(DrawCmd {
            elem_count: 3,
            clip_rect: [0., 0., 64., 64.],
            texture: TextureId::WHITE,
            effects: 0,
        });
        let draw = DrawData {
            vertices: &vertices,
            indices: &indices,
            commands: &commands,
            effects: &[],
        };
        h.backend.set_draw_optimization(DrawOptimization::default());
        let expected = h.render(&draw);
        h.backend.set_draw_optimization(DrawOptimization {
            sort_disjoint: true,
            instance_quads: true,
        });
        assert_eq!(
            h.render(&draw),
            expected,
            "quad interpolation/order changed; overlap={overlap}"
        );
    }
}
#[test]
fn premultiplied_inputs_outputs_and_alpha_masks_match_straight_reference() {
    let mut h = Harness::new();
    h.backend
        .add_host_texture(TextureId(2), &[255, 0, 0, 128].repeat(64 * 64), 64, 64)
        .unwrap();
    h.backend
        .add_host_texture(TextureId(3), &[128, 0, 0, 128].repeat(64 * 64), 64, 64)
        .unwrap();
    h.backend
        .set_texture_alpha_mode(TextureId(3), AlphaMode::Premultiplied)
        .unwrap();
    let (vertices, indices, mut commands) = full_quad(TextureId(2));
    commands[0].effects = 1;
    let mut masks = MaskStack {
        count: 1,
        ..Default::default()
    };
    masks.ops[0] = MaskOp {
        kind: 2,
        rect: [0., 0., 64., 64.],
        params: [0.2, 0.85, 0., 0.],
        ..Default::default()
    };
    let effects = [DrawEffects {
        masks,
        ..Default::default()
    }];
    let draw = DrawData {
        vertices: &vertices,
        indices: &indices,
        commands: &commands,
        effects: &effects,
    };
    let expected = h.render(&draw);
    commands[0].texture = TextureId(3);
    let draw = DrawData {
        vertices: &vertices,
        indices: &indices,
        commands: &commands,
        effects: &effects,
    };
    for mode in [AlphaMode::Straight, AlphaMode::Premultiplied] {
        h.backend.set_alpha_mode(mode);
        let actual = h.render(&draw);
        assert!(
            actual
                .iter()
                .zip(&expected)
                .all(|(a, b)| a.abs_diff(*b) <= 1),
            "alpha decoding or final coverage differs"
        );
    }
    h.backend
        .add_host_texture(TextureId(3), &[255, 0, 0, 128].repeat(64 * 64), 64, 64)
        .unwrap();
    let actual = h.render(&draw);
    assert!(
        actual
            .iter()
            .zip(&expected)
            .all(|(a, b)| a.abs_diff(*b) <= 1),
        "texture replacement retained stale alpha metadata"
    );
}
#[cfg(feature = "shader-reload")]
#[test]
fn shader_replacement_is_atomic_and_changes_pixels_without_replacing_textures() {
    let mut h = Harness::new();
    let (vertices, indices, commands) = full_quad(TextureId::WHITE);
    let draw = DrawData {
        vertices: &vertices,
        indices: &indices,
        commands: &commands,
        effects: &[],
    };
    let expected = h.render(&draw);
    let (vertex, pixel_source) = Backend::shader_sources();
    assert!(h
        .backend
        .reload_shaders(vertex, "deliberately invalid HLSL")
        .is_err());
    assert!(h
        .backend
        .reload_shaders(
            vertex,
            &pixel_source.replace("register(b1)", "register(b7)")
        )
        .is_err());
    assert!(h
        .backend
        .reload_shaders(
            vertex,
            &pixel_source.replace(
                "float4 paintRect;",
                "float4 insertedField; float4 paintRect;"
            )
        )
        .is_err());
    assert_eq!(h.render(&draw), expected);
    let changed = pixel_source.replace(
        "return color;",
        "return float4(color.rgb * float3(0.5,1,1),color.a);",
    );
    assert_ne!(changed, pixel_source);
    h.backend.reload_shaders(vertex, &changed).unwrap();
    assert_ne!(h.render(&draw), expected);
    h.backend.reload_shaders(vertex, pixel_source).unwrap();
    assert_eq!(h.render(&draw), expected);
}
#[test]
fn incompatible_host_targets_fail_before_submission() {
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
    use windows::Win32::Graphics::Direct3D12::D3D12CreateDevice;
    use windows::Win32::Graphics::Dxgi::{
        Common::DXGI_FORMAT_B8G8R8A8_UNORM, CreateDXGIFactory2, IDXGIAdapter, IDXGIFactory4,
    };
    let mut h = Harness::new();
    let (vertices, indices, commands) = full_quad(TextureId::WHITE);
    let draw = DrawData {
        vertices: &vertices,
        indices: &indices,
        commands: &commands,
        effects: &[],
    };
    let target = h.target.resource();
    let rtv = h.target.rtv();
    let last = h.backend.sync().last_signaled_value();
    for bad in [
        [f32::NAN, 32.],
        [32., f32::INFINITY],
        [65., 64.],
        [32., -1.],
    ] {
        assert!(h.backend.render(&draw, target, rtv, bad).is_err());
    }
    assert!(OffscreenTarget::new(h.backend.device(), 0, 64).is_err());
    assert!(OffscreenTarget::new(h.backend.device(), 16385, 64).is_err());
    assert!(h
        .backend
        .render(&draw, target, Default::default(), [64.; 2])
        .is_err());
    assert!(h
        .backend
        .render_with_format(&draw, target, rtv, DXGI_FORMAT_B8G8R8A8_UNORM, [64.; 2])
        .is_err());
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(Default::default()) }.unwrap();
    let warp: IDXGIAdapter = unsafe { factory.EnumWarpAdapter() }.unwrap();
    let mut other = None;
    unsafe { D3D12CreateDevice(&warp, D3D_FEATURE_LEVEL_11_0, &mut other) }.unwrap();
    let other = other.unwrap();
    if &other != h.backend.device() {
        let foreign = OffscreenTarget::new(&other, 64, 64).unwrap();
        assert!(h
            .backend
            .render(&draw, foreign.resource(), foreign.rtv(), [64.; 2])
            .is_err());
    }
    assert!(h.backend.set_sample_count(3).is_err());
    assert_eq!(h.backend.sample_count(), 1);
    let supported = [2, 4, 8]
        .into_iter()
        .find(|n| h.backend.set_sample_count(*n).is_ok());
    assert!(supported.is_some());
    assert!(h.backend.render(&draw, target, rtv, [64.; 2]).is_err());
    assert_eq!(last, h.backend.sync().last_signaled_value());
    h.backend.set_sample_count(1).unwrap();
    h.render(&draw);
}

#[test]
fn multisample_resolve_preserves_stencil_and_creates_fractional_geometry_edges() {
    let mut h = Harness::new();
    assert!(RenderTexture::new_multisampled(
        &mut h.backend,
        TextureId(10),
        [64; 2],
        ColorMode::Legacy,
        3
    )
    .is_err());
    let vertices = [[5.2, 5.1], [59.4, 17.3], [12.6, 58.7]].map(|pos| DrawVert {
        pos,
        uv: [0.; 2],
        col: [255; 4],
    });
    let indices = [0, 1, 2];
    let commands = [DrawCmd {
        elem_count: 3,
        clip_rect: [0., 0., 64., 64.],
        texture: TextureId::WHITE,
        effects: 0,
    }];
    let draw = DrawData {
        vertices: &vertices,
        indices: &indices,
        commands: &commands,
        effects: &[],
    };
    let (_, sample_indices, sample_commands) = full_quad(TextureId(10));
    let sample_vertices = [[0., 0.], [64., 0.], [64., 64.], [0., 64.]].map(|pos| DrawVert {
        pos,
        uv: [pos[0] / 64., pos[1] / 64.],
        col: [255; 4],
    });
    let sample = DrawData {
        vertices: &sample_vertices,
        indices: &sample_indices,
        commands: &sample_commands,
        effects: &[],
    };
    let mut tested = false;
    for count in [2, 4, 8] {
        let Ok(target) = RenderTexture::new_multisampled(
            &mut h.backend,
            TextureId(10),
            [64; 2],
            ColorMode::Legacy,
            count,
        ) else {
            continue;
        };
        tested = true;
        target
            .render(&mut h.backend, &draw, [0., 0., 0., 1.])
            .unwrap();
        let pixels = h.render(&sample);
        assert!(
            pixels.chunks_exact(4).any(|p| p[0] > 0 && p[0] < 255),
            "MSAA resolve has no fractional samples"
        );
        let quad = [[0., 0.], [64., 0.], [64., 64.], [0., 64.]].map(|pos| DrawVert {
            pos,
            uv: [0.; 2],
            col: [255; 4],
        });
        let stencil_indices = [0, 1, 2, 0, 2, 3, 0, 1, 2, 0, 2, 3, 0, 1, 2, 0, 2, 3];
        let stencil_commands = [1, 2, 3].map(|effects| DrawCmd {
            elem_count: 6,
            clip_rect: [0., 0., 64., 64.],
            texture: TextureId::WHITE,
            effects,
        });
        let shape = SdfShape {
            rect: [8., 8., 56., 56.],
            radii: [8.; 4],
            parameters: [1., 0., 0., 0.],
            ..Default::default()
        };
        let effects = [
            DrawEffects {
                sdf: shape,
                stencil: [0, 1],
                ..Default::default()
            },
            DrawEffects {
                stencil: [1, 0],
                ..Default::default()
            },
            DrawEffects {
                sdf: shape,
                stencil: [1, 2],
                ..Default::default()
            },
        ];
        target
            .render(
                &mut h.backend,
                &DrawData {
                    vertices: &quad,
                    indices: &stencil_indices,
                    commands: &stencil_commands,
                    effects: &effects,
                },
                [0., 0., 0., 1.],
            )
            .unwrap();
        let pixels = h.render(&sample);
        assert_eq!(pixel(&pixels, 32, 32), [255; 4]);
        assert_eq!(pixel(&pixels, 1, 1), [0, 0, 0, 255]);
    }
    assert!(
        tested,
        "device must support at least one multisample color/stencil pair"
    );
}

#[cfg(feature = "shader-reload")]
#[test]
fn shader_reload_preserves_fenced_pipeline_lifetimes_without_full_drain() {
    let mut h = Harness::new();
    h.target = OffscreenTarget::new_with_format(
        h.backend.device(),
        64,
        64,
        DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
    )
    .unwrap();
    let (vertices, indices, commands) = full_quad(TextureId::WHITE);
    let draw = DrawData {
        vertices: &vertices,
        indices: &indices,
        commands: &commands,
        effects: &[],
    };
    h.backend.set_draw_optimization(DrawOptimization {
        instance_quads: true,
        ..Default::default()
    });
    h.backend
        .render(&draw, h.target.resource(), h.target.rtv(), [64.; 2])
        .unwrap();
    let idle = h.backend.full_idle_wait_count();
    let (vertex, pixel) = Backend::shader_sources();
    let pending = h.backend.retirement_queue_len();
    h.backend.reload_shaders(vertex, pixel).unwrap();
    assert_eq!(h.backend.retirement_queue_len(), pending);
    h.backend
        .reload_shaders(&format!("{vertex}\n"), pixel)
        .unwrap();
    assert_eq!(h.backend.full_idle_wait_count(), idle);
    assert!(h.backend.retirement_queue_len() > pending);
    h.render(&draw);
}

#[test]
fn analytic_strokes_keep_fractional_ink_and_blend_crossings_once() {
    let mut h = Harness::new();
    let (mut vertices, indices, mut commands) = full_quad(TextureId::WHITE);
    for v in &mut vertices {
        v.col = [255, 255, 255, 128];
    }
    commands[0].effects = 1;
    let mut render = |rect, radii, parameters| {
        let effects = [DrawEffects {
            sdf: SdfShape {
                rect,
                radii,
                parameters,
                light: [0., 0., 0., 1.],
            },
            ..Default::default()
        }];
        h.render(&DrawData {
            vertices: &vertices,
            indices: &indices,
            commands: &commands,
            effects: &effects,
        })
    };
    let line = render([8., 20.5, 54., 20.5], [0.; 4], [6., 0.5, 0., 0.]);
    assert!(pixel(&line, 30, 20)[0].abs_diff(64) <= 1);
    let arc = render(
        [32.5, 32.5, 16.25, 15.75],
        [1., 0., 0., 1.],
        [7., 1., 0., 0.],
    );
    assert!(pixel(&arc, 32, 48)[0].abs_diff(32) <= 1);
    assert_eq!(pixel(&arc, 16, 32)[0], 0);
    let curve = render(
        [8., 32.5, 24., 16.5],
        [40., 16.5, 56., 32.5],
        [8., 2., 2., 0.],
    );
    assert_eq!(pixel(&curve, 32, 20)[0], 128);
    let crossing = render([8., 8., 56., 56.], [56., 8., 8., 56.], [9., 6., 4., 2.]);
    assert_eq!(pixel(&crossing, 32, 32)[0], 128);
    assert_eq!(pixel(&crossing, 6, 8)[0], 128);
    assert_eq!(pixel(&crossing, 4, 8)[0], 0);
}

#[test]
fn configured_sample_count_is_validated_and_inherited() {
    let mut h = Harness::new();
    let available = h.backend.supported_samples(ColorMode::Legacy);
    assert!(available[0]);
    for (n, ok) in tacita::rendering::SAMPLE_COUNTS.into_iter().zip(available) {
        let previous = h.backend.sample_count();
        assert_eq!(h.backend.set_sample_count(n).is_ok(), ok);
        if !ok {
            assert_eq!(h.backend.sample_count(), previous);
            continue;
        }
        assert!(h.backend.set_sample_count(3).is_err());
        assert_eq!(h.backend.sample_count(), n);
        let target =
            RenderTexture::new(&mut h.backend, TextureId(u64::from(20 + n)), [64; 2]).unwrap();
        assert_eq!(target.sample_count(), n);
    }
}

#[test]
fn procedural_glow_matches_at_equal_logical_sample_positions() {
    let mut h = Harness::new();
    let (vertices, indices, mut commands) = full_quad(TextureId::WHITE);
    commands[0].effects = 1;
    let effects = [DrawEffects {
        sdf: SdfShape {
            rect: [3., 3., 10., 10.],
            radii: [2.; 4],
            parameters: [10., 0.5, 0., 8.],
            light: [0., 0., 0., 1.],
        },
        ..Default::default()
    }];
    let draw = DrawData {
        vertices: &vertices,
        indices: &indices,
        commands: &commands,
        effects: &effects,
    };
    let native = h.render(&draw);
    h.backend.set_scale_factor(3.).unwrap();
    let dense = h.render(&draw);
    for x in 9..20 {
        assert!(pixel(&native, x, 6)[0].abs_diff(pixel(&dense, x * 3 + 1, 19)[0]) <= 1);
    }
    assert!(pixel(&native, 11, 6)[0] > pixel(&native, 14, 6)[0]);
    assert!(pixel(&native, 14, 6)[0].abs_diff(80) <= 1);
    assert_eq!(pixel(&native, 19, 6)[0], 0);
}

#[test]
fn batched_frames_preserve_draw_order_and_flush_successful_prefixes() {
    let Harness {
        mut backend,
        queue,
        target,
    } = Harness::new();
    let id = TextureId(128);
    let (mut vertices, indices, commands) = full_quad(id);
    for v in &mut vertices {
        v.col = [255; 4];
    }
    let draw = DrawData {
        vertices: &vertices,
        indices: &indices,
        commands: &commands,
        effects: &[],
    };
    for frame in 0..5u8 {
        let before = backend.sync().last_signaled_value();
        backend.record_frame(|_| Ok(())).unwrap();
        let result = backend.record_frame(|backend| {
            for pass in 0..4u8 {
                backend.add_host_texture(id, &[frame, pass, 231, 255], 1, 1)?;
                backend.record_frame(|backend| {
                    backend.render(&draw, target.resource(), target.rtv(), [64.; 2])
                })?;
                assert_eq!(backend.sync().last_signaled_value(), before);
            }
            if frame == 2 {
                backend.add_host_texture(id, &[], 1, 1)?;
            }
            Ok(())
        });
        assert_eq!(result.is_err(), frame == 2);
        assert_eq!(backend.sync().last_signaled_value(), before + 1);
        let data = target.readback(&queue, backend.sync_mut()).unwrap();
        assert_eq!(pixel(&data, 32, 32), [frame, 3, 231, 255]);
    }
}

#[test]
fn sparse_font_changes_preserve_unchanged_texels() {
    let mut h = Harness::new();
    let mut pixels = [0u8; 35];
    pixels[1] = 255;
    h.backend.upload_atlas(&pixels, 7, 5).unwrap();
    pixels[10] = 255;
    pixels[23] = 255;
    h.backend.upload_atlas(&pixels, 7, 5).unwrap();
    let before = h.backend.sync().last_signaled_value();
    h.backend.upload_atlas(&pixels, 7, 5).unwrap();
    assert_eq!(h.backend.sync().last_signaled_value(), before);
    let (mut vertices, indices, commands) = full_quad(TextureId::FONT);
    for index in [1, 10, 23, 11, 34] {
        for v in &mut vertices {
            v.col = [255; 4];
            v.uv = [
                (index % 7) as f32 / 7. + 0.5 / 7.,
                (index / 7) as f32 / 5. + 0.5 / 5.,
            ];
        }
        let data = h.render(&DrawData {
            vertices: &vertices,
            indices: &indices,
            commands: &commands,
            effects: &[],
        });
        assert_eq!(pixel(&data, 32, 32)[0], pixels[index]);
    }
}

#[test]
fn frame_totals_cover_nested_passes_and_atlas_uploads() {
    let mut h = Harness::new();
    let (v, i, c) = full_quad(TextureId::WHITE);
    let draw = DrawData {
        vertices: &v,
        indices: &i,
        commands: &c,
        effects: &[],
    };
    h.backend.upload_atlas(&[255; 12], 4, 3).unwrap();
    h.render(&draw);
    h.render(&draw);
    let one = h.backend.stats();
    h.backend
        .record_frame(|b| {
            b.render(&draw, h.target.resource(), h.target.rtv(), [64.; 2])?;
            b.upload_atlas(&[231; 12], 4, 3)?;
            b.record_frame(|b| b.render(&draw, h.target.resource(), h.target.rtv(), [64.; 2]))
        })
        .unwrap();
    let two = h.backend.stats();
    assert_eq!(two.draw_calls, 2);
    assert_eq!(two.uploaded_bytes, one.uploaded_bytes * 2 + 12);
    h.backend.record_frame(|_| Ok(())).unwrap();
    assert_eq!(h.backend.stats().draw_calls, 0);
}

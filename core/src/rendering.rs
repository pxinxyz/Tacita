use crate::draw::TextureId;
use alloc::vec::Vec;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TextureSampling {
    #[default]
    Nearest,
    Bilinear,
}

#[derive(Default)]
pub struct TextureFilters(Vec<TextureId>);

impl TextureFilters {
    pub fn set(&mut self, id: TextureId, mode: TextureSampling) {
        self.0.retain(|key| *key != id);
        if mode == TextureSampling::Bilinear {
            self.0.push(id);
        }
    }

    pub fn get(&self, id: TextureId) -> TextureSampling {
        if self.0.contains(&id) {
            TextureSampling::Bilinear
        } else {
            TextureSampling::Nearest
        }
    }

    pub fn flags(&self, id: TextureId) -> u32 {
        u32::from(self.0.contains(&id)) << 3
    }

    pub fn sampling_flags(&self, id: TextureId) -> u32 {
        self.flags(id) | (u32::from(matches!(id, TextureId::WHITE | TextureId::FONT)) << 8)
    }

    pub fn mask_flags(&self, effect: &crate::effects::DrawEffects) -> u32 {
        (0..4).fold(0, |bits, i| {
            bits | (effect
                .mask_texture(i)
                .map_or(0, |id| self.sampling_flags(id))
                << (i + 1))
        })
    }
}

#[derive(Clone, Copy)]
pub struct EffectBanks(u32);

impl EffectBanks {
    pub fn new(alpha: bool, bilinear: bool) -> Self {
        let base = if alpha { 255 } else { 1 };
        Self(if bilinear { base | (base << 8) } else { base })
    }
    pub fn count(self) -> u64 {
        u64::from(self.0.count_ones())
    }
    pub fn flags(self) -> impl Iterator<Item = u32> {
        (0..16).filter(move |flag| self.0 & (1 << flag) != 0)
    }
    pub fn index(self, flags: u32) -> u32 {
        (self.0 & ((1 << flags) - 1)).count_ones()
    }
}

#[derive(Default)]
pub struct EffectPlan(Vec<(u32, u32)>);

impl EffectPlan {
    pub fn prepare(
        &mut self,
        draw: &crate::draw::DrawData,
        extra: Option<u32>,
        flags: impl Fn(TextureId, crate::effects::DrawEffects) -> u32,
    ) {
        self.0.clear();
        if let Some(f) = extra {
            self.0.push((0, f));
        }
        for cmd in draw.commands {
            let effect = if cmd.effects == 0 {
                Default::default()
            } else if let Some(effect) = draw.effects.get(cmd.effects as usize - 1) {
                *effect
            } else {
                continue;
            };
            let key = (cmd.effects, flags(cmd.texture, effect));
            if self.0.last() != Some(&key) {
                self.0.push(key);
            }
        }
        self.0.sort_unstable();
        self.0.dedup();
    }

    pub fn records<'a>(
        &'a self,
        draw: &'a crate::draw::DrawData<'_>,
    ) -> impl ExactSizeIterator<Item = (u32, crate::effects::DrawEffects)> + 'a {
        self.0.iter().map(|&(i, flags)| {
            (
                flags,
                if i == 0 {
                    Default::default()
                } else {
                    draw.effects[i as usize - 1]
                },
            )
        })
    }

    pub fn index(&self, effect: u32, flags: u32) -> Option<usize> {
        self.0.binary_search(&(effect, flags)).ok()
    }
}

#[test]
fn effect_plan_keeps_only_referenced_combinations() {
    use crate::draw::{DrawCmd, DrawData};
    let commands = [(1, 2), (1, 3), (1, 2), (0, 2), (4, 1)].map(|(effects, id)| DrawCmd {
        effects,
        texture: TextureId(id),
        elem_count: 3,
        clip_rect: [0.; 4],
    });
    let draw = DrawData {
        vertices: &[],
        indices: &[],
        commands: &commands,
        effects: &[Default::default(); 2],
    };
    let mut plan = EffectPlan::default();
    plan.prepare(&draw, Some(2), |id, _| id.0 as u32);
    assert_eq!(plan.records(&draw).len(), 3);
    assert_eq!(plan.index(1, 3), Some(2));
    assert_eq!(plan.index(2, 3), None);
    plan.prepare(&draw, None, |_, _| 0);
    assert_eq!(plan.records(&draw).len(), 2);
}

mod command_plan;
pub use command_plan::{
    CommandPlan, DrawCalls, GeometryRange, PlanError, PlannedDraw, QuadInstance,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AlphaMode {
    #[default]
    Straight,
    Premultiplied,
}
impl AlphaMode {
    pub fn clear_color(self, mut color: [f32; 4]) -> [f32; 4] {
        if self == Self::Premultiplied {
            let alpha = color[3];
            for channel in &mut color[..3] {
                *channel *= alpha;
            }
        }
        color
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DrawOptimization {
    pub sort_disjoint: bool,
    pub instance_quads: bool,
}

impl DrawOptimization {
    pub fn enabled(self) -> bool {
        self.sort_disjoint || self.instance_quads
    }
}

pub fn alpha_flags(input: AlphaMode, output: AlphaMode, secondary: AlphaMode) -> u32 {
    u32::from(input == AlphaMode::Premultiplied)
        | (u32::from(output == AlphaMode::Premultiplied) << 1)
        | (u32::from(secondary == AlphaMode::Premultiplied) << 2)
}

pub const SAMPLE_COUNTS: [u32; 4] = [1, 2, 4, 8];

pub fn valid_sample_count(samples: u32) -> bool {
    SAMPLE_COUNTS.contains(&samples)
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ColorMode {
    #[default]
    Legacy,
    Srgb,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TextureEncoding {
    #[default]
    Linear,
    Srgb,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadStrategy {
    DiscardMap,
    PersistentMapped,
    QueueWrite,
}
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RenderStats {
    pub draw_calls: u64,
    pub uploaded_bytes: u64,
    pub vertex_capacity: u64,
    pub index_capacity: u64,
    pub upload_capacity: u64,
    pub pool_bytes: u64,
    pub pool_entries: u64,
    pub allocations: u64,
    pub reuses: u64,
    pub gpu_ms: Option<f64>,
}

#[derive(Default)]
pub struct AtlasCache {
    size: [u32; 2],
    pixels: Vec<u8>,
    scratch: Vec<u8>,
}

impl AtlasCache {
    pub fn from_rgba(pixels: &[u8], size: [u32; 2]) -> Self {
        Self {
            size,
            pixels: pixels.to_vec(),
            scratch: Vec::new(),
        }
    }

    pub fn update<E>(
        &mut self,
        pixels: &[u8],
        size: [u32; 2],
        upload: impl FnOnce([u32; 4], &[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        self.transfer(pixels, size, true, upload)
    }

    pub fn update_native<E>(
        &mut self,
        pixels: &[u8],
        size: [u32; 2],
        upload: impl FnOnce([u32; 4], &[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        self.transfer(pixels, size, false, upload)
    }

    fn transfer<E>(
        &mut self,
        pixels: &[u8],
        size: [u32; 2],
        expand: bool,
        upload: impl FnOnce([u32; 4], &[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        let [width, height] = size.map(|v| v as usize);
        let count = width
            .checked_mul(height)
            .expect("atlas dimensions overflow");
        assert!(count > 0);
        let channels = if pixels.len() == count { 1 } else { 4 };
        assert_eq!(count.checked_mul(channels), Some(pixels.len()));
        let stride = width * channels;
        let replace = self.size != size || self.pixels.len() != pixels.len();
        let (mut x, mut y, mut right, mut bottom) = (0, 0, width, height);
        if !replace {
            x = width;
            y = height;
            right = 0;
            bottom = 0;
            for (row, (old, new)) in self
                .pixels
                .chunks_exact(stride)
                .zip(pixels.chunks_exact(stride))
                .enumerate()
            {
                if old == new {
                    continue;
                }
                y = y.min(row);
                bottom = row + 1;
                let mut left = 0;
                while left < x * channels && old[left] == new[left] {
                    left += 1;
                }
                x = left / channels;
                let mut end = stride;
                while end > right * channels && old[end - 1] == new[end - 1] {
                    end -= 1;
                }
                right = end.div_ceil(channels);
            }
            if y == height {
                return Ok(());
            }
        }
        let region = [x, y, right - x, bottom - y].map(|v| v as u32);
        let ranges = (y..bottom).map(|r| r * stride + x * channels..r * stride + right * channels);
        let convert = expand && channels == 1;
        if !convert && x == 0 && right == width {
            upload(region, &pixels[y * stride..bottom * stride])?;
        } else {
            self.scratch.clear();
            self.scratch
                .reserve((right - x) * (bottom - y) * if convert { 4 } else { channels });
            for range in ranges.clone() {
                if convert {
                    for &a in &pixels[range] {
                        self.scratch.extend_from_slice(&[255, 255, 255, a]);
                    }
                } else {
                    self.scratch.extend_from_slice(&pixels[range]);
                }
            }
            let result = upload(region, &self.scratch);
            if self.scratch.capacity() > 1024 * 1024 {
                self.scratch = Vec::new();
            }
            result?;
        }
        if replace {
            self.size = size;
            self.pixels.clear();
            self.pixels.extend_from_slice(pixels);
        } else {
            for range in ranges {
                self.pixels[range.clone()].copy_from_slice(&pixels[range]);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn coverage_uploads_one_byte_per_pixel() {
    let mut cache = AtlasCache::default();
    let mut data = [0; 77];
    cache
        .update_native(&data, [11, 7], |_, bytes| {
            assert_eq!(bytes.len(), 77);
            Ok::<(), ()>(())
        })
        .unwrap();
    data[12] = 43;
    data[24] = 191;
    cache
        .update_native(&data, [11, 7], |region, bytes| {
            assert_eq!(region, [1, 1, 2, 2]);
            assert_eq!(bytes, [43, 0, 0, 191]);
            Ok::<(), ()>(())
        })
        .unwrap();
}

#[test]
fn atlas_updates_crop_pixel_rows_and_retry_failed_transfers() {
    for channels in [1, 4] {
        let mut cache = AtlasCache::default();
        let mut pixels = alloc::vec![0; 35 * channels];
        cache
            .update(&pixels, [7, 5], |rect, data| {
                assert_eq!(rect, [0, 0, 7, 5]);
                assert_eq!(data.len(), 140);
                Ok::<(), ()>(())
            })
            .unwrap();
        pixels[10 * channels + channels - 1] = 123;
        pixels[23 * channels + channels - 1] = 212;
        assert_eq!(cache.update(&pixels, [7, 5], |_, _| Err(1)), Err(1));
        cache
            .update(&pixels, [7, 5], |rect, data| {
                assert_eq!(rect, [2, 1, 2, 3]);
                assert_eq!(data.len(), 24);
                assert_eq!(data[7], 123);
                assert_eq!(data[19], 212);
                Ok::<(), ()>(())
            })
            .unwrap();
        cache
            .update::<()>(&pixels, [7, 5], |_, _| panic!())
            .unwrap();
        pixels[34 * channels] = 9;
        cache
            .update(&pixels, [7, 5], |rect, data| {
                assert_eq!(rect, [6, 4, 1, 1]);
                assert_eq!(
                    data,
                    if channels == 1 {
                        [255, 255, 255, 9]
                    } else {
                        [9, 0, 0, 0]
                    }
                );
                Ok::<(), ()>(())
            })
            .unwrap();
        cache
            .update(&pixels, [5, 7], |rect, _| {
                assert_eq!(rect, [0, 0, 5, 7]);
                Ok::<(), ()>(())
            })
            .unwrap();
    }
}

#[cfg(test)]
mod sampling_tests {
    use super::*;
    #[test]
    fn independent_sampler_and_alpha_banks() {
        let mut filters = TextureFilters::default();
        let id = TextureId(19);
        filters.set(id, TextureSampling::Bilinear);
        assert_eq!(filters.flags(id), 8);
        assert_eq!(filters.flags(TextureId::FONT), 0);
        for alpha in [false, true] {
            let banks = EffectBanks::new(alpha, true);
            assert_eq!(banks.count(), if alpha { 16 } else { 2 });
            for (i, flags) in banks.flags().enumerate() {
                assert_eq!(banks.index(flags) as usize, i);
            }
        }
        filters.set(id, TextureSampling::Nearest);
        assert_eq!(filters.flags(id), 0);
    }
}

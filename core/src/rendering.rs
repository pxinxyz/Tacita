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

    pub fn mask_flags(&self, effect: &crate::effects::DrawEffects) -> u32 {
        if self.0.is_empty() {
            return 0;
        }
        (0..4).fold(0, |bits, i| {
            bits | (effect.mask_texture(i).map_or(0, |id| self.flags(id)) << (i + 1))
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

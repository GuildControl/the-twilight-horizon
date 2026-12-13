//! Twilight Forest 4.11.4066's coordinate-dependent enchanted biome colours.
use mod_api::{
    BiomeColorResolver, BlockAndTintGetter, BlockMetadata, BlockState, BlockTintSource,
    ColorResolver, ResolverBiome,
};
use std::sync::OnceLock;

pub static FOLIAGE: OnceLock<ColorResolver> = OnceLock::new();
pub static GRASS_DELTA: OnceLock<ColorResolver> = OnceLock::new();

/// Encodes the old/new blue channels in separate lanes. The other biomes
/// contribute zero, so their vanilla grass modifiers remain the engine's own.
pub struct EnchantedGrassDelta;

impl BiomeColorResolver for EnchantedGrassDelta {
    fn color(&self, biome: &str, info: &ResolverBiome, x: f64, z: f64) -> u32 {
        if biome != "twilightforest:enchanted_forest" {
            return 0;
        }
        ((info.colors.grass & 255) << 16)
            | ((enchanted(info.colors.grass, x as i32, z as i32) & 255) << 8)
    }
}

fn apply_grass_delta(original: u32, delta: u32) -> u32 {
    let blue = (original & 255) as i32 - ((delta >> 16) & 255) as i32 + ((delta >> 8) & 255) as i32;
    (original & 0xFFFF_FF00) | blue.clamp(0, 255) as u32
}

#[derive(Clone, Copy)]
pub enum GrassTint {
    Plant,
    Block,
    DoublePlant,
    SugarCane,
}

/// Keeps vanilla's lower-half sampling, particle and out-of-world rules.
pub struct TwilightGrass {
    pub mode: GrassTint,
}

impl BlockTintSource for TwilightGrass {
    fn color(&self, _: &BlockState, _: &dyn BlockMetadata) -> u32 {
        if matches!(self.mode, GrassTint::SugarCane) {
            0xFFFF_FFFF
        } else {
            0xFF7C_BD6B
        }
    }

    fn color_in_world(
        &self,
        state: &BlockState,
        metadata: &dyn BlockMetadata,
        level: &dyn BlockAndTintGetter,
        mut pos: [i32; 3],
    ) -> u32 {
        if matches!(self.mode, GrassTint::DoublePlant)
            && state.property(metadata, "half").ok().flatten() == Some("upper")
        {
            pos[1] -= 1;
        }
        let original = level.block_tint(pos, ColorResolver::Grass);
        let delta = level.block_tint(pos, *GRASS_DELTA.get().expect("grass resolver registered"));
        apply_grass_delta(original, delta)
    }

    fn color_as_terrain_particle(
        &self,
        state: &BlockState,
        metadata: &dyn BlockMetadata,
        level: &dyn BlockAndTintGetter,
        pos: [i32; 3],
    ) -> u32 {
        if matches!(self.mode, GrassTint::Block) {
            0xFFFF_FFFF
        } else {
            self.color_in_world(state, metadata, level, pos)
        }
    }
}

pub struct TwilightFoliage;

impl BiomeColorResolver for TwilightFoliage {
    fn color(&self, biome: &str, info: &ResolverBiome, x: f64, z: f64) -> u32 {
        if biome == "twilightforest:enchanted_forest" {
            enchanted(info.colors.foliage, x as i32, z as i32)
        } else {
            info.colors.foliage
        }
    }
}

/// LegacyLandmarkPlacements uses Java integer division here (truncating toward zero),
/// and adds 9 rather than 8 in negative regions. Keep both quirks for matching rings.
fn enchanted(original: u32, x: i32, z: i32) -> u32 {
    let rx = ((x / 16) + 8) >> 4;
    let rz = ((z / 16) + 8) >> 4;
    let hash = (i64::from(rx) * 3_129_871) ^ (i64::from(rz) * 116_129_781);
    let hash = hash
        .wrapping_mul(hash)
        .wrapping_mul(42_317_861)
        .wrapping_add(hash.wrapping_mul(7));
    let center = |region: i32, shift| {
        let offset = (((hash >> shift) & 3i64) - ((hash >> (shift + 3)) & 3i64)) as i32;
        if region >= 0 {
            (region * 16 + offset) * 16 + 8
        } else {
            (region * 16 - offset) * 16 + 9
        }
    };
    let dx = center(rx, 12) - x;
    let dz = center(rz, 18) - z;
    // Mth.sqrt receives a float; integer truncation happens after that float square root.
    let distance = ((dx * dx + dz * dz) as f32).sqrt() as u32;
    let wave = distance * 16 % 512;
    let wave = if wave > 255 { 511 - wave } else { wave };
    (original & 0xFFFF_FF00) + 255 - wave
}

pub struct TwilightLeaves;

impl BlockTintSource for TwilightLeaves {
    fn color(&self, _: &BlockState, _: &dyn BlockMetadata) -> u32 {
        0xFF48_B518
    }

    fn color_in_world(
        &self,
        _: &BlockState,
        _: &dyn BlockMetadata,
        level: &dyn BlockAndTintGetter,
        pos: [i32; 3],
    ) -> u32 {
        level.block_tint(pos, *FOLIAGE.get().expect("foliage resolver registered"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grass_delta_preserves_vanilla_colors_and_replaces_only_blue() {
        for color in [0xFF4C_763C, 0xFF6A_7039, 0xFF12_34FF, 0xFF00_0000] {
            assert_eq!(apply_grass_delta(color, 0), color);
        }
        assert_eq!(apply_grass_delta(0xFF00_FFFF, 0xFF_0000), 0xFF00_FF00);
        assert_eq!(apply_grass_delta(0xFF00_FFFF, 0xFF_FF00), 0xFF00_FFFF);
    }

    #[test]
    fn grass_boundary_rounding_is_at_most_one_blue_step() {
        // A 3x3 blend with four enchanted and five unchanged columns.
        for enchanted_blue_sum in 0..=4 * 255 {
            for other_blue_sum in (0..=5 * 255).step_by(17) {
                let original = 0xFF12_3400 | ((4 * 255 + other_blue_sum) / 9);
                let delta = ((4 * 255 / 9) << 16) | ((enchanted_blue_sum / 9) << 8);
                let actual = apply_grass_delta(original, delta);
                let expected_blue = (enchanted_blue_sum + other_blue_sum) / 9;
                assert_eq!(actual & 0xFFFF_FF00, 0xFF12_3400);
                assert!((actual & 255).abs_diff(expected_blue) <= 1);
            }
        }
    }

    #[test]
    fn foliage_resolver_keeps_other_biomes_base_colors() {
        let info = ResolverBiome {
            temperature: 0.7,
            downfall: 0.8,
            colors: mod_api::BiomeColors {
                grass: 0x11_2233,
                foliage: 0x44_5566,
                dry_foliage: 0x77_8899,
                water: 0xAA_BBCC,
            },
        };
        for biome in [
            "minecraft:plains",
            "minecraft:swamp",
            "twilightforest:dark_forest",
        ] {
            assert_eq!(
                TwilightFoliage.color(biome, &info, -144.0, -144.0),
                0x44_5566
            );
        }
        assert_eq!(
            TwilightFoliage.color("twilightforest:enchanted_forest", &info, 8.0, 8.0),
            0x44_55FF,
        );
    }

    #[test]
    fn enchanted_rings_preserve_red_and_green() {
        assert_eq!(enchanted(0x12_3456, 8, 8), 0x12_34FF);
        assert_eq!(enchanted(0x12_3456, 24, 8), 0x12_3400);
        assert_eq!(enchanted(0x12_3456, 40, 8), 0x12_34FF);
    }

    #[test]
    fn negative_regions_and_world_border_match_java_oracle() {
        // Standalone Java evaluation of the upstream formula, including float sqrt.
        for (x, z, blue) in [
            (-1, -1, 63),
            (-128, -128, 255),
            (-129, -129, 239),
            (-144, -144, 16),
            (-256, -256, 63),
            (300, -600, 96),
            (30_000_000, -30_000_000, 0),
        ] {
            assert_eq!(enchanted(0x12_3456, x, z), 0x12_3400 + blue);
        }
    }
}

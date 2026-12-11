use mod_api::{
    BlockKey, BlockUpdateFlags, ChunkAccess, ChunkGenerator, ChunkLoadEvent, Registrar, ServerHost,
    VanillaStages,
};

use crate::grid::{Biome, Grid};

const SEA_LEVEL: i32 = 0;
const LANDING_X: i32 = 8200;
const LANDING_Z: i32 = 8200;
const LANDING_Y: i32 = 10;

const RETURN_PORTAL: [[i32; 3]; 4] = [
    [LANDING_X + 2, LANDING_Y, LANDING_Z],
    [LANDING_X + 2, LANDING_Y, LANDING_Z + 1],
    [LANDING_X + 3, LANDING_Y, LANDING_Z],
    [LANDING_X + 3, LANDING_Y, LANDING_Z + 1],
];

pub fn chunk_loaded(host: &mut dyn ServerHost, event: &ChunkLoadEvent<'_>) {
    if !event.new
        || event.dimension != crate::dimension::DIMENSION
        || event.chunk != [LANDING_X >> 4, LANDING_Z >> 4]
    {
        return;
    }
    let (Some(level), Some(portal), Some(air)) = (
        host.level(event.dimension),
        host.block_state_id(crate::runtime::PORTAL_BLOCK),
        host.block_key("minecraft:air"),
    ) else {
        return;
    };
    let mask = [Some(air), host.block_key("minecraft:cave_air")];
    let floor = host.block_state_id("minecraft:stone");
    for pos in [[LANDING_X, LANDING_Y, LANDING_Z]]
        .into_iter()
        .chain(RETURN_PORTAL)
    {
        let [x, y, z] = pos;
        if let Some(state) = floor
            && level
                .block(host, [x, y - 1, z])
                .is_some_and(|block| mask.contains(&Some(block)))
        {
            let _ = level.set_block(
                host,
                [x, y - 1, z],
                state,
                BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS,
            );
        }
        if pos != [LANDING_X, LANDING_Y, LANDING_Z]
            && level
                .block(host, pos)
                .is_some_and(|block| mask.contains(&Some(block)))
        {
            let _ = level.set_block(
                host,
                pos,
                portal,
                BlockUpdateFlags::NEIGHBORS | BlockUpdateFlags::CLIENTS,
            );
        }
    }
}

pub fn arrival() -> [f64; 3] {
    [
        LANDING_X as f64 + 0.5,
        LANDING_Y as f64,
        LANDING_Z as f64 + 0.5,
    ]
}

pub fn below_arrival([x, y, z]: [i32; 3]) -> bool {
    // Both arrival sites can be empty in worlds saved by earlier alphas.
    (y < -36 && x.abs_diff(LANDING_X) <= 8 && z.abs_diff(LANDING_Z) <= 8)
        || (y < -36 && x.abs_diff(1032) <= 8 && z.abs_diff(1032) <= 8)
}

pub struct TwilightTerrain {
    bedrock: BlockKey,
    stone: BlockKey,
    dirt: BlockKey,
    grass: BlockKey,
    gravel: BlockKey,
    water: BlockKey,
    ice: BlockKey,
    log: BlockKey,
    leaves: BlockKey,
    portal: BlockKey,
}

impl TwilightTerrain {
    pub fn new(r: &mut dyn Registrar) -> Self {
        Self {
            bedrock: r.block_key("minecraft:bedrock"),
            stone: r.block_key("minecraft:stone"),
            dirt: r.block_key("minecraft:dirt"),
            grass: r.block_key("minecraft:grass_block"),
            gravel: r.block_key("minecraft:gravel"),
            water: r.block_key("minecraft:water"),
            ice: r.block_key("minecraft:packed_ice"),
            log: r.block_key("minecraft:oak_log"),
            leaves: r.block_key("minecraft:oak_leaves"),
            portal: r.block_key(crate::runtime::PORTAL_BLOCK),
        }
    }
}

impl ChunkGenerator for TwilightTerrain {
    fn vanilla_stages(&self) -> VanillaStages {
        VanillaStages {
            structures: true,
            features: true,
            ..VanillaStages::default()
        }
    }

    fn build_terrain(&self, chunk: &mut dyn ChunkAccess) {
        let pos = chunk.pos();
        let seed = chunk.seed();
        let bottom = chunk.min_y();
        let max_y = bottom + chunk.height() - 1;
        let states = [
            self.bedrock,
            self.stone,
            self.dirt,
            self.grass,
            self.gravel,
            self.water,
            self.ice,
        ]
        .map(|block| chunk.state(block));
        let [bedrock, stone, dirt, grass, gravel, water, ice] = states;
        let portal = chunk.state(self.portal);
        let log = chunk.state(self.log);
        let leaves = chunk.state_with(self.leaves, &[("persistent", "true")]);
        let mut grid = Grid::new(seed);
        let mut trees = Vec::new();
        for dx in 0i32..16 {
            for dz in 0i32..16 {
                let x = pos.x * 16 + dx;
                let z = pos.z * 16 + dz;
                let biome = grid.key_biome(x >> 2, z >> 2);
                let top = height(&mut grid, seed, x, z).clamp(bottom + 1, max_y);
                let material = match biome {
                    Biome::Glacier => ice,
                    Biome::FinalPlateau | Biome::Thornlands => stone,
                    _ if top < SEA_LEVEL => gravel,
                    _ => grass,
                };
                chunk.set_block([x, bottom, z], bedrock);
                for y in bottom + 1..top {
                    chunk.set_block([x, y, z], if y >= top - 3 { dirt } else { stone });
                }
                chunk.set_block([x, top, z], material);
                for y in top + 1..=SEA_LEVEL.min(max_y) {
                    chunk.set_block([x, y, z], water);
                }
                if (2..=13).contains(&dx)
                    && (2..=13).contains(&dz)
                    && material == grass
                    && top > SEA_LEVEL
                    && distance_to_arrival(x, z) > 10
                    && tree_at(seed, x, z, biome)
                {
                    trees.push((x, top, z));
                }
                if RETURN_PORTAL.contains(&[x, LANDING_Y, z]) {
                    chunk.set_block([x, LANDING_Y, z], portal);
                }
            }
        }
        for (x, y, z) in trees {
            let trunk = 4 + (hash(seed, x, z) % 4) as i32;
            for dy in trunk - 2..=trunk + 1 {
                let radius = if dy > trunk { 1i32 } else { 2i32 };
                for dx in -radius..=radius {
                    for dz in -radius..=radius {
                        if dx.abs() + dz.abs() <= radius + 1 {
                            chunk.set_block([x + dx, y + dy, z + dz], leaves);
                        }
                    }
                }
            }
            for dy in 1..=trunk {
                chunk.set_block([x, y + dy, z], log);
            }
        }
    }
}

pub fn distance_to_arrival(x: i32, z: i32) -> u32 {
    x.abs_diff(LANDING_X).max(z.abs_diff(LANDING_Z))
}

/// The 26.3 biome grid supplies the terrain's depth and roughness. The column fill
/// uses smooth seeded noise until the full density graph and aquifer are available.
pub fn height(grid: &mut Grid, seed: i64, x: i32, z: i32) -> i32 {
    let distance = distance_to_arrival(x, z);
    if distance <= 4 {
        return LANDING_Y - 1;
    }
    let (depth, roughness) = crate::density::landscape(grid, x, z);
    let (depth, roughness) = (f64::from(depth), f64::from(roughness));
    let broad = noise(seed, x, z, 32);
    let detail = noise(seed ^ 0x4c79, x, z, 8);
    let natural = -1.25 + 9.0 * depth + (broad * 8.0 + detail * 3.0) * roughness;
    let blend = (f64::from(distance - 4) / 12.0).min(1.0);
    (f64::from(LANDING_Y - 1) * (1.0 - blend) + natural.clamp(-28.0, 130.0) * blend).round() as i32
}

fn tree_at(seed: i64, x: i32, z: i32, biome: Biome) -> bool {
    let frequency = match biome {
        Biome::Lake | Biome::Stream | Biome::Glacier | Biome::FinalPlateau | Biome::Thornlands => 0,
        Biome::Clearing | Biome::OakSavannah => 1,
        Biome::DarkForest | Biome::DarkForestCenter | Biome::DenseForest => 6,
        _ => 4,
    };
    let cell_x = x.div_euclid(5);
    let cell_z = z.div_euclid(5);
    let value = hash(seed ^ 0x62a0, cell_x, cell_z);
    value % 8 < frequency
        && x.rem_euclid(5) as u64 == 1 + (value >> 8) % 3
        && z.rem_euclid(5) as u64 == 1 + (value >> 12) % 3
}

fn noise(seed: i64, x: i32, z: i32, size: i32) -> f64 {
    let cell_x = x.div_euclid(size);
    let cell_z = z.div_euclid(size);
    let fraction = |coordinate: i32| {
        let value = f64::from(coordinate.rem_euclid(size)) / f64::from(size);
        value * value * (3.0 - 2.0 * value)
    };
    let sample = |x, z| (hash(seed, x, z) >> 40) as f64 / 8_388_608.0 - 1.0;
    let mix = |a, b, t| a + (b - a) * t;
    mix(
        mix(
            sample(cell_x, cell_z),
            sample(cell_x + 1, cell_z),
            fraction(x),
        ),
        mix(
            sample(cell_x, cell_z + 1),
            sample(cell_x + 1, cell_z + 1),
            fraction(x),
        ),
        fraction(z),
    )
}

fn hash(seed: i64, x: i32, z: i32) -> u64 {
    let mut value = seed as u64
        ^ (x as u64).wrapping_mul(0x9e3779b97f4a7c15)
        ^ (z as u64).wrapping_mul(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
    value ^ (value >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrival_and_return_portal_are_above_dry_level_ground() {
        let mut grid = Grid::new(1147);
        for x in LANDING_X - 4..=LANDING_X + 4 {
            for z in LANDING_Z - 4..=LANDING_Z + 4 {
                assert_eq!(height(&mut grid, 1147, x, z), LANDING_Y - 1);
            }
        }
        assert!(below_arrival([LANDING_X, -37, LANDING_Z]));
        assert!(!below_arrival([LANDING_X, LANDING_Y, LANDING_Z]));
    }

    #[test]
    fn terrain_has_varied_continuous_heights_across_negative_chunk_boundaries() {
        let mut grid = Grid::new(4066);
        let heights: Vec<_> = (-65..=65)
            .map(|x| height(&mut grid, 4066, x, -17))
            .collect();
        assert!(heights.iter().max().unwrap() - heights.iter().min().unwrap() > 5);
        assert!(
            heights
                .windows(2)
                .all(|pair| (pair[0] - pair[1]).abs() < 12)
        );
        assert_eq!(height(&mut Grid::new(4066), 4066, -16, -17), heights[49]);
    }
}

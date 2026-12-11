use std::{cell::RefCell, collections::HashMap, sync::Arc};

use mod_api::{DensityFunction, DensityFunctionType, Registrar};
use serde_json::Value;

use crate::grid::{self, Grid};

const TERRAIN_ID: &str = "twilightforest:biome_driven_terrain";
const NOISE_ID: &str = "twilightforest:biome_driven_noise";
const ARRIVAL_ID: &str = "twilightforest:arrival_plateau";
const BLEND_RADIUS: f64 = 8.75;

thread_local! {
    static SAMPLES: RefCell<Option<ColumnSamples>> = const { RefCell::new(None) };
}

struct ColumnSamples {
    seed: i64,
    grid: Grid,
    columns: HashMap<[i32; 2], (f32, f32)>,
}

pub fn register(registrar: &mut dyn Registrar) {
    registrar.register_density_function_type(TERRAIN_ID, RouterType::Terrain);
    registrar.register_density_function_type(NOISE_ID, RouterType::Noise);
    registrar.register_density_function_type(ARRIVAL_ID, ArrivalPlateau);
}

#[derive(Clone, Copy)]
enum RouterType {
    Terrain,
    Noise,
}

#[derive(Clone, Copy)]
enum RouterKind {
    Terrain { base_factor: f32, base_offset: f32 },
    Noise,
}

struct Router {
    kind: RouterKind,
    offset: [i32; 2],
}

impl DensityFunctionType for RouterType {
    fn decode(&self, json: &str) -> Result<Arc<dyn DensityFunction>, String> {
        let value: Value = serde_json::from_str(json).map_err(|error| error.to_string())?;
        if value["terrain_source"].as_str() != Some("twilightforest:biome_grid") {
            return Err("unsupported Twilight Forest terrain_source".into());
        }
        let number = |name| {
            value[name]
                .as_f64()
                .filter(|value| (-128.0..=128.0).contains(value))
                .map(|value| value as f32)
                .ok_or_else(|| format!("{name} must be a finite constant between -128 and 128"))
        };
        // The Java codecs accept these fields, but the 26.3 x/z samplers do not
        // clamp their output or multiply by depth_scalar.
        number("lower_density_bound")?;
        number("upper_density_bound")?;
        number("depth_scalar")?;
        let shift = |axis| match value.get(axis) {
            None => Ok(0),
            Some(offset) => offset
                .as_i64()
                .filter(|offset| (-32..=32).contains(offset))
                .map(|offset| offset as i32)
                .ok_or_else(|| format!("{axis} must be an integer between -32 and 32")),
        };
        let kind = match self {
            Self::Noise => RouterKind::Noise,
            Self::Terrain => RouterKind::Terrain {
                base_factor: number("base_factor")?,
                base_offset: number("base_offset")?,
            },
        };
        Ok(Arc::new(Router {
            kind,
            offset: [shift("offset_x")?, shift("offset_z")?],
        }))
    }
}

impl DensityFunction for Router {
    fn range(&self) -> [f32; 2] {
        match self.kind {
            RouterKind::Noise => [0.0, 5.0],
            // Cover the actual output, including the plateau above the upper
            // bound declared in Java. Horizon enforces this interval on sample.
            RouterKind::Terrain {
                base_factor,
                base_offset,
            } => {
                let cap = base_offset.abs() + 13.0 * (base_factor.abs() + 1.0);
                [-cap, cap]
            }
        }
    }

    fn varies_with_y(&self) -> bool {
        false
    }

    fn sample(&self, [x, _, z]: [i32; 3], seed: i64) -> f32 {
        let x = x.wrapping_add(self.offset[0]);
        let z = z.wrapping_add(self.offset[1]);
        let (depth, scale) = SAMPLES.with_borrow_mut(|cache| {
            if cache.as_ref().is_some_and(|samples| samples.seed != seed) {
                *cache = None;
            }
            let samples = cache.get_or_insert_with(|| ColumnSamples {
                seed,
                grid: Grid::new(seed),
                columns: HashMap::new(),
            });
            if samples.columns.len() == 16_384 {
                samples.columns.clear();
            }
            *samples
                .columns
                .entry([x, z])
                .or_insert_with(|| landscape(&mut samples.grid, x, z))
        });
        match self.kind {
            RouterKind::Terrain {
                base_factor,
                base_offset,
            } => base_offset + depth * base_factor + depth,
            RouterKind::Noise => scale,
        }
    }
}

struct ArrivalPlateau;

impl DensityFunctionType for ArrivalPlateau {
    fn decode(&self, _: &str) -> Result<Arc<dyn DensityFunction>, String> {
        Ok(Arc::new(Self))
    }
}

impl DensityFunction for ArrivalPlateau {
    fn range(&self) -> [f32; 2] {
        [0.0, 1.0]
    }

    fn varies_with_y(&self) -> bool {
        false
    }

    fn sample(&self, [x, _, z]: [i32; 3], _: i64) -> f32 {
        let distance = crate::terrain::distance_to_arrival(x, z);
        (1.0 - distance.saturating_sub(4) as f32 / 12.0).clamp(0.0, 1.0)
    }
}

/// 26.3's BiomeDensitySource blends the existing quart grid into block columns.
/// The loop order and f32 accumulators match TerrainSampler.sampleTerrain.
pub fn landscape(grid: &mut Grid, x: i32, z: i32) -> (f32, f32) {
    let (x, z) = (i64::from(x) - 2, i64::from(z) - 2);
    let radius_squared = BLEND_RADIUS * BLEND_RADIUS;
    let decay = f64::from(-0.4f32);
    let (mut depth, mut scale, mut depth_weight, mut scale_weight) = (0f32, 0f32, 0f32, 0f32);
    for qx in ((x - 9) >> 2)..=((x + 9) >> 2) {
        for qz in ((z - 9) >> 2)..=((z + 9) >> 2) {
            let dx = (x - qx * 4) as f64 / 4.0;
            let dz = (z - qz * 4) as f64 / 4.0;
            let distance = dx * dx + dz * dz;
            if distance >= radius_squared {
                continue;
            }
            let column = grid::landscape(grid.key_biome(qx as i32, qz as i32));
            let column_depth = f64::from(column.depth as f32);
            let column_scale = f64::from(column.scale as f32);
            let weight = radius_squared * f64::from(column.weight as f32);
            let dw = weight * (decay * (2.0 * distance + column_depth)).exp();
            let sw = weight * (decay * (2.0 * distance + column_scale)).exp();
            depth = (f64::from(depth) + column_depth * dw) as f32;
            scale = (f64::from(scale) + column_scale * sw) as f32;
            depth_weight = (f64::from(depth_weight) + dw) as f32;
            scale_weight = (f64::from(scale_weight) + sw) as f32;
        }
    }
    (depth / depth_weight, scale / scale_weight)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn water_probe_offsets_the_biome_lookup_in_block_coordinates() {
        let json = include_str!(
            "../assets/twilightforest/datapack/data/twilightforest/worldgen/density_function/raw_biome_noise.json"
        );
        let base = RouterType::Noise.decode(json).unwrap();
        let mut shifted: Value = serde_json::from_str(json).unwrap();
        shifted["offset_x"] = 4.into();
        shifted["offset_z"] = (-4).into();
        let probe = RouterType::Noise.decode(&shifted.to_string()).unwrap();
        for (x, z) in [(0, 0), (-125, 267), (453, -781)] {
            assert_eq!(
                probe.sample([x, -1, z], 4066),
                base.sample([x + 4, -1, z - 4], 4066)
            );
        }
    }

    #[test]
    fn the_plateau_flattens_the_landing_and_leaves_distant_terrain_untouched() {
        let [x, y, z] = crate::terrain::arrival().map(|pos| pos.floor() as i32);
        assert_eq!(ArrivalPlateau.sample([x, y, z], 1), 1.0);
        assert_eq!(ArrivalPlateau.sample([x + 3, y, z + 1], 1), 1.0);
        assert_eq!(ArrivalPlateau.sample([x - 10, y, z], 1), 0.5);
        assert_eq!(ArrivalPlateau.sample([x, y, z + 16], 1), 0.0);
    }

    #[test]
    fn decodes_the_two_jar_router_nodes_and_samples_a_seed_in_any_order() {
        let terrain = RouterType::Terrain.decode(include_str!(
            "../assets/twilightforest/datapack/data/twilightforest/worldgen/density_function/raw_biome_terrain.json"
        )).unwrap();
        let noise = RouterType::Noise.decode(include_str!(
            "../assets/twilightforest/datapack/data/twilightforest/worldgen/density_function/raw_biome_noise.json"
        )).unwrap();
        for seed in [4066, -7, 4066] {
            let position = [-139, 14, 228];
            let (depth, scale) = landscape(&mut Grid::new(seed), position[0], position[2]);
            assert_eq!(terrain.sample(position, seed), -1.25 + 8.0 * depth + depth);
            assert_eq!(noise.sample(position, seed), scale);
            assert_eq!(noise.sample([-139, -31, 228], seed), scale);
            assert!((noise.range()[0]..=noise.range()[1]).contains(&scale));
        }
    }

    #[test]
    fn rejects_a_nested_router_input_the_native_interop_cannot_decode() {
        assert!(
            RouterType::Terrain
                .decode(
                    r#"{
          "terrain_source":"twilightforest:biome_grid",
          "lower_density_bound":-31,"upper_density_bound":64,"depth_scalar":1,
          "base_factor":{"type":"minecraft:beardifier"},"base_offset":-1.25
        }"#
                )
                .is_err()
        );
    }
}

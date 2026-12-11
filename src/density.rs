use std::{cell::RefCell, sync::Arc};

use mod_api::{DensityFunction, DensityFunctionType, Registrar};
use serde_json::Value;

use crate::grid::{self, Grid};

const TERRAIN_ID: &str = "twilightforest:biome_driven_terrain";
const NOISE_ID: &str = "twilightforest:biome_driven_noise";
const ARRIVAL_ID: &str = "twilightforest:arrival_plateau";
const BLEND_RADIUS: f64 = 8.75;

thread_local! {
    static GRID: RefCell<Option<(i64, Grid)>> = const { RefCell::new(None) };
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
enum Router {
    Terrain { base_factor: f32, base_offset: f32 },
    Noise,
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
        let router = match self {
            Self::Noise => Router::Noise,
            Self::Terrain => Router::Terrain {
                base_factor: number("base_factor")?,
                base_offset: number("base_offset")?,
            },
        };
        Ok(Arc::new(router))
    }
}

impl DensityFunction for Router {
    fn range(&self) -> [f32; 2] {
        match self {
            Self::Noise => [0.0, 5.0],
            // Cover the actual output, including the plateau above the upper
            // bound declared in Java. Horizon enforces this interval on sample.
            Self::Terrain {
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
        let (depth, scale) = GRID.with_borrow_mut(|grid| {
            let (_, grid) = if grid.as_ref().is_some_and(|(active, _)| *active == seed) {
                grid.as_mut().unwrap()
            } else {
                grid.insert((seed, Grid::new(seed)))
            };
            landscape(grid, x, z)
        });
        match self {
            Self::Terrain {
                base_factor,
                base_offset,
            } => base_offset + depth * base_factor + depth,
            Self::Noise => scale,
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

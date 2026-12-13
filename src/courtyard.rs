use std::sync::Arc;

use mod_api::{
    BlockKey, BlockMetadata, BoundingBox, Compound, FoundStructure, GenerationContext,
    PieceContext, Registrar, StructureError, StructurePiece, StructureType, Tag,
};

const ID: &str = "twilightforest:naga_courtyard";
const RADIUS: i32 = 44;
const WALL_HEIGHT: i32 = 6;

pub fn register(r: &mut dyn Registrar) {
    let courtyard = Courtyard {
        stone: r.block_key("minecraft:stone_bricks"),
        mossy: r.block_key("minecraft:mossy_stone_bricks"),
        cracked: r.block_key("minecraft:cracked_stone_bricks"),
        hedge: r.block_key("minecraft:oak_leaves"),
        grass: r.block_key("minecraft:grass_block"),
        air: r.block_key("minecraft:air"),
        spawner: r.block_key(crate::naga::SPAWNER),
    };
    r.register_structure_type(ID, courtyard);
}

#[derive(Clone, Copy, Debug)]
struct Courtyard {
    stone: BlockKey,
    mossy: BlockKey,
    cracked: BlockKey,
    hedge: BlockKey,
    grass: BlockKey,
    air: BlockKey,
    spawner: BlockKey,
}

#[derive(Debug)]
struct Arena {
    palette: Courtyard,
    centre: [i32; 3],
}

impl StructureType for Courtyard {
    fn find_generation_point(&self, context: &mut dyn GenerationContext) -> Option<FoundStructure> {
        let chunk = context.chunk();
        let seed = context.seed();
        if !naga_chunk(seed, chunk.x, chunk.z) {
            return None;
        }
        let x = chunk.x * 16 + if chunk.x >= -8 { 8 } else { 9 };
        let z = chunk.z * 16 + if chunk.z >= -8 { 8 } else { 9 };
        if crate::terrain::distance_to_arrival(x, z) <= RADIUS as u32 + 16 {
            return None;
        }
        let heights = [(0, 0), (-24, 0), (24, 0), (0, -24), (0, 24)].map(|(dx, dz)| {
            context.base_height(x + dx, z + dz, mod_api::HeightmapType::WorldSurfaceWg) - 1
        });
        let floor = (heights.iter().sum::<i32>().div_euclid(5) + 2).max(context.sea_level() + 2);
        if floor <= context.min_y() + 16
            || floor > context.max_y() - 24
            || !context.column_has_valid_biome(x, z, floor, floor)
        {
            return None;
        }
        let centre = [x, floor, z];
        Some(FoundStructure {
            position: centre,
            pieces: vec![Arc::new(Arena {
                palette: *self,
                centre,
            })],
        })
    }

    fn load_piece(
        &self,
        _: &dyn BlockMetadata,
        tag: &Compound,
    ) -> Result<Arc<dyn StructurePiece>, StructureError> {
        let Some(Tag::IntArray(coords)) = tag.get(&"CourtCenter".into()) else {
            return Err(StructureError("missing courtyard centre".to_owned()));
        };
        let [x, y, z] = coords.as_slice() else {
            return Err(StructureError("invalid courtyard centre".to_owned()));
        };
        if x.unsigned_abs() > 30_000_000
            || z.unsigned_abs() > 30_000_000
            || !(-512..512).contains(y)
        {
            return Err(StructureError(
                "courtyard centre outside world bounds".to_owned(),
            ));
        }
        Ok(Arc::new(Arena {
            palette: *self,
            centre: [*x, *y, *z],
        }))
    }
}

impl StructurePiece for Arena {
    fn bounding_box(&self) -> BoundingBox {
        let [x, y, z] = self.centre;
        BoundingBox::new(
            [x - RADIUS, y - 16, z - RADIUS],
            [x + RADIUS, y + 24, z + RADIUS],
        )
    }

    fn add_additional_save_data(&self, tag: &mut Compound) {
        tag.insert("CourtCenter".into(), Tag::IntArray(self.centre.to_vec()));
    }

    fn post_process(&self, context: &mut dyn PieceContext) -> Result<(), StructureError> {
        let [cx, floor, cz] = self.centre;
        let bounds = context.chunk_box();
        let palette = self.palette;
        let stone = context.state(palette.stone);
        let mossy = context.state(palette.mossy);
        let cracked = context.state(palette.cracked);
        let grass = context.state(palette.grass);
        let hedge = context.state_with(palette.hedge, &[("persistent", "true")]);
        let air = context.state(palette.air);
        let spawner = context.state(palette.spawner);
        for x in bounds.min[0].max(cx - RADIUS)..=bounds.max[0].min(cx + RADIUS) {
            for z in bounds.min[2].max(cz - RADIUS)..=bounds.max[2].min(cz + RADIUS) {
                let dx = x - cx;
                let dz = z - cz;
                let ring = edge_distance(dx, dz);
                if ring > RADIUS {
                    continue;
                }
                let roof = context
                    .height(mod_api::HeightmapType::WorldSurfaceWg, x, z)
                    .unwrap_or(floor + 1)
                    .min(floor + 24);
                for y in floor + 1..roof {
                    context.set_block([x, y, z], air);
                }
                let varied = match (x.wrapping_mul(31) ^ z.wrapping_mul(23)).rem_euclid(11) {
                    0..=2 => mossy,
                    3 => cracked,
                    _ => stone,
                };
                let path = dx.abs() <= 2 || dz.abs() <= 2 || ring >= RADIUS - 3;
                context.set_block([x, floor, z], if path { varied } else { grass });
                if (dx, dz) == (0, 0) {
                    if context.set_block([x, floor + 1, z], spawner) {
                        let mut nbt = Compound::new();
                        nbt.insert("id".into(), Tag::String(crate::naga::SPAWNER_ENTITY.into()));
                        context.block_entity([x, floor + 1, z], nbt);
                    }
                }
                for y in (floor - 16..floor).rev() {
                    let Some(block) = context.block([x, y, z]) else {
                        break;
                    };
                    if context.solid_render(block) {
                        break;
                    }
                    context.set_block([x, y, z], stone);
                }
                if ring >= RADIUS - 1 {
                    for y in 1..=wall_height(dx, dz) {
                        context.set_block([x, floor + y, z], varied);
                    }
                } else if (19..=31).contains(&ring)
                    && ((dx.abs() == 12 && dz.abs() > 20) || (dz.abs() == 12 && dx.abs() > 20))
                {
                    for y in 1..=3 {
                        context.set_block([x, floor + y, z], hedge);
                    }
                }
            }
        }
        Ok(())
    }
}

fn edge_distance(x: i32, z: i32) -> i32 {
    x.abs().max(z.abs()).max((x.abs() + z.abs() + 1) / 2 + 8)
}

fn wall_height(x: i32, z: i32) -> i32 {
    if x.abs().min(z.abs()) <= 2 {
        0
    } else {
        WALL_HEIGHT + i32::from((x + z).rem_euclid(4) == 0)
    }
}

/// 26.3's legacy landmark grid: centres are jittered in each 16-chunk region.
/// The two map landmarks beside each map centre are reserved for the Naga.
fn naga_chunk(seed: i64, x: i32, z: i32) -> bool {
    landmark_at(seed, x, z) == Some(Landmark::Naga)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Landmark {
    Naga,
    Lich,
}

pub(crate) fn landmark_at(seed: i64, x: i32, z: i32) -> Option<Landmark> {
    let rx = i64::from((x + 8) >> 4);
    let rz = i64::from((z + 8) >> 4);
    let hash = (rx * 3_129_871) ^ (rz * 116_129_781);
    let hash = hash
        .wrapping_mul(hash)
        .wrapping_mul(42_317_861)
        .wrapping_add(hash.wrapping_mul(7));
    let offset = |shift| (((hash >> shift) & 3i64) - ((hash >> (shift + 3)) & 3i64)) as i32;
    let cx = rx as i32 * 16 + if rx < 0 { -offset(12) } else { offset(12) };
    let cz = rz as i32 * 16 + if rz < 0 { -offset(18) } else { offset(18) };
    if (x, z) != (cx, cz) {
        return None;
    }
    let map_x = (((x + 72) >> 4) % 8).abs();
    let map_z = (((z + 72) >> 4) % 8).abs();
    match (map_x, map_z) {
        (3 | 5, 4) => Some(Landmark::Naga),
        (4, 3 | 5) => Some(Landmark::Lich),
        _ => {
            // LegacyRandomSource.nextInt(16) and the Naga's two weighted slots.
            let seed = seed
                .wrapping_add(i64::from((x + 8) & !15) * 25_117)
                .wrapping_add(i64::from((z + 8) & !15) * 151_121);
            let random = (seed as u64 ^ 0x5deece66d)
                .wrapping_mul(0x5deece66d)
                .wrapping_add(11)
                & ((1 << 48) - 1);
            match random >> 44 {
                12 | 13 => Some(Landmark::Naga),
                14 | 15 => Some(Landmark::Lich),
                _ => None,
            }
        }
    }
}

pub(crate) fn vegetation_excluded(seed: i64, x: i32, z: i32, clearance: i32) -> bool {
    let chunk_x = x.div_euclid(16);
    let chunk_z = z.div_euclid(16);
    for cx in chunk_x - 4..=chunk_x + 4 {
        for cz in chunk_z - 4..=chunk_z + 4 {
            let radius = match landmark_at(seed, cx, cz) {
                Some(Landmark::Naga) => RADIUS,
                Some(Landmark::Lich) => crate::lich_tower::EXTENT,
                None => continue,
            };
            let center_x = cx * 16 + if cx >= -8 { 8 } else { 9 };
            let center_z = cz * 16 + if cz >= -8 { 8 } else { 9 };
            if x.abs_diff(center_x) <= (radius + clearance) as u32
                && z.abs_diff(center_z) <= (radius + clearance) as u32
            {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_nearby_map_axis_has_reserved_naga_centres() {
        for region in [-1, 1] {
            let x = region * 16;
            let starts = (x - 3..=x + 3)
                .flat_map(|x| (-3..=3).map(move |z| (x, z)))
                .filter(|&(x, z)| naga_chunk(1147, x, z))
                .collect::<Vec<_>>();
            assert_eq!(starts.len(), 1);
            assert!(naga_chunk(4066, starts[0].0, starts[0].1));
        }
    }

    #[test]
    fn walls_leave_the_four_main_paths_open() {
        for offset in [-RADIUS, RADIUS] {
            assert_eq!(edge_distance(offset, 0), RADIUS);
            assert_eq!(wall_height(offset, 0), 0);
            assert_eq!(wall_height(0, offset), 0);
            assert!(wall_height(offset, 8) >= WALL_HEIGHT);
        }
    }

    #[test]
    fn canopy_clearance_covers_courtyard_walls() {
        let (x, z) = (-32..=32)
            .flat_map(|x| (-32..=32).map(move |z| (x, z)))
            .find(|&(x, z)| naga_chunk(1147, x, z))
            .unwrap();
        let cx = x * 16 + if x >= -8 { 8 } else { 9 };
        let cz = z * 16 + if z >= -8 { 8 } else { 9 };
        assert!(vegetation_excluded(1147, cx, cz, 12));
        assert!(vegetation_excluded(1147, cx + RADIUS + 12, cz, 12));
        assert!(!vegetation_excluded(1147, cx + RADIUS + 13, cz, 12));
    }
}

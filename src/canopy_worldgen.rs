//! 11cd443 bridge: canopy decoration through the public structure worker API.
//! Plans are saved explicitly so a later generator revision cannot change saved pieces.
use crate::canopy::{Material, geometry};
use mod_api::{
    BlockKey, BlockMetadata, BoundingBox, Compound, FoundStructure, GenerationContext,
    HeightmapType, LegacyRandom, PieceContext, RandomSource, Registrar, StructureError,
    StructurePiece, StructureType, Tag,
};
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
struct Forest {
    dense: bool,
    log: BlockKey,
    wood: BlockKey,
    leaves: BlockKey,
    firefly: BlockKey,
    roots: [BlockKey; 2],
}

pub fn register(r: &mut dyn Registrar) {
    let log = r.block_key("twilightforest:canopy_log");
    let wood = r.block_key("twilightforest:canopy_wood");
    let leaves = r.block_key("twilightforest:canopy_leaves");
    let firefly = r.block_key("twilightforest:firefly");
    let roots = [
        r.block_key("twilightforest:root"),
        r.block_key("twilightforest:liveroot_block"),
    ];
    for (id, dense) in [
        ("twilightforest:canopy_grove", false),
        ("twilightforest:dense_canopy_grove", true),
    ] {
        r.register_structure_type(
            id,
            Forest {
                dense,
                log,
                wood,
                leaves,
                firefly,
                roots,
            },
        );
    }
}

#[derive(Debug)]
struct Tree {
    palette: Forest,
    origin: [i32; 3],
    plan: Vec<i32>,
    roots: Vec<i32>,
}

fn root_plan(random: &mut LegacyRandom) -> Vec<i32> {
    let mut plan = Vec::new();
    let mut occupied = std::collections::BTreeSet::new();
    for path in crate::roots::paths(random) {
        for point in path {
            let [east, height, south] = point;
            let live = occupied.insert(point) && random.next_int_bound(7).unwrap() == 6;
            plan.push((east + 3) | ((south + 3) << 3) | (-height << 6) | (i32::from(live) << 10));
        }
    }
    plan
}

fn root_point(value: i32) -> ([i32; 3], usize) {
    let depth = (value >> 6) & 15;
    (
        [(value & 7) - 3, -depth, ((value >> 3) & 7) - 3],
        (value >> 10) as usize,
    )
}

fn encode([x, y, z]: [i32; 3], material: Material) -> i32 {
    let kind = match material {
        Material::Log => 0,
        Material::Wood => 1,
        Material::Leaf(d) => i32::from(d) + 1,
        Material::Firefly(side) => 9 + i32::from(side),
    };
    (x + 12) | ((z + 12) << 5) | (y << 10) | (kind << 16)
}

fn decode(value: i32) -> Result<([i32; 3], Material), StructureError> {
    let x = value & 31;
    let z = (value >> 5) & 31;
    let y = (value >> 10) & 63;
    let kind = (value >> 16) & 15;
    if value < 0 || value >> 20 != 0 || x > 24 || z > 24 || y > 33 || kind > 12 {
        return Err(StructureError("invalid saved canopy voxel".into()));
    }
    Ok((
        [x - 12, y, z - 12],
        match kind {
            0 => Material::Log,
            1 => Material::Wood,
            9..=12 => Material::Firefly((kind - 9) as u8),
            d => Material::Leaf((d - 1) as u8),
        },
    ))
}

fn add(a: [i32; 3], b: [i32; 3]) -> [i32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

impl StructureType for Forest {
    fn find_generation_point(&self, cx: &mut dyn GenerationContext) -> Option<FoundStructure> {
        let chunk = cx.chunk();
        let attempts =
            if self.dense { 5 } else { 7 } + i32::from(cx.random().next_int_bound(10) == 9);
        let mut pieces: Vec<Arc<dyn StructurePiece>> = Vec::new();
        let mut position = None;
        for _ in 0..attempts {
            let x = chunk.x * 16 + cx.random().next_int_bound(16);
            let z = chunk.z * 16 + cx.random().next_int_bound(16);
            if crate::terrain::distance_to_arrival(x, z) <= 28
                || crate::courtyard::vegetation_excluded(cx.seed(), x, z, 12)
            {
                continue;
            }
            let y = cx.base_height(x, z, HeightmapType::OceanFloorWg);
            if y <= cx.sea_level()
                || y + 34 >= cx.max_y()
                || cx.base_height(x, z, HeightmapType::WorldSurfaceWg) > y
                || !cx.column_has_valid_biome(x, z, y, y)
            {
                continue;
            }
            if cx.random().next_float() >= if self.dense { 0.7 } else { 0.6 } {
                continue;
            }
            let origin = [x, y, z];
            let mut random = LegacyRandom::new(cx.random().next_long());
            let (_, mut blocks) = geometry(&mut random);
            crate::canopy::decorate(&mut blocks, &mut random);
            let plan = blocks.into_iter().map(|(p, m)| encode(p, m)).collect();
            position.get_or_insert(origin);
            pieces.push(Arc::new(Tree {
                palette: *self,
                origin,
                plan,
                roots: root_plan(&mut random),
            }));
        }
        Some(FoundStructure {
            position: position?,
            pieces,
        })
    }

    fn load_piece(
        &self,
        _: &dyn BlockMetadata,
        tag: &Compound,
    ) -> Result<Arc<dyn StructurePiece>, StructureError> {
        let Some(Tag::IntArray(origin)) = tag.get(&"CanopyOrigin".into()) else {
            return Err(StructureError("missing canopy origin".into()));
        };
        let [x, y, z] = origin.as_slice() else {
            return Err(StructureError("invalid canopy origin".into()));
        };
        if x.unsigned_abs() > 30_000_000
            || z.unsigned_abs() > 30_000_000
            || !(-512..512).contains(y)
        {
            return Err(StructureError("canopy origin outside world".into()));
        }
        let Some(Tag::IntArray(plan)) = tag.get(&"CanopyVoxels".into()) else {
            return Err(StructureError("missing canopy plan".into()));
        };
        if plan.is_empty() || plan.len() > 4096 {
            return Err(StructureError("invalid canopy plan size".into()));
        }
        for value in plan {
            decode(*value)?;
        }
        let roots = match tag.get(&"CanopyRoots".into()) {
            None => Vec::new(),
            Some(Tag::IntArray(values)) if values.len() <= 36 => values.clone(),
            _ => return Err(StructureError("invalid root plan".into())),
        };
        for value in &roots {
            let ([east, height, south], kind) = root_point(*value);
            if kind > 1 || east > 3 || south > 3 || !(-9..=-1).contains(&height) {
                return Err(StructureError("invalid root voxel".into()));
            }
        }
        Ok(Arc::new(Tree {
            palette: *self,
            origin: [*x, *y, *z],
            plan: plan.clone(),
            roots,
        }))
    }
}

impl StructurePiece for Tree {
    fn bounding_box(&self) -> BoundingBox {
        BoundingBox::new(
            add(
                self.origin,
                [-12, if self.roots.is_empty() { 0 } else { -9 }, -12],
            ),
            add(self.origin, [12, 33, 12]),
        )
    }
    fn add_additional_save_data(&self, tag: &mut Compound) {
        tag.insert("CanopyOrigin".into(), Tag::IntArray(self.origin.to_vec()));
        tag.insert("CanopyVoxels".into(), Tag::IntArray(self.plan.clone()));
        tag.insert("CanopyRoots".into(), Tag::IntArray(self.roots.clone()));
    }
    fn post_process(&self, cx: &mut dyn PieceContext) -> Result<(), StructureError> {
        let Some(soil) = cx.block(add(self.origin, [0, -1, 0])) else {
            return Ok(());
        };
        let name = cx.metadata().name(soil.block()).unwrap_or("");
        let rooted = matches!(
            name,
            "twilightforest:root" | "twilightforest:liveroot_block"
        );
        if !rooted
            && !matches!(
                name,
                "minecraft:grass_block"
                    | "minecraft:dirt"
                    | "minecraft:coarse_dirt"
                    | "minecraft:podzol"
                    | "minecraft:rooted_dirt"
                    | "minecraft:moss_block"
                    | "minecraft:mycelium"
            )
            || (!self.palette.dense && name == "minecraft:mycelium")
        {
            return Ok(());
        }
        let log = cx.state(self.palette.log);
        let wood = cx.state(self.palette.wood);
        let leaves: Vec<_> = (1..=7)
            .map(|d| {
                cx.state_with(
                    self.palette.leaves,
                    &[("distance", &d.to_string()), ("persistent", "false")],
                )
            })
            .collect();
        let bounds = cx.chunk_box();
        let mut insects = Vec::new();
        for value in &self.plan {
            let (relative, material) = decode(*value)?;
            let p = add(self.origin, relative);
            if (0..3).any(|axis| p[axis] < bounds.min[axis] || p[axis] > bounds.max[axis]) {
                continue;
            }
            let Some(old) = cx.block(p) else {
                continue;
            };
            let name = cx.metadata().name(old.block()).unwrap_or("");
            if !cx.is_air(old)
                && !name.ends_with("_leaves")
                && !matches!(
                    name,
                    "minecraft:short_grass"
                        | "minecraft:tall_grass"
                        | "minecraft:fern"
                        | "minecraft:large_fern"
                        | "twilightforest:fiddlehead"
                        | "twilightforest:mayapple"
                )
            {
                continue;
            }
            let state = match material {
                Material::Log => log,
                Material::Wood => wood,
                Material::Leaf(d) => leaves[usize::from(d - 1)],
                Material::Firefly(side) => {
                    if cx.is_air(old) {
                        insects.push((p, side));
                    }
                    continue;
                }
            };
            cx.set_block(p, state);
        }
        for (point, side) in insects {
            let (facing, offset) = crate::canopy::SIDES[side as usize];
            let anchor = add(point, offset.map(|delta| -delta));
            if matches!(cx.block(anchor), Some(state) if state == log || state == wood) {
                let state = cx.state_with(self.palette.firefly, &[("facing", facing)]);
                cx.set_block(point, state);
            }
        }
        let mut stopped = false;
        for value in &self.roots {
            let (relative, kind) = root_point(*value);
            if relative == [0, -1, 0] {
                stopped = false;
            }
            if stopped {
                continue;
            }
            let point = add(self.origin, relative);
            let Some(old) = cx.block(point) else {
                stopped = true;
                continue;
            };
            let name = cx.metadata().name(old.block()).unwrap_or("");
            if name.ends_with("_log")
                || matches!(
                    name,
                    "twilightforest:root" | "twilightforest:liveroot_block" | "minecraft:bedrock"
                )
            {
                continue;
            }
            if !matches!(
                name,
                "minecraft:dirt"
                    | "minecraft:grass_block"
                    | "minecraft:podzol"
                    | "minecraft:rooted_dirt"
                    | "minecraft:coarse_dirt"
                    | "minecraft:mycelium"
                    | "minecraft:moss_block"
                    | "minecraft:stone"
                    | "minecraft:deepslate"
                    | "minecraft:granite"
                    | "minecraft:andesite"
                    | "minecraft:diorite"
                    | "minecraft:tuff"
            ) {
                stopped = true;
                continue;
            }
            if (0..3).all(|axis| (bounds.min[axis]..=bounds.max[axis]).contains(&point[axis])) {
                let state = cx.state(self.palette.roots[kind]);
                cx.set_block(point, state);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_voxels_preserve_geometry_and_reject_invalid_data() {
        for x in -12..=12 {
            for z in -12..=12 {
                for y in 0..=33 {
                    for m in [
                        Material::Log,
                        Material::Wood,
                        Material::Leaf(1),
                        Material::Leaf(7),
                        Material::Firefly(0),
                        Material::Firefly(3),
                    ] {
                        assert_eq!(decode(encode([x, y, z], m)).unwrap(), ([x, y, z], m));
                    }
                }
            }
        }
        for value in [-1, 1 << 20, 31, 34 << 10, 13 << 16] {
            assert!(decode(value).is_err());
        }
    }
}

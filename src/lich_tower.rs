use std::sync::Arc;

use mod_api::{
    BlockKey, BlockMetadata, BoundingBox, Compound, FoundStructure, GenerationContext,
    PieceContext, Registrar, StructureError, StructurePiece, StructureType, Tag,
};

use crate::courtyard::{Landmark, landmark_at};

pub const ID: &str = "twilightforest:lich_tower";
pub(crate) const RADIUS: i32 = 8;
const STOREY: i32 = 7;
const ROOF: i32 = 4 * STOREY;
const TOP: i32 = ROOF + 4;

pub fn register(r: &mut dyn Registrar) {
    let tower = Tower {
        stone: r.block_key("minecraft:stone_bricks"),
        cracked: r.block_key("minecraft:cracked_stone_bricks"),
        beam: r.block_key("minecraft:dark_oak_log"),
        floor: r.block_key("minecraft:dark_oak_planks"),
        shelf: r.block_key("minecraft:bookshelf"),
        window: r.block_key("minecraft:purple_stained_glass"),
        ladder: r.block_key("minecraft:ladder"),
        light: r.block_key("minecraft:lantern"),
        air: r.block_key("minecraft:air"),
    };
    r.register_structure_type(ID, tower);
}

#[derive(Clone, Copy, Debug)]
struct Tower {
    stone: BlockKey,
    cracked: BlockKey,
    beam: BlockKey,
    floor: BlockKey,
    shelf: BlockKey,
    window: BlockKey,
    ladder: BlockKey,
    light: BlockKey,
    air: BlockKey,
}

#[derive(Debug)]
struct Keep {
    tower: Tower,
    centre: [i32; 3],
}

impl StructureType for Tower {
    fn find_generation_point(&self, cx: &mut dyn GenerationContext) -> Option<FoundStructure> {
        let chunk = cx.chunk();
        let seed = cx.seed();
        if landmark_at(seed, chunk.x, chunk.z) != Some(Landmark::Lich) {
            return None;
        }
        let x = chunk.x * 16 + if chunk.x >= -8 { 8 } else { 9 };
        let z = chunk.z * 16 + if chunk.z >= -8 { 8 } else { 9 };
        if crate::terrain::distance_to_arrival(x, z) <= 32 {
            return None;
        }
        let elevations =
            [(0, 0), (RADIUS, 0), (-RADIUS, 0), (0, RADIUS), (0, -RADIUS)].map(|(dx, dz)| {
                cx.base_height(x + dx, z + dz, mod_api::HeightmapType::WorldSurfaceWg) - 1
            });
        let ground = elevations.into_iter().max()?.max(cx.sea_level());
        if ground - 20 < cx.min_y()
            || ground + TOP >= cx.max_y()
            || !cx.column_has_valid_biome(x, z, ground, ground)
        {
            return None;
        }
        let centre = [x, ground, z];
        Some(FoundStructure {
            position: centre,
            pieces: vec![Arc::new(Keep {
                tower: *self,
                centre,
            })],
        })
    }

    fn load_piece(
        &self,
        _: &dyn BlockMetadata,
        tag: &Compound,
    ) -> Result<Arc<dyn StructurePiece>, StructureError> {
        let Some(Tag::IntArray(coords)) = tag.get(&"TowerCenter".into()) else {
            return Err(StructureError("missing Lich Tower centre".into()));
        };
        let [x, y, z] = coords.as_slice() else {
            return Err(StructureError("invalid Lich Tower centre".into()));
        };
        if x.unsigned_abs() > 30_000_000
            || z.unsigned_abs() > 30_000_000
            || !(-512..512).contains(y)
        {
            return Err(StructureError(
                "Lich Tower centre outside world bounds".into(),
            ));
        }
        Ok(Arc::new(Keep {
            tower: *self,
            centre: [*x, *y, *z],
        }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
enum Material {
    Stone,
    Cracked,
    Beam,
    Floor,
    Shelf,
    Window,
    Ladder,
    Light,
    Air,
}

fn block(dx: i32, y: i32, dz: i32) -> Material {
    let edge = dx.abs().max(dz.abs());
    if y == 0 {
        return Material::Stone;
    }
    if (dx, dz) == (0, 0) && y <= ROOF {
        return Material::Beam;
    }
    if (dx, dz) == (1, 0) && y <= ROOF {
        return Material::Ladder;
    }
    if y > ROOF {
        return if edge == RADIUS && (y <= ROOF + 2 || (dx + dz).rem_euclid(3) != 0) {
            Material::Stone
        } else {
            Material::Air
        };
    }
    if edge == RADIUS {
        if dz == RADIUS && dx.abs() <= 1 && y <= 3 {
            return Material::Air;
        }
        if dx.abs().min(dz.abs()) == 0 && (2..=4).contains(&y.rem_euclid(STOREY)) {
            return Material::Window;
        }
        return if (dx * 13 + y * 7 - dz * 11).rem_euclid(9) == 0 {
            Material::Cracked
        } else {
            Material::Stone
        };
    }
    if y.rem_euclid(STOREY) == 0 {
        return Material::Floor;
    }
    if y.rem_euclid(STOREY) == 1 && dx.abs() == 5 && dz.abs() == 5 {
        return Material::Light;
    }
    if (1..=2).contains(&y.rem_euclid(STOREY)) && dx == -7 && (2..=5).contains(&dz.abs()) {
        return Material::Shelf;
    }
    Material::Air
}

impl StructurePiece for Keep {
    fn bounding_box(&self) -> BoundingBox {
        let [x, y, z] = self.centre;
        BoundingBox::new(
            [x - RADIUS, y - 20, z - RADIUS],
            [x + RADIUS, y + TOP, z + RADIUS],
        )
    }

    fn add_additional_save_data(&self, tag: &mut Compound) {
        tag.insert("TowerCenter".into(), Tag::IntArray(self.centre.to_vec()));
    }

    fn post_process(&self, cx: &mut dyn PieceContext) -> Result<(), StructureError> {
        let t = self.tower;
        let [ox, ground, oz] = self.centre;
        let blocks = [
            cx.state(t.stone),
            cx.state(t.cracked),
            cx.state(t.beam),
            cx.state(t.floor),
            cx.state(t.shelf),
            cx.state(t.window),
            cx.state_with(t.ladder, &[("facing", "east")]),
            cx.state(t.light),
            cx.state(t.air),
        ];
        let clip = cx.chunk_box();
        for x in clip.min[0].max(ox - RADIUS)..=clip.max[0].min(ox + RADIUS) {
            for z in clip.min[2].max(oz - RADIUS)..=clip.max[2].min(oz + RADIUS) {
                for y in (ground - 20..ground).rev() {
                    if cx
                        .block([x, y, z])
                        .is_some_and(|state| cx.solid_render(state))
                    {
                        break;
                    }
                    cx.set_block([x, y, z], blocks[Material::Stone as usize]);
                }
                for y in 0..=TOP {
                    let material = block(x - ox, y, z - oz);
                    cx.set_block([x, ground + y, z], blocks[material as usize]);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entrance_has_headroom_and_the_ladder_passes_through_all_floors() {
        assert_eq!(block(0, 0, RADIUS), Material::Stone);
        assert_eq!(block(0, 1, RADIUS), Material::Air);
        assert_eq!(block(0, 2, RADIUS), Material::Air);
        for y in 1..=ROOF {
            assert_eq!(block(1, y, 0), Material::Ladder);
            assert_eq!(block(0, y, 0), Material::Beam);
        }
        assert_eq!(block(2, ROOF, 0), Material::Floor);
        assert_eq!(block(1, ROOF + 1, 0), Material::Air);
    }
}

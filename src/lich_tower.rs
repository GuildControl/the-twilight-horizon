use std::sync::Arc;

use mod_api::{
    BlockKey, BlockMetadata, BoundingBox, Compound, FoundStructure, GenerationContext,
    PieceContext, Registrar, StructureError, StructurePiece, StructureType, Tag,
};

use crate::courtyard::{Landmark, landmark_at};

pub const ID: &str = "twilightforest:lich_tower";
const RADIUS: i32 = 8;
const BRIDGE: i32 = 6;
const ROOM: i32 = 4;
pub(crate) const EXTENT: i32 = RADIUS + BRIDGE + 1 + ROOM * 2;
const SIDES: [(i32, i32); 4] = [(1, 0), (0, -1), (-1, 0), (0, 1)];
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
        chest: r.block_key("minecraft:chest"),
        spawner: r.block_key(crate::lich::SPAWNER),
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
    chest: BlockKey,
    spawner: BlockKey,
    air: BlockKey,
}

#[derive(Debug)]
struct Keep {
    tower: Tower,
    centre: [i32; 3],
    wings: bool,
}

#[derive(Debug)]
struct Wing {
    tower: Tower,
    centre: [i32; 3],
    side: usize,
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
        let mut pieces: Vec<Arc<dyn StructurePiece>> = vec![Arc::new(Keep {
            tower: *self,
            centre,
            wings: true,
        })];
        for side in 0..SIDES.len() {
            pieces.push(Arc::new(Wing {
                tower: *self,
                centre,
                side,
            }));
        }
        Some(FoundStructure {
            position: centre,
            pieces,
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
        let wings = match tag.get(&"TowerPart".into()) {
            None => false,
            Some(Tag::Int(0)) => true,
            Some(Tag::Int(part @ 1..=4)) => {
                return Ok(Arc::new(Wing {
                    tower: *self,
                    centre: [*x, *y, *z],
                    side: (*part - 1) as usize,
                }));
            }
            _ => return Err(StructureError("invalid tower part".into())),
        };
        Ok(Arc::new(Keep {
            tower: *self,
            centre: [*x, *y, *z],
            wings,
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

fn deck(side: usize) -> i32 {
    [STOREY, STOREY * 2, STOREY * 2, STOREY * 3][side]
}

fn doorway(east: i32, height: i32, south: i32) -> bool {
    SIDES.iter().enumerate().any(|(side, &(dx, dz))| {
        east * dx + south * dz == RADIUS
            && (east * dz - south * dx).abs() <= 1
            && (1..=3).contains(&(height - deck(side)))
    })
}

fn wing_block(distance: i32, lateral: i32, height: i32) -> Option<Material> {
    let width = lateral.abs();
    if distance <= RADIUS + BRIDGE {
        if width > 2 || !(0..=4).contains(&height) {
            return None;
        }
        return Some(match (width, height) {
            (_, 0) | (2, 1) => Material::Stone,
            (2, 2) if distance == RADIUS + 3 => Material::Light,
            _ => Material::Air,
        });
    }
    let forward = distance - (EXTENT - ROOM);
    let edge = forward.abs().max(width);
    if height < 0 {
        return (edge <= ROOM + height).then_some(Material::Stone);
    }
    if height >= STOREY {
        let radius = ROOM - (height - STOREY);
        return (edge <= radius).then_some(if edge == radius {
            Material::Beam
        } else {
            Material::Floor
        });
    }
    if height == 0 {
        return Some(Material::Floor);
    }
    if edge == ROOM {
        if forward == -ROOM && width <= 1 && height <= 3 {
            return Some(Material::Air);
        }
        if (2..=4).contains(&height) && (forward == 0 || (forward == ROOM && width == 0)) {
            return Some(Material::Window);
        }
        return Some(if width == ROOM && forward.abs() == ROOM {
            Material::Beam
        } else {
            Material::Stone
        });
    }
    if width == ROOM - 1 && forward.abs() >= 1 && height <= 3 {
        return Some(Material::Shelf);
    }
    if forward == 3 && width == 2 && height == 1 {
        return Some(Material::Light);
    }
    Some(Material::Air)
}

impl Wing {
    fn pos(&self, distance: i32, lateral: i32, height: i32) -> [i32; 3] {
        let (dx, dz) = SIDES[self.side];
        let [east, base, south] = self.centre;
        [
            east + dx * distance - dz * lateral,
            base + deck(self.side) + height,
            south + dz * distance + dx * lateral,
        ]
    }
}

impl StructurePiece for Wing {
    fn bounding_box(&self) -> BoundingBox {
        let start = self.pos(RADIUS + 1, -ROOM, -ROOM);
        let end = self.pos(EXTENT, ROOM, STOREY + ROOM);
        BoundingBox::new(
            std::array::from_fn(|axis| start[axis].min(end[axis])),
            std::array::from_fn(|axis| start[axis].max(end[axis])),
        )
    }

    fn add_additional_save_data(&self, tag: &mut Compound) {
        tag.insert("TowerCenter".into(), Tag::IntArray(self.centre.to_vec()));
        tag.insert("TowerPart".into(), Tag::Int(self.side as i32 + 1));
    }

    fn post_process(&self, cx: &mut dyn PieceContext) -> Result<(), StructureError> {
        let clip = cx.chunk_box();
        let blocks = self.tower.palette(cx);
        for distance in RADIUS + 1..=EXTENT {
            for lateral in -ROOM..=ROOM {
                let [east, base, south] = self.pos(distance, lateral, 0);
                if !(clip.min[0]..=clip.max[0]).contains(&east)
                    || !(clip.min[2]..=clip.max[2]).contains(&south)
                {
                    continue;
                }
                for height in -ROOM..=STOREY + ROOM {
                    if distance == EXTENT - 1 && lateral == 0 && height == 1 {
                        let facing = ["west", "south", "east", "north"][self.side];
                        let chest = cx.state_with(self.tower.chest, &[("facing", facing)]);
                        let pos = [east, base + height, south];
                        if cx.set_block(pos, chest) {
                            let mut nbt = Compound::new();
                            nbt.insert("id".into(), Tag::String("minecraft:chest".into()));
                            nbt.insert(
                                "LootTable".into(),
                                Tag::String("twilightforest:chests/tower_library".into()),
                            );
                            nbt.insert("LootTableSeed".into(), Tag::Long(cx.random().next_long()));
                            cx.block_entity(pos, nbt);
                        }
                        continue;
                    }
                    if let Some(material) = wing_block(distance, lateral, height) {
                        cx.set_block([east, base + height, south], blocks[material as usize]);
                    }
                }
            }
        }
        Ok(())
    }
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
        if self.wings {
            tag.insert("TowerPart".into(), Tag::Int(0));
        }
    }

    fn post_process(&self, cx: &mut dyn PieceContext) -> Result<(), StructureError> {
        let [ox, ground, oz] = self.centre;
        let blocks = self.tower.palette(cx);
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
                    if self.wings && (x - ox, y, z - oz) == (0, ROOF + 1, -3) {
                        let point = [x, ground + y, z];
                        let state = cx.state(self.tower.spawner);
                        if cx.set_block(point, state) {
                            let mut nbt = Compound::new();
                            nbt.insert(
                                "id".into(),
                                Tag::String(crate::lich::SPAWNER_ENTITY.into()),
                            );
                            cx.block_entity(point, nbt);
                        }
                        continue;
                    }
                    let material = if self.wings && doorway(x - ox, y, z - oz) {
                        Material::Air
                    } else {
                        block(x - ox, y, z - oz)
                    };
                    cx.set_block([x, ground + y, z], blocks[material as usize]);
                }
            }
        }
        Ok(())
    }
}

impl Tower {
    fn palette(self, cx: &dyn PieceContext) -> [mod_api::BlockState; 9] {
        [
            cx.state(self.stone),
            cx.state(self.cracked),
            cx.state(self.beam),
            cx.state(self.floor),
            cx.state(self.shelf),
            cx.state(self.window),
            cx.state_with(self.ladder, &[("facing", "east")]),
            cx.state(self.light),
            cx.state(self.air),
        ]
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

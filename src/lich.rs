use crate::naga::{distance_squared, nearby_players};
use mod_api::{
    BlockEntityDrawContext, BlockEntityPart, BlockEntityTickEvent, BlockEntityTickReply,
    BlockEntityTicksEvent, BlockPart, Compound, CubeFace, EntityRenderState, EntityRenderer,
    EntityTickPostEvent, Host, RegisterEntityRenderersEvent, Registrar, ServerHost, Tag,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
mod entourage;
mod drain;
pub use drain::PARTICLES;
pub use entourage::{MINION, SHADOW};

const SHIELDS: u8 = 6;
const BROKEN: &str = "twilightforest.lich.broken.";
static REMAINING: Mutex<BTreeMap<u32, u8>> = Mutex::new(BTreeMap::new());

pub fn forget(id: u32) {
    drain::forget(id);
    REMAINING.lock().unwrap().remove(&id);
}

fn breaks_shield(source: &str, damage: f32) -> bool {
    damage > 2.0
        && matches!(
            source,
            "twilightforest:lich_bolt"
                | "twilightforest:twilight_scepter"
                | "minecraft:magic"
                | "minecraft:indirect_magic"
                | "minecraft:sonic_boom"
        )
}

pub fn incoming(event: &mod_api::LivingIncomingDamageEvent<'_>) -> mod_api::Flow {
    if event.kind != ID
        || matches!(
            event.source.damage_type,
            "minecraft:generic_kill" | "minecraft:out_of_world"
        )
    {
        return mod_api::Flow::Continue;
    }
    let mut remaining = REMAINING.lock().unwrap();
    let count = remaining.entry(event.entity as u32).or_insert(SHIELDS);
    if *count == 0 {
        return mod_api::Flow::Continue;
    }
    if breaks_shield(event.source.damage_type, event.container.new_damage()) {
        *count -= 1;
    }
    mod_api::Flow::Cancel
}

fn sync_shields(host: &mut dyn ServerHost, id: u32, entity: mod_api::EntityRef) -> u8 {
    let tags = entity.tags(host).unwrap_or_default();
    let saved = tags
        .iter()
        .filter_map(|tag| tag.strip_prefix(BROKEN)?.parse::<u8>().ok())
        .filter(|value| *value <= SHIELDS)
        .max()
        .unwrap_or(0);
    let count = {
        let mut remaining = REMAINING.lock().unwrap();
        let count = remaining.entry(id).or_insert(SHIELDS - saved);
        *count = (*count).min(SHIELDS - saved);
        *count
    };
    if SHIELDS - count > saved {
        let _ = entity.add_tag(host, &format!("{BROKEN}{}", SHIELDS - count));
    }
    count
}

pub const ID: &str = "twilightforest:lich";
pub const SPAWNER: &str = "twilightforest:lich_boss_spawner";
pub const SPAWNER_ENTITY: &str = "twilightforest:lich_spawner";

pub fn register(registrar: &mut dyn Registrar) {
    registrar.entity_tick_each(SHADOW);
    registrar.entity_tick_each(MINION);
    let spawner = registrar
        .block_entity_type(SPAWNER_ENTITY)
        .blocks(&[SPAWNER])
        .build();
    registrar
        .block_entity_part(&spawner, Spawner)
        .expect("Lich spawner registration");
    registrar.entity_tick_each(ID);
}

struct Spawner;

#[mod_api::horizon_part]
impl BlockPart for Spawner {}

#[mod_api::horizon_part]
impl BlockEntityPart for Spawner {
    fn block_entity_ticks(&self, _: &dyn Host, event: &mut BlockEntityTicksEvent<'_>) {
        event.ticks = true;
    }

    fn block_entity_tick(&self, host: &mut dyn ServerHost, event: &mut BlockEntityTickEvent<'_>) {
        *event.reply = BlockEntityTickReply::Unchanged;
        let dimension = crate::dimension::DIMENSION;
        let Some(level) = host.level(dimension) else {
            return;
        };
        if event.entity.nbt.contains_key(&"SpawnedLich".into())
            || !matches!(level.difficulty(host), Some("easy" | "normal" | "hard"))
            || !host
                .block_key(SPAWNER)
                .is_some_and(|key| level.block(host, event.pos) == Some(key))
        {
            return;
        }
        let [east, height, south] = event.pos.map(f64::from);
        let centre = [east + 0.5, height + 0.5, south + 0.5];
        let players = nearby_players(host, dimension, centre);
        let nearest = players.iter().map(|(_, pos)| *pos).min_by(|left, right| {
            distance_squared(centre, *left).total_cmp(&distance_squared(centre, *right))
        });
        if !nearest.is_some_and(|pos| pos[1] > height - 4.0 && distance_squared(centre, pos) < 81.0)
        {
            return;
        }
        let mut data = Compound::new();
        data.insert("PersistenceRequired".into(), Tag::Byte(1));
        let position = [centre[0], height + 1.0, centre[2]];
        if let Some(id) = host.summon(dimension, ID, position, data) {
            if let Some(mob) = host.entity(id).and_then(|entity| host.mob(entity)) {
                let _ = mob.set_ai_paused(host, true);
            }
            if let Some(living) = host.entity(id).and_then(|entity| host.living(entity)) {
                let _ = living.set_health(host, 100.0);
            }
            event.entity.nbt.insert("SpawnedLich".into(), Tag::Byte(1));
            *event.reply = BlockEntityTickReply::Changed;
            let _ = level.remove_block(host, event.pos, false);
        }
    }
}

pub fn tick(host: &mut dyn ServerHost, event: &EntityTickPostEvent<'_>) {
    if matches!(event.kind, SHADOW | MINION) {
        entourage::tick(host, event);
        return;
    }
    if event.kind != ID {
        return;
    }
    let Some(entity) = host.entity(event.entity) else {
        return;
    };
    let Some(living) = host.living(entity) else {
        return;
    };
    let Some(pos) = entity.position(host) else {
        return;
    };
    let Some(ticks) = entity.tick_count(host) else {
        return;
    };
    if living.alive(host) != Some(true) {
        crate::naga::remove_bar(host, ID, event.entity);
        return;
    }
    let players = nearby_players(host, event.dimension, pos);
    let shields = sync_shields(host, event.entity, entity);
    if ticks % 10 == 0 {
        let (value, maximum) = if shields > 0 {
            (f32::from(shields), f32::from(SHIELDS))
        } else {
            (living.health(host).unwrap_or_default(), 100.0)
        };
        crate::naga::update_bar(host, ID, event.entity, value, maximum, &players);
    }
    if drain::tick(host, event, entity, living, pos, ticks) {
        return;
    }
    let Some((player, target)) = players
        .into_iter()
        .filter(|(player, point)| {
            distance_squared(pos, *point) < 400.0
                && living.has_line_of_sight(host, player.entity()) == Some(true)
        })
        .min_by(|(_, left), (_, right)| {
            distance_squared(pos, *left).total_cmp(&distance_squared(pos, *right))
        })
    else {
        return;
    };
    let yaw = (pos[0] - target[0]).atan2(target[2] - pos[2]).to_degrees();
    let _ = entity.set_rotation(host, yaw as f32, 0.0);
    if shields > 0 {
        if ticks % 100 == 80 {
            entourage::shadows(host, event.dimension, entity, pos, target, ticks);
        } else if ticks % 100 == 40 {
            crate::lich_bolt::fire(host, event.dimension, entity, pos, target, 3);
        }
    } else if ticks % 15 == 0 {
        if entourage::summon_minions(host, event.dimension, entity, pos, target, ticks) {
            if ticks % 60 == 0 {
                crate::lich_bolt::fire(host, event.dimension, entity, pos, target, 2);
            }
        } else if let Some(mob) = host.mob(entity) {
            let _ = mob.set_ai_paused(host, false);
            let victim = host.living(player.entity());
            let _ = mob.set_target(host, victim);
        }
        if distance_squared(pos, target) < 6.25
            && host.mob(entity).and_then(|mob| mob.ai_paused(host)) == Some(true)
        {
            let _ = player.entity().hurt(
                host,
                "minecraft:mob_attack",
                3.0,
                Some(entity),
                Some(entity),
            );
        }
    }
}

pub fn renderer(event: &mut RegisterEntityRenderersEvent<'_>) {
    event
        .renderers
        .register(ID.into(), Arc::new(LichRenderer(false)));
    event
        .renderers
        .register(SHADOW.into(), Arc::new(LichRenderer(true)));
    entourage::renderer(event);
}

struct LichRenderer(bool);

impl EntityRenderer for LichRenderer {
    fn submit(
        &self,
        entity: &EntityRenderState,
        draw: &mut dyn BlockEntityDrawContext,
    ) -> Result<(), String> {
        let robe = Some(CubeFace::new(if self.0 {
            "minecraft:block/black_wool"
        } else {
            "minecraft:block/purple_wool"
        }));
        let skull = Some(CubeFace::new("minecraft:block/bone_block_side"));
        let gold = Some(CubeFace::new("minecraft:block/gold_block"));
        let eyes = Some(CubeFace::new("minecraft:block/redstone_block"));
        draw.rotate_about([0.0, 1.0, 0.0], -entity.yaw, [0.0; 3]);
        draw.cube(
            [-0.32, 0.12, -0.21],
            [0.32, 1.42, 0.21],
            [robe; 6],
            0xFFFFFF,
        );
        draw.cube(
            [-0.26, 1.42, -0.26],
            [0.26, 1.92, 0.26],
            [skull; 6],
            0xFFFFFF,
        );
        draw.cube(
            [-0.29, 1.84, -0.29],
            [0.29, 1.97, 0.29],
            [gold; 6],
            0xFFFFFF,
        );
        for side in [-1.0, 1.0] {
            let eye = side * 0.13;
            draw.cube(
                [eye - 0.06, 1.61, 0.26],
                [eye + 0.06, 1.69, 0.27],
                [eyes; 6],
                0xFFFFFF,
            );
            let arm = side * 0.41;
            draw.cube(
                [arm - 0.08, 1.16, -0.1],
                [arm + 0.08, 1.36, 0.43],
                [robe; 6],
                0xFFFFFF,
            );
            draw.cube(
                [arm - 0.07, 1.19, 0.43],
                [arm + 0.07, 1.33, 0.58],
                [skull; 6],
                0xFFFFFF,
            );
        }
        Ok(())
    }
}

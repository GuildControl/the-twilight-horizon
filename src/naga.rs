use std::sync::Arc;

use mod_api::{
    BlockEntityDrawContext, BlockEntityPart, BlockEntityTickEvent, BlockEntityTickReply,
    BlockEntityTicksEvent, BlockPart, BossBarColor, BossBarOverlay, Compound, CubeFace,
    EntityRenderState, EntityRenderer, EntityTickPostEvent, GameMode, Host, Identifier, ItemStack,
    LootDropsEvent, PlayerRef, RegisterEntityRenderersEvent, Registrar, ServerHost, Tag, Text,
};

pub const ID: &str = "twilightforest:naga";
pub const SPAWNER: &str = "twilightforest:naga_boss_spawner";
pub const SPAWNER_ENTITY: &str = "twilightforest:naga_spawner";
const HOME: &str = "twilightforest.naga_home.";
const NOTICE_DISTANCE: f64 = 50.0;
const RADIUS: f64 = 40.0;
const ATTACK_PERIOD: i32 = 120;
const CHARGE_TICKS: i32 = 32;

pub fn register(r: &mut dyn Registrar) {
    let spawner = r
        .block_entity_type(SPAWNER_ENTITY)
        .blocks(&[SPAWNER])
        .build();
    r.block_entity_part(&spawner, Spawner)
        .expect("Naga spawner owns its block entity type");
    r.entity_tick_each(ID);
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
        if event.entity.nbt.contains_key(&"SpawnedNaga".into()) {
            return;
        }
        let dimension = crate::dimension::DIMENSION;
        let Some(level) = host.level(dimension) else {
            return;
        };
        let Some(spawner) = host.block_key(SPAWNER) else {
            return;
        };
        if level.block(host, event.pos) != Some(spawner) {
            return;
        }
        let Some(difficulty) = level.difficulty(host) else {
            return;
        };
        let Some(health) = health_for_difficulty(difficulty) else {
            return;
        };
        let [x, y, z] = event.pos;
        let position = [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5];
        if nearby_players(host, dimension, position).is_empty() {
            return;
        }
        let mut nbt = Compound::new();
        nbt.insert("NoAI".into(), Tag::Byte(1));
        nbt.insert("PersistenceRequired".into(), Tag::Byte(1));
        nbt.insert(
            "Tags".into(),
            Tag::List(vec![Tag::String(
                format!("{HOME}{x}.{y}.{z}").as_str().into(),
            )]),
        );
        if let Some(id) = host.summon(dimension, ID, position, nbt) {
            if let Some(living) = host.entity(id).and_then(|entity| host.living(entity)) {
                let _ = living.set_attribute_base(host, "minecraft:max_health", f64::from(health));
                let _ = living.set_health(host, health);
            }
            event.entity.nbt.insert("SpawnedNaga".into(), Tag::Byte(1));
            *event.reply = BlockEntityTickReply::Changed;
            let _ = level.remove_block(host, event.pos, false);
        }
    }
}

fn health_for_difficulty(difficulty: &str) -> Option<f32> {
    match difficulty {
        "easy" => Some(120.0),
        "normal" => Some(200.0),
        "hard" => Some(250.0),
        _ => None,
    }
}

pub(crate) fn nearby_players(
    host: &dyn ServerHost,
    dimension: &str,
    centre: [f64; 3],
) -> Vec<(PlayerRef, [f64; 3])> {
    host.players()
        .server_players()
        .into_iter()
        .filter_map(|player| {
            if player.dimension(host)?.to_string() != dimension
                || !matches!(
                    player.game_mode(host),
                    Some(GameMode::Survival | GameMode::Adventure)
                )
                || host.living(player.entity())?.alive(host) != Some(true)
            {
                return None;
            }
            let pos = player.entity().position(host)?;
            (distance_squared(centre, pos) <= NOTICE_DISTANCE * NOTICE_DISTANCE)
                .then_some((player, pos))
        })
        .collect()
}

pub fn tick(host: &mut dyn ServerHost, event: &EntityTickPostEvent<'_>) {
    if event.kind != ID {
        return;
    }
    let Some(entity) = host.entity(event.entity) else {
        return;
    };
    let Some((pos, living, ticks)) = entity
        .position(host)
        .zip(host.living(entity))
        .zip(entity.tick_count(host))
        .map(|((pos, living), ticks)| (pos, living, ticks))
    else {
        return;
    };
    let health = living.health(host).unwrap_or_default();
    if health <= 0.0 {
        remove_bar(host, ID, event.entity);
        return;
    }
    let max_health = living.max_health(host).unwrap_or(120.0);
    let home = entity
        .tags(host)
        .and_then(|tags| tags.iter().find_map(|tag| parse_home(tag)));
    let players = nearby_players(host, event.dimension, home.unwrap_or(pos));
    if ticks % 10 == 0 {
        update_bar(host, ID, event.entity, health, max_health, &players);
    }
    let target = players
        .iter()
        .filter(|(_, position)| {
            home.is_none_or(|home| distance_squared(home, *position) < RADIUS * RADIUS)
        })
        .min_by(|(_, a), (_, b)| distance_squared(pos, *a).total_cmp(&distance_squared(pos, *b)));
    let returning = home.is_some_and(|home| distance_squared(home, pos) > RADIUS * RADIUS);
    let phase = ticks.rem_euclid(ATTACK_PERIOD);
    let charging = phase < CHARGE_TICKS;
    let heading = if returning {
        home.map(|home| direction(pos, home))
    } else {
        target.map(|(_, target)| {
            let [x, z] = direction(pos, *target);
            if charging {
                [x, z]
            } else {
                [x * 0.32 - z * 0.95, z * 0.32 + x * 0.95]
            }
        })
    };
    if let Some([x, z]) = heading {
        let speed =
            if charging { 0.54 } else { 0.29 } + 0.22 * f64::from(1.0 - health / max_health);
        if let Some([_, y, _]) = entity.velocity(host) {
            let _ = entity.set_velocity(host, [x * speed, y, z * speed]);
        }
        let _ = entity.set_rotation(host, (-x).atan2(z).to_degrees() as f32, 0.0);
    }
    if charging
        && !returning
        && phase % 12 == 0
        && let Some((player, target)) = target
        && distance_squared(pos, *target) < 6.25
        && living.has_line_of_sight(host, player.entity()) == Some(true)
    {
        let _ = player.entity().hurt(
            host,
            "minecraft:mob_attack",
            5.0,
            Some(entity),
            Some(entity),
        );
    }
}

fn parse_home(tag: &str) -> Option<[f64; 3]> {
    let mut parts = tag.strip_prefix(HOME)?.split('.');
    let x = parts.next()?.parse::<i32>().ok()?;
    let y = parts.next()?.parse::<i32>().ok()?;
    let z = parts.next()?.parse::<i32>().ok()?;
    parts
        .next()
        .is_none()
        .then_some([f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5])
}

pub(crate) fn distance_squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn direction(from: [f64; 3], to: [f64; 3]) -> [f64; 2] {
    let x = to[0] - from[0];
    let z = to[2] - from[2];
    let length = x.hypot(z).max(0.001);
    [x / length, z / length]
}

pub(crate) fn update_bar(
    host: &mut dyn ServerHost,
    kind: &str,
    id: u32,
    health: f32,
    maximum: f32,
    players: &[(PlayerRef, [f64; 3])],
) {
    let key = format!("{kind}/{id}");
    if players.is_empty() {
        remove_bar(host, kind, id);
        return;
    }
    let Some(bar) = host.boss_bar(&key).or_else(|| {
        let (title, color) = if kind == crate::lich::ID {
            ("entity.twilightforest.lich", BossBarColor::Purple)
        } else {
            ("entity.twilightforest.naga", BossBarColor::Green)
        };
        let bar = host
            .create_boss_bar(&key, Text::translate(title, vec![]))
            .ok()??;
        let _ = bar.set_color(host, color);
        let _ = bar.set_overlay(host, BossBarOverlay::Notched10);
        Some(bar)
    }) else {
        return;
    };
    let _ = bar.set_max(host, maximum.ceil() as i32);
    let _ = bar.set_value(host, health.ceil() as i32);
    let previous = bar.players(host).unwrap_or_default();
    for player in previous
        .iter()
        .filter(|player| !players.iter().any(|(wanted, _)| wanted == *player))
    {
        let _ = bar.remove_player(host, *player);
    }
    for (player, _) in players
        .iter()
        .filter(|(player, _)| !previous.contains(player))
    {
        let _ = bar.add_player(host, *player);
    }
}

pub fn remove_bar(host: &mut dyn ServerHost, kind: &str, id: u32) {
    if let Some(bar) = host.boss_bar(&format!("{kind}/{id}")) {
        let _ = bar.remove(host);
    }
}

pub fn loot(host: &dyn ServerHost, event: &mut LootDropsEvent<'_>) {
    let Some((id, ID)) = event.context.entity else {
        return;
    };
    if event.context.table.is_empty()
        || event.context.table == "twilightforest:entities/naga"
        || event.context.damage_source.is_none()
    {
        return;
    }
    let item = |name, count| {
        host.item_key(&Identifier::parse(name).ok()?)
            .and_then(|key| ItemStack::new(key, count))
    };
    if let (Some(scales), Some(trophy)) = (
        item("twilightforest:naga_scale", 6 + id % 6),
        item("twilightforest:naga_trophy", 1),
    ) {
        *event.drops = vec![scales, trophy];
    }
}

pub fn renderer(event: &mut RegisterEntityRenderersEvent<'_>) {
    event.renderers.register(ID.into(), Arc::new(NagaRenderer));
}

struct NagaRenderer;

impl EntityRenderer for NagaRenderer {
    fn submit(
        &self,
        entity: &EntityRenderState,
        draw: &mut dyn BlockEntityDrawContext,
    ) -> Result<(), String> {
        let scales = Some(CubeFace::new("minecraft:block/moss_block"));
        let plates = Some(CubeFace::new("minecraft:block/green_terracotta"));
        let eyes = Some(CubeFace::new("minecraft:block/redstone_block"));
        draw.rotate_about([0.0, 1.0, 0.0], -entity.yaw, [0.0; 3]);
        for i in (0..12).rev() {
            let i = i as f32;
            let width = 0.78 - i * 0.035;
            let z = -0.75 - i * 0.90;
            let x = (entity.age * 0.24 - i * 0.72).sin() * i.min(5.0) * 0.11;
            let y = 0.64 - i * 0.030;
            draw.cube(
                [x - width, 0.05, z - 0.44],
                [x + width, y, z + 0.44],
                [scales; 6],
                0xFFFFFF,
            );
        }
        draw.cube(
            [-1.0, 0.12, -0.90],
            [1.0, 1.22, 1.10],
            [plates; 6],
            0xFFFFFF,
        );
        for x in [-0.76, 0.48] {
            draw.cube([x, 0.76, 1.09], [x + 0.28, 1.02, 1.12], [eyes; 6], 0xFFFFFF);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_boss_uses_the_difficulty_health_and_does_not_spawn_on_peaceful() {
        assert_eq!(health_for_difficulty("peaceful"), None);
        assert_eq!(health_for_difficulty("easy"), Some(120.0));
        assert_eq!(health_for_difficulty("normal"), Some(200.0));
        assert_eq!(health_for_difficulty("hard"), Some(250.0));
    }

    #[test]
    fn arena_home_round_trips_negative_coordinates() {
        assert_eq!(
            parse_home("twilightforest.naga_home.-24.13.-8"),
            Some([-23.5, 13.0, -7.5])
        );
        assert_eq!(parse_home("twilightforest.naga_home.1.2.3.4"), None);
    }
}

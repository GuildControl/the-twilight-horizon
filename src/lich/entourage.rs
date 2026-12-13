use crate::naga::{distance_squared, nearby_players};
use mod_api::{
    BlockEntityDrawContext, Compound, CubeFace, EntityRef, EntityRenderState, EntityRenderer,
    EntityTickPostEvent, EntityUuid, RegisterEntityRenderersEvent, ServerHost, Tag,
};
use std::sync::Arc;

pub const SHADOW: &str = "twilightforest:lich_shadow";
pub const MINION: &str = "twilightforest:lich_minion";
pub(super) const MASTER: &str = "twilightforest.lich.master.";
const SUMMONED: &str = "twilightforest.lich.summoned.";
type Point = [f64; 3];

fn destination(
    host: &dyn ServerHost,
    dimension: &str,
    pos: Point,
    target: Point,
    step: i32,
) -> Option<Point> {
    let level = host.level(dimension)?;
    let offsets = [
        (5, 0),
        (3, 4),
        (0, 5),
        (-4, 3),
        (-5, 0),
        (-3, -4),
        (0, -5),
        (4, -3),
    ];
    for index in 0..8 {
        let (east, south) = offsets[(step + index).rem_euclid(8) as usize];
        let x = target[0].floor() + 0.5 + f64::from(east);
        let z = target[2].floor() + 0.5 + f64::from(south);
        let y = pos[1].round();
        if distance_squared(pos, [x, y, z]) < 4.0 {
            continue;
        }
        if level.has_collisions(host, [x - 0.35, y, z - 0.35, x + 0.35, y + 2.1, z + 0.35])
            != Some(false)
            || level.has_collisions(host, [x - 0.25, y - 0.2, z - 0.25, x + 0.25, y, z + 0.25])
                != Some(true)
        {
            continue;
        }
        if level
            .clip(
                host,
                [x, y + 1.5, z],
                [target[0], target[1] + 1.5, target[2]],
                mod_api::ClipBlock::Collider,
                mod_api::ClipFluid::None,
            )
            .is_some_and(|hit| hit.miss)
            && level
                .entities_in(host, [x - 0.6, y, z - 0.6], [x + 0.6, y + 2.0, z + 0.6])
                .is_some_and(|entities| entities.is_empty())
        {
            return Some([x, y, z]);
        }
    }
    None
}

fn followers(
    host: &mut dyn ServerHost,
    dimension: &str,
    master: EntityRef,
    pos: Point,
    kind: &str,
) -> Option<(String, Vec<EntityRef>)> {
    let tag = format!("{MASTER}{}", master.uuid(host)?);
    let entities = host.level(dimension)?.entities_in(
        host,
        pos.map(|value| value - 48.0),
        pos.map(|value| value + 48.0),
    )?;
    let matching = entities
        .into_iter()
        .filter(|entity| {
            entity.kind(host).is_some_and(|key| key.id(host) == kind)
                && entity.tags(host).is_some_and(|tags| tags.contains(&tag))
                && host.living(*entity).and_then(|living| living.alive(host)) == Some(true)
        })
        .collect();
    Some((tag, matching))
}

fn spawn(host: &mut dyn ServerHost, dimension: &str, kind: &str, tag: &str, point: Point) -> bool {
    let mut data = Compound::new();
    data.insert("Tags".into(), Tag::List(vec![Tag::String(tag.into())]));
    data.insert("PersistenceRequired".into(), Tag::Byte(1));
    let Some(id) = host.summon(dimension, kind, point, data) else {
        return false;
    };
    if kind == SHADOW
        && let Some(mob) = host.entity(id).and_then(|entity| host.mob(entity))
    {
        let _ = mob.set_ai_paused(host, true);
    }
    true
}

pub fn shadows(
    host: &mut dyn ServerHost,
    dimension: &str,
    master: EntityRef,
    pos: Point,
    target: Point,
    ticks: i32,
) {
    let Some((tag, clones)) = followers(host, dimension, master, pos, SHADOW) else {
        return;
    };
    let step = ticks / 100 * 3;
    if let Some(point) = destination(host, dimension, pos, target, step) {
        let _ = master.teleport_to(host, point, None);
    }
    for (index, clone) in clones.iter().enumerate() {
        if let Some(point) = destination(host, dimension, pos, target, step + 2 + index as i32 * 2)
        {
            let _ = clone.teleport_to(host, point, None);
        }
    }
    if clones.len() < 2
        && let Some(point) = destination(host, dimension, pos, target, step + 5)
    {
        spawn(host, dimension, SHADOW, &tag, point);
    }
}

pub fn summon_minions(
    host: &mut dyn ServerHost,
    dimension: &str,
    master: EntityRef,
    pos: Point,
    target: Point,
    ticks: i32,
) -> bool {
    let Some((tag, minions)) = followers(host, dimension, master, pos, MINION) else {
        return true;
    };
    let count = master
        .tags(host)
        .unwrap_or_default()
        .iter()
        .filter_map(|tag| tag.strip_prefix(SUMMONED)?.parse::<u8>().ok())
        .max()
        .unwrap_or(0);
    if count >= 9 {
        return !minions.is_empty();
    }
    if minions.len() < 3
        && let Some(point) = destination(host, dimension, pos, target, ticks / 15)
        && spawn(host, dimension, MINION, &tag, point)
    {
        let _ = master.add_tag(host, &format!("{SUMMONED}{}", count + 1));
    }
    true
}

pub fn tick(host: &mut dyn ServerHost, event: &EntityTickPostEvent<'_>) {
    let Some(entity) = host.entity(event.entity) else {
        return;
    };
    let ticks = entity.tick_count(host).unwrap_or_default();
    if ticks % 5 != 0 {
        return;
    }
    let Some(uuid) = entity
        .tags(host)
        .unwrap_or_default()
        .iter()
        .find_map(|tag| tag.strip_prefix(MASTER)?.parse::<u128>().ok())
    else {
        return;
    };
    let Some(master) = host
        .entity_by_uuid(EntityUuid(uuid))
        .filter(|master| host.living(*master).and_then(|living| living.alive(host)) == Some(true))
    else {
        let _ = entity.discard(host);
        return;
    };
    if event.kind == MINION {
        return;
    }
    if master
        .tags(host)
        .is_some_and(|tags| tags.contains(&format!("{}6", super::BROKEN)))
    {
        let _ = entity.discard(host);
        return;
    }
    let Some(pos) = entity.position(host) else {
        return;
    };
    if let Some((_, target)) = nearby_players(host, event.dimension, pos)
        .into_iter()
        .filter(|(player, point)| {
            distance_squared(pos, *point) < 400.0
                && host
                    .living(entity)
                    .and_then(|living| living.has_line_of_sight(host, player.entity()))
                    == Some(true)
        })
        .min_by(|(_, left), (_, right)| {
            distance_squared(pos, *left).total_cmp(&distance_squared(pos, *right))
        })
    {
        let yaw = (pos[0] - target[0]).atan2(target[2] - pos[2]).to_degrees();
        let _ = entity.set_rotation(host, yaw as f32, 0.0);
        if ticks % 100 == 60 {
            crate::lich_bolt::fire(host, event.dimension, entity, pos, target, 3);
        }
    }
}

pub fn renderer(event: &mut RegisterEntityRenderersEvent<'_>) {
    event.renderers.register(crate::loyal_zombie::ID.into(), Arc::new(MinionRenderer));
    event
        .renderers
        .register(MINION.into(), Arc::new(MinionRenderer));
}

struct MinionRenderer;
impl EntityRenderer for MinionRenderer {
    fn submit(
        &self,
        entity: &EntityRenderState,
        draw: &mut dyn BlockEntityDrawContext,
    ) -> Result<(), String> {
        draw.rotate_about([0.0, 1.0, 0.0], -entity.yaw, [0.0; 3]);
        let skin = Some(CubeFace::new("minecraft:block/green_terracotta"));
        let cloth = Some(CubeFace::new("minecraft:block/purple_wool"));
        draw.cube([-0.25, 1.4, -0.25], [0.25, 1.9, 0.25], [skin; 6], 0xFFFFFF);
        draw.cube([-0.25, 0.7, -0.15], [0.25, 1.4, 0.15], [cloth; 6], 0xFFFFFF);
        for side in [-1.0, 1.0] {
            let leg = side * 0.13;
            draw.cube(
                [leg - 0.12, 0.0, -0.12],
                [leg + 0.12, 0.7, 0.12],
                [cloth; 6],
                0xFFFFFF,
            );
            let arm = side * 0.34;
            draw.cube(
                [arm - 0.09, 1.18, -0.1],
                [arm + 0.09, 1.38, 0.65],
                [skin; 6],
                0xFFFFFF,
            );
        }
        Ok(())
    }
}

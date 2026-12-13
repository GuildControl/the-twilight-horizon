use crate::naga::distance_squared;
use mod_api::{
    ActiveEffect, Compound, EntityInteractEvent, EntityRef, EntityTickPostEvent, GameMode,
    HostSide, InteractionResult, ItemPart, LivingRef, ServerHost, Tag, UseOnEvent,
};

pub const ID: &str = "twilightforest:loyal_zombie";
const OWNER: &str = "twilightforest.summoner.";
const STRENGTH: &str = "minecraft:strength";
pub struct Scepter;

fn refresh(host: &mut dyn ServerHost, living: LivingRef) {
    if let Some(key) = host.effect_key(STRENGTH) {
        let _ = living.add_effect(host, &ActiveEffect::new(key, 1200, 1, false, true, true));
    }
}

fn owner(host: &dyn ServerHost, entity: EntityRef) -> Option<u128> {
    entity
        .tags(host)?
        .iter()
        .find_map(|tag| tag.strip_prefix(OWNER)?.parse().ok())
}

#[mod_api::horizon_part]
impl ItemPart for Scepter {
    fn use_on(&self, side: HostSide, event: &mut UseOnEvent<'_>) -> Option<InteractionResult> {
        let HostSide::Server(host) = side else {
            return Some(InteractionResult::Success);
        };
        let player = host.player(event.player)?;
        let user = host.living(player.entity())?;
        let creative = player.game_mode(host)? == GameMode::Creative;
        if !creative && event.stack.damage() >= 9 {
            return Some(InteractionResult::Fail);
        }
        let level = player.level(host)?;
        let [east, height, south] = event.hit.point;
        let bounds = [
            east - 0.3,
            height,
            south - 0.3,
            east + 0.3,
            height + 1.95,
            south + 0.3,
        ];
        if level.has_collisions(host, bounds) != Some(false) {
            return Some(InteractionResult::Pass);
        }
        let mut data = Compound::new();
        data.insert(
            "Tags".into(),
            Tag::List(vec![Tag::String(
                format!("{OWNER}{}", player.uuid()).as_str().into(),
            )]),
        );
        data.insert("PersistenceRequired".into(), Tag::Byte(1));
        let id = host.summon(level.dimension_id(), ID, event.hit.point, data)?;
        let entity = host.entity(id)?;
        let Some((mob, living)) = host.mob(entity).zip(host.living(entity)) else {
            let _ = entity.discard(host);
            return Some(InteractionResult::Fail);
        };
        if mob.set_ai_paused(host, true).is_err() {
            let _ = entity.discard(host);
            return Some(InteractionResult::Fail);
        }
        let _ = living.set_health(host, 40.0);
        refresh(host, living);
        if !creative {
            let mut stack = event.stack.clone();
            stack.set_damage(stack.damage() + 1);
            if !matches!(user.set_hand_item(host, event.hand, Some(stack)), Ok(true)) {
                let _ = entity.discard(host);
                return Some(InteractionResult::Fail);
            }
        }
        Some(InteractionResult::Success)
    }
}

pub fn feed(side: HostSide, event: &EntityInteractEvent<'_>) -> Option<InteractionResult> {
    if event.kind != ID {
        return None;
    }
    let HostSide::Server(host) = side else {
        return None;
    };
    let stack = event.stack?;
    if stack.item().id(host) != "minecraft:rotten_flesh" {
        return None;
    }
    let player = host.players().acting_player()?;
    let entity = host.entity(event.entity as u32)?;
    if owner(host, entity) != Some(player.uuid()) {
        return Some(InteractionResult::Fail);
    }
    let living = host.living(entity)?;
    if player.game_mode(host)? != GameMode::Creative
        && !matches!(
            host.living(player.entity())?
                .set_hand_item(host, event.hand, stack.clone().shrink(1)),
            Ok(true)
        )
    {
        return Some(InteractionResult::Fail);
    }
    refresh(host, living);
    let _ = living.heal(host, 1.0);
    Some(InteractionResult::Success)
}

pub fn tick(host: &mut dyn ServerHost, event: &EntityTickPostEvent<'_>) {
    if event.kind != ID {
        return;
    }
    let Some(entity) = host.entity(event.entity) else {
        return;
    };
    let Some(ticks) = entity.tick_count(host) else {
        return;
    };
    if ticks > 1 && ticks % 4 != 0 {
        return;
    }
    let Some(mob) = host.mob(entity) else {
        return;
    };
    if ticks <= 1 || mob.ai_paused(host) == Some(true) || ticks % 20 == 0 {
        for goal in mob.target_goals(host).unwrap_or_default() {
            let _ = mob.remove_target_goal(host, goal.id);
        }
        for goal in mob.goals(host).unwrap_or_default() {
            if !goal.id.ends_with(":float") {
                let _ = mob.remove_goal(host, goal.id);
            }
        }
        let _ = mob.set_target(host, None);
        let _ = mob.set_ai_paused(host, false);
    }
    let Some(living) = host.living(entity) else {
        return;
    };
    if living.alive(host) != Some(true) {
        return;
    }
    if ticks % 20 == 0
        && host
            .effect_key(STRENGTH)
            .and_then(|key| living.effect(host, key))
            .is_none()
    {
        let _ = entity.hurt(host, "minecraft:generic", 2.0, None, None);
    }
    let Some(player) = owner(host, entity).and_then(|uuid| host.player(uuid)) else {
        let _ = mob.stop(host);
        return;
    };
    let Some(level) = player
        .level(host)
        .filter(|level| level.dimension_id() == event.dimension)
    else {
        let _ = mob.stop(host);
        return;
    };
    let Some(pos) = entity.position(host) else {
        return;
    };
    let Some(home) = player.entity().position(host) else {
        return;
    };
    let attacker = host
        .living(player.entity())
        .and_then(|user| user.last_attacker(host));
    let target = level
        .entities_in(
            host,
            pos.map(|value| value - 16.0),
            pos.map(|value| value + 16.0),
        )
        .unwrap_or_default()
        .into_iter()
        .filter_map(|other| {
            let kind = other.kind(host)?.id(host);
            if matches!(
                kind.as_str(),
                ID | crate::lich_bolt::ID | crate::lich_bolt::BOMB | crate::lich::SHADOW
            ) || !host.entity_type_is_enemy(&kind)
                || host.living(other)?.alive(host) != Some(true)
                || living.has_line_of_sight(host, other) != Some(true)
            {
                return None;
            }
            Some((other, other.position(host)?))
        })
        .min_by(|(left, a), (right, b)| {
            (Some(*right) == attacker)
                .cmp(&(Some(*left) == attacker))
                .then_with(|| distance_squared(pos, *a).total_cmp(&distance_squared(pos, *b)))
        });
    let point = target.map_or(home, |(_, point)| point);
    let distance = distance_squared(pos, point);
    let delta = [point[0] - pos[0], point[2] - pos[2]];
    let _ = entity.set_rotation(host, (-delta[0]).atan2(delta[1]).to_degrees() as f32, 0.0);
    if distance > 4.0 {
        let idle = mob.is_done(host) != Some(false);
        if (target.is_some() || distance >= 100.0 || !idle) && (idle || ticks % 12 == 0) {
            let _ = mob.move_to(host, point, 1.0);
        }
        return;
    }
    let _ = mob.stop(host);
    if let Some((enemy, _)) = target
        && ticks % 20 == 0
    {
        let _ = enemy.hurt(
            host,
            "minecraft:mob_attack",
            7.0,
            Some(entity),
            Some(entity),
        );
    }
}

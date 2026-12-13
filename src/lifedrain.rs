use mod_api::{
    ActiveEffect, ClipBlock, ClipFluid, EntityRef, GameMode, Host, ItemPart, PlayerRef, ServerHost,
    UseDurationEvent,
};

pub struct Lifedrain;

fn target(host: &dyn ServerHost, player: PlayerRef) -> Option<EntityRef> {
    let caster = player.entity();
    let level = player.level(host)?;
    let start = caster.eye_position(host)?;
    let direction = caster.view_vector(host)?;
    let end = std::array::from_fn(|axis| start[axis] + direction[axis] * 20.0);
    let hit = level.clip(host, start, end, ClipBlock::Collider, ClipFluid::None)?;
    let limit = if hit.miss { end } else { hit.location };
    level
        .ray_trace_entities(host, start, limit, 0.1, Some(caster))?
        .into_iter()
        .filter(|hit| {
            host.living(hit.entity)
                .and_then(|living| living.alive(host))
                == Some(true)
                && hit.entity.kind(host).is_some_and(|kind| {
                    !matches!(
                        kind.id(host).as_str(),
                        "minecraft:armor_stand" | crate::lich_bolt::ID
                    )
                })
        })
        .min_by(|left, right| left.distance.total_cmp(&right.distance))
        .map(|hit| hit.entity)
}

#[mod_api::horizon_part]
impl ItemPart for Lifedrain {
    fn use_duration(&self, _: &dyn Host, event: &mut UseDurationEvent<'_>) {
        event.duration = if event.stack.damage() >= 98 {
            0
        } else {
            72_000
        };
    }
}

pub fn tick(host: &mut dyn ServerHost, player: PlayerRef) {
    let caster = player.entity();
    let Some(user) = host.living(caster) else {
        return;
    };
    let Some(remaining) = user.item_use_remaining(host) else {
        return;
    };
    let pulse = remaining + 1;
    if remaining <= 0 || pulse % 5 != 0 {
        return;
    }
    let Some(hand) = user.used_item_hand(host) else {
        return;
    };
    let Some(mut stack) = user.hand_item(host, hand) else {
        return;
    };
    if stack.item().id(host) != "twilightforest:lifedrain_scepter" {
        return;
    }
    if stack.damage() >= 98 {
        let _ = user.release_using_item(host);
        return;
    }
    let Some(victim) = target(host, player) else {
        return;
    };
    let Some(living) = host.living(victim) else {
        return;
    };
    if victim.hurt(
        host,
        "minecraft:indirect_magic",
        1.0,
        Some(caster),
        Some(caster),
    ) != Some(true)
    {
        return;
    }
    let health = living.health(host).unwrap_or_default();
    if health <= 1.0
        && victim.kind(host).is_some_and(|key| {
            !matches!(
                key.id(host).as_str(),
                crate::lich::ID | crate::naga::ID | "minecraft:wither" | "minecraft:ender_dragon"
            )
        })
    {
        if health > 0.0 {
            let _ = victim.hurt(
                host,
                "minecraft:indirect_magic",
                f32::MAX,
                Some(caster),
                Some(caster),
            );
        }
    } else {
        if let Some(key) = host.effect_key("minecraft:slowness") {
            let _ = living.add_effect(host, &ActiveEffect::new(key, 20, 2, false, true, true));
        }
        if pulse % 10 == 0 {
            let _ = user.heal(host, 1.0);
            if let Some(food) = player.food(host) {
                let level = (food.level + 1).min(20);
                let _ = player.set_food_level(host, level);
                let _ = player.set_saturation(host, (food.saturation + 0.2).min(level as f32));
            }
        }
    }
    if health <= user.health(host).unwrap_or_default() {
        let _ = victim.set_velocity(host, [0.0, 0.15, 0.0]);
    }
    if player.game_mode(host) != Some(GameMode::Creative) {
        stack.set_damage(stack.damage() + 1);
        if !matches!(user.set_hand_item(host, hand, Some(stack)), Ok(true)) {
            let _ = user.release_using_item(host);
        }
    }
}

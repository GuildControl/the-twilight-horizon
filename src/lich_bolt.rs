use mod_api::{
    BlockEntityDrawContext, ClipBlock, ClipFluid, Compound, CubeFace, EntityRef, EntityRenderState,
    EntityRenderer, EntityTickPostEvent, Flow, LivingIncomingDamageEvent,
    RegisterEntityRenderersEvent, ServerHost, Tag,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const ID: &str = "twilightforest:lich_bolt";
type Point = [f64; 3];

struct Bolt {
    caster: EntityRef,
    wand: bool,
    velocity: Point,
    reflected_by: Option<u32>,
    pending: Option<u32>,
    lifetime: u8,
}

static BOLTS: Mutex<BTreeMap<u32, Bolt>> = Mutex::new(BTreeMap::new());

pub fn forget(id: u32) {
    BOLTS.lock().unwrap().remove(&id);
}

pub fn fire(
    host: &mut dyn ServerHost,
    dimension: &str,
    caster: EntityRef,
    mut start: Point,
    mut target: Point,
) {
    start[1] += 1.4;
    target[1] += 1.35;
    let distance = crate::naga::distance_squared(start, target)
        .sqrt()
        .max(0.01);
    let velocity = std::array::from_fn(|axis| (target[axis] - start[axis]) * 0.5 / distance);
    launch(host, dimension, caster, start, velocity, false);
}

fn aim([yaw, pitch]: [f32; 2]) -> Point {
    let yaw = f64::from(yaw).to_radians();
    let pitch = f64::from(pitch).to_radians();
    [
        -yaw.sin() * pitch.cos() * 1.5,
        -pitch.sin() * 1.5,
        yaw.cos() * pitch.cos() * 1.5,
    ]
}

pub struct TwilightScepter;

#[mod_api::horizon_part]
impl mod_api::ItemPart for TwilightScepter {
    fn use_item(
        &self,
        side: mod_api::HostSide,
        event: &mut mod_api::UseItemEvent<'_>,
    ) -> Option<mod_api::InteractionResult> {
        use mod_api::{HostSide, InteractionResult};
        let HostSide::Server(host) = side else {
            return Some(InteractionResult::Success);
        };
        let player = host.player(event.player)?;
        let caster = player.entity();
        let living = host.living(caster)?;
        let start = caster.eye_position(host)?;
        let velocity = aim(caster.rotation(host)?);
        let dimension = player.dimension(host)?.to_string();
        let creative = player.game_mode(host)? == mod_api::GameMode::Creative;
        if !creative && event.stack.damage() >= 99 {
            return Some(InteractionResult::Fail);
        }
        let Some(id) = launch(host, &dimension, caster, start, velocity, true) else {
            return Some(InteractionResult::Fail);
        };
        if !creative {
            let mut stack = event.stack.clone();
            stack.set_damage(stack.damage() + 1);
            if !matches!(
                living.set_hand_item(host, event.hand, Some(stack)),
                Ok(true)
            ) {
                forget(id);
                if let Some(bolt) = host.entity(id) {
                    let _ = bolt.discard(host);
                }
                return Some(InteractionResult::Fail);
            }
        }
        Some(InteractionResult::Success)
    }
}

fn launch(
    host: &mut dyn ServerHost,
    dimension: &str,
    caster: EntityRef,
    start: Point,
    velocity: Point,
    wand: bool,
) -> Option<u32> {
    let mut data = Compound::new();
    data.insert("NoAI".into(), Tag::Byte(1));
    data.insert("NoGravity".into(), Tag::Byte(1));
    data.insert("Silent".into(), Tag::Byte(1));
    if let Some(id) = host.summon(dimension, ID, start, data) {
        BOLTS.lock().unwrap().insert(
            id,
            Bolt {
                caster,
                wand,
                velocity,
                reflected_by: None,
                pending: None,
                lifetime: 80,
            },
        );
        return Some(id);
    }
    None
}

pub fn incoming(event: &LivingIncomingDamageEvent<'_>) -> Flow {
    if event.source.damage_type == "minecraft:generic_kill" {
        return Flow::Continue;
    }
    if event.source.damage_type == "minecraft:player_attack"
        && let Some(bolt) = BOLTS.lock().unwrap().get_mut(&(event.entity as u32))
    {
        bolt.pending = Some(event.source.causing as u32);
    }
    Flow::Cancel
}

fn intersects(start: Point, motion: Point, feet: Point, radius: f64, height: f64) -> bool {
    let mut enter = 0.0_f64;
    let mut exit = 1.0_f64;
    for axis in 0..3 {
        let low = feet[axis] - if axis == 1 { 0.15 } else { radius };
        let high = feet[axis] + if axis == 1 { height } else { radius };
        if motion[axis].abs() < 1e-8 {
            if !(low..=high).contains(&start[axis]) {
                return false;
            }
        } else {
            let first = (low - start[axis]) / motion[axis];
            let last = (high - start[axis]) / motion[axis];
            enter = enter.max(first.min(last));
            exit = exit.min(first.max(last));
        }
    }
    enter <= exit
}

fn advance(host: &mut dyn ServerHost, dimension: &str, entity: EntityRef, bolt: &mut Bolt) -> bool {
    let Some(start) = entity.position(host) else {
        return false;
    };
    let Some(level) = host.level(dimension) else {
        return false;
    };
    if bolt.lifetime == 0 {
        return false;
    }
    bolt.lifetime -= 1;
    if let Some(id) = bolt.pending.take()
        && let Some([yaw, pitch]) = host.entity(id).and_then(|player| player.rotation(host))
    {
        bolt.velocity = aim([yaw, pitch]);
        bolt.reflected_by = Some(id);
    }
    let end = std::array::from_fn(|axis| start[axis] + bolt.velocity[axis]);
    let Some(hit) = level.clip(host, start, end, ClipBlock::Collider, ClipFluid::None) else {
        return false;
    };
    let motion = if hit.miss {
        bolt.velocity
    } else {
        std::array::from_fn(|axis| hit.location[axis] - start[axis])
    };
    if bolt.wand {
        let owner = bolt
            .reflected_by
            .and_then(|id| host.entity(id))
            .unwrap_or(bolt.caster);
        let limit = if hit.miss { end } else { hit.location };
        let victim = level
            .ray_trace_entities(host, start, limit, 0.15, Some(owner))
            .unwrap_or_default()
            .into_iter()
            .filter(|candidate| {
                candidate.entity != entity
                    && host.living(candidate.entity).is_some()
                    && candidate
                        .entity
                        .kind(host)
                        .is_some_and(|kind| kind.id(host) != ID)
            })
            .min_by(|left, right| left.distance.total_cmp(&right.distance));
        if let Some(victim) = victim {
            let _ = victim.entity.hurt(
                host,
                "minecraft:indirect_magic",
                6.0,
                Some(entity),
                Some(owner),
            );
            return false;
        }
    } else if let Some(id) = bolt.reflected_by {
        if let Some(pos) = bolt.caster.position(host)
            && intersects(start, motion, pos, 0.65, 2.2)
        {
            let owner = host.entity(id);
            let _ = bolt
                .caster
                .hurt(host, "minecraft:indirect_magic", 6.0, Some(entity), owner);
            return false;
        }
    } else {
        for (player, pos) in crate::naga::nearby_players(host, dimension, start) {
            if intersects(start, motion, pos, 0.45, 1.95) {
                let _ = player.entity().hurt(
                    host,
                    "minecraft:indirect_magic",
                    6.0,
                    Some(entity),
                    Some(bolt.caster),
                );
                return false;
            }
        }
    }
    bolt.velocity[1] -= if bolt.wand { 0.003 } else { 0.001 };
    hit.miss && entity.teleport_to(host, end, None)
}

pub fn tick(host: &mut dyn ServerHost, event: &EntityTickPostEvent<'_>) {
    let Some(entity) = host.entity(event.entity) else {
        return;
    };
    let current = BOLTS.lock().unwrap().remove(&event.entity);
    if let Some(mut bolt) = current
        && advance(host, event.dimension, entity, &mut bolt)
    {
        BOLTS.lock().unwrap().insert(event.entity, bolt);
    } else {
        let _ = entity.discard(host);
    }
}

pub fn renderer(event: &mut RegisterEntityRenderersEvent<'_>) {
    event.renderers.register(ID.into(), Arc::new(BoltRenderer));
}

struct BoltRenderer;
impl EntityRenderer for BoltRenderer {
    fn submit(
        &self,
        entity: &EntityRenderState,
        draw: &mut dyn BlockEntityDrawContext,
    ) -> Result<(), String> {
        draw.rotate_about([0.0, 1.0, 0.0], entity.age * 20.0, [0.0; 3]);
        let pearl = Some(CubeFace::new("minecraft:block/sea_lantern"));
        draw.cube(
            [-0.16, 0.0, -0.16],
            [0.16, 0.32, 0.16],
            [pearl; 6],
            0x55FFBB,
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflection_checks_the_whole_path_and_stops_at_cover() {
        let start = [0.0, 1.0, 0.0];
        let feet = [0.75, 0.0, 0.0];
        assert!(intersects(start, [1.5, 0.0, 0.0], feet, 0.65, 2.2));
        assert!(!intersects(start, [0.05, 0.0, 0.0], feet, 0.65, 2.2));
        assert!(!intersects(start, [-1.5, 0.0, 0.0], feet, 0.65, 2.2));
    }
}

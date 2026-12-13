use mod_api::RandomSource;
use mod_api::{
    BlockEntityDrawContext, ClipBlock, ClipFluid, Compound, CubeFace, EntityRef, EntityRenderState,
    EntityRenderer, EntityTickPostEvent, Flow, LivingIncomingDamageEvent,
    RegisterEntityRenderersEvent, ServerHost, Tag,
};
use std::collections::BTreeMap;
pub static FLAME: std::sync::OnceLock<mod_api::ParticleKey> = std::sync::OnceLock::new();
use std::sync::{Arc, Mutex};

pub const ID: &str = "twilightforest:lich_bolt";
pub const BOMB: &str = "twilightforest:lich_bomb";
const NEXT_BOMB: &str = "twilightforest.lich.next_bomb";

pub fn projectile(kind: &str) -> bool {
    matches!(kind, ID | BOMB)
}

#[derive(Clone, Copy, PartialEq)]
enum Shot {
    Magic,
    Bomb,
    Wand,
}
type Point = [f64; 3];

struct Bolt {
    caster: EntityRef,
    shot: Shot,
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
    odds: i32,
) {
    start[1] += 1.4;
    target[1] += 1.35;
    let distance = crate::naga::distance_squared(start, target)
        .sqrt()
        .max(0.01);
    let velocity = std::array::from_fn(|axis| (target[axis] - start[axis]) * 0.5 / distance);
    let bomb = caster
        .tags(host)
        .is_some_and(|tags| tags.iter().any(|tag| tag == NEXT_BOMB));
    let shot = if bomb { Shot::Bomb } else { Shot::Magic };
    if launch(host, dimension, caster, start, velocity, shot).is_some()
        && let Some(level) = host.level(dimension)
        && let Some(mut random) = level.random(host)
    {
        let next = random.next_int_bound(odds).unwrap() == 0;
        let _ = level.set_random(host, random);
        if next && !bomb {
            let _ = caster.add_tag(host, NEXT_BOMB);
        } else if !next && bomb {
            let _ = caster.remove_tag(host, NEXT_BOMB);
        }
    }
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
        let Some(id) = launch(host, &dimension, caster, start, velocity, Shot::Wand) else {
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
    shot: Shot,
) -> Option<u32> {
    let mut data = Compound::new();
    data.insert("NoAI".into(), Tag::Byte(1));
    data.insert("NoGravity".into(), Tag::Byte(1));
    data.insert("Silent".into(), Tag::Byte(1));
    let kind = if shot == Shot::Bomb { BOMB } else { ID };
    if let Some(id) = host.summon(dimension, kind, start, data) {
        BOLTS.lock().unwrap().insert(
            id,
            Bolt {
                caster,
                shot,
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
    if (event.source.damage_type == "minecraft:player_attack"
        || (event.kind == BOMB
            && event.source.direct != 0
            && !event.source.damage_type.ends_with("explosion")))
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
    if bolt.shot == Shot::Bomb && bolt.pending.is_some() {
        let _ = level.explode(
            host,
            Some(entity),
            start,
            2.0,
            false,
            mod_api::ExplosionInteraction::None,
            Default::default(),
        );
        return false;
    }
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
    if bolt.shot == Shot::Bomb {
        if let Some(key) = FLAME.get() {
            let _ = level.send_particles(
                host,
                &mod_api::ParticleOptions::simple(*key),
                None,
                start,
                [0.1; 3],
                0.02,
                1,
            );
        }
        let limit = if hit.miss { end } else { hit.location };
        let victim = level
            .ray_trace_entities(host, start, limit, 0.15, Some(bolt.caster))
            .unwrap_or_default()
            .into_iter()
            .filter(|candidate| {
                candidate.entity != entity
                    && candidate.entity.kind(host).is_some_and(|kind| {
                        !matches!(
                            kind.id(host).as_str(),
                            ID | BOMB | crate::lich::ID | crate::lich::SHADOW
                        )
                    })
            })
            .min_by(|left, right| left.distance.total_cmp(&right.distance));
        if let Some(center) = victim
            .map(|victim| victim.location)
            .or_else(|| (!hit.miss).then_some(hit.location))
        {
            let _ = level.explode(
                host,
                Some(entity),
                center,
                2.0,
                false,
                mod_api::ExplosionInteraction::None,
                Default::default(),
            );
            return false;
        }
    } else if bolt.shot == Shot::Wand {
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
                        .is_some_and(|kind| !projectile(&kind.id(host)))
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
    bolt.velocity[1] -= if bolt.shot == Shot::Wand {
        0.003
    } else {
        0.001
    };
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
    event
        .renderers
        .register(ID.into(), Arc::new(BoltRenderer(false)));
    event
        .renderers
        .register(BOMB.into(), Arc::new(BoltRenderer(true)));
}

struct BoltRenderer(bool);
impl EntityRenderer for BoltRenderer {
    fn submit(
        &self,
        entity: &EntityRenderState,
        draw: &mut dyn BlockEntityDrawContext,
    ) -> Result<(), String> {
        draw.rotate_about([0.0, 1.0, 0.0], entity.age * 20.0, [0.0; 3]);
        let pearl = Some(CubeFace::new(if self.0 {
            "minecraft:block/magma"
        } else {
            "minecraft:block/sea_lantern"
        }));
        draw.cube(
            [-0.16, 0.0, -0.16],
            [0.16, 0.32, 0.16],
            [pearl; 6],
            if self.0 { 0xFFFFFF } else { 0x55FFBB },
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

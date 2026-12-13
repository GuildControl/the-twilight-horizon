use super::entourage::{MASTER, MINION};
use mod_api::{
    EntityRef, EntityTickPostEvent, LivingRef, ParticleKey, ParticleOptions, RandomSource,
    ServerHost,
};
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

pub static PARTICLES: OnceLock<ParticleKey> = OnceLock::new();
static STATES: Mutex<BTreeMap<u32, Drain>> = Mutex::new(BTreeMap::new());

#[derive(Clone, Copy, PartialEq, Debug)]
enum Source {
    Monster,
    Minion,
}

#[derive(Default)]
struct Drain {
    cooldown: u8,
    casting: Option<(Source, u8)>,
    resume_ai: bool,
}

pub(super) fn forget(id: u32) {
    STATES.lock().unwrap().remove(&id);
}

impl Drain {
    fn eligible(&self, source: Source, health: f32, maximum: f32) -> bool {
        match source {
            Source::Monster => self.cooldown == 0 && health < maximum,
            Source::Minion => health < maximum * 0.5,
        }
    }

    fn advance(&mut self, source: Source, delay: impl FnOnce() -> u8) -> bool {
        match self.casting {
            Some((kind, remaining)) if kind == source && remaining <= 1 => {
                self.casting = None;
                true
            }
            Some((kind, remaining)) if kind == source => {
                self.casting = Some((kind, remaining - 1));
                false
            }
            _ => {
                self.casting = Some((source, delay()));
                false
            }
        }
    }
}

fn target(
    host: &mut dyn ServerHost,
    event: &EntityTickPostEvent<'_>,
    master: EntityRef,
    living: LivingRef,
    pos: [f64; 3],
    state: &Drain,
) -> Option<(Source, EntityRef)> {
    let health = living.health(host)?;
    let maximum = living.max_health(host)?;
    let monsters = state.eligible(Source::Monster, health, maximum);
    let minions = state.eligible(Source::Minion, health, maximum);
    if !monsters && !minions {
        return None;
    }
    let owner = if minions {
        Some(format!("{MASTER}{}", master.uuid(host)?))
    } else {
        None
    };
    let [east, height, south] = pos;
    let nearby = host.level(event.dimension)?.entities_in(
        host,
        [east - 32.3, height - 16.0, south - 32.3],
        [east + 32.3, height + 18.0, south + 32.3],
    )?;
    let mut follower = None;
    for candidate in nearby {
        if candidate == master
            || host.living(candidate).and_then(|mob| mob.alive(host)) != Some(true)
        {
            continue;
        }
        let Some(kind) = candidate.kind(host).map(|key| key.id(host)) else {
            continue;
        };
        if kind == MINION {
            if let Some(tag) = &owner
                && candidate.tags(host).is_some_and(|tags| tags.contains(tag))
            {
                if state
                    .casting
                    .is_some_and(|(source, _)| source == Source::Minion)
                {
                    return Some((Source::Minion, candidate));
                }
                follower.get_or_insert((Source::Minion, candidate));
            }
        } else if monsters
            && (matches!(
                kind.as_str(),
                "minecraft:zombie"
                    | "minecraft:enderman"
                    | "minecraft:spider"
                    | "minecraft:creeper"
                    | "twilightforest:swarm_spider"
            ) || host.entity_type_in_tag(&kind, "minecraft:skeletons"))
            && !host.entity_type_in_tag(&kind, "c:bosses")
            && living.has_line_of_sight(host, candidate) == Some(true)
        {
            if !state
                .casting
                .is_some_and(|(source, _)| source == Source::Minion)
            {
                return Some((Source::Monster, candidate));
            }
        }
    }
    follower
}

pub(super) fn tick(
    host: &mut dyn ServerHost,
    event: &EntityTickPostEvent<'_>,
    master: EntityRef,
    living: LivingRef,
    pos: [f64; 3],
    ticks: i32,
) -> bool {
    let mut state = STATES
        .lock()
        .unwrap()
        .remove(&event.entity)
        .unwrap_or_default();
    let wounded = living
        .health(host)
        .zip(living.max_health(host))
        .is_some_and(|(health, maximum)| health < maximum);
    if wounded && state.casting.is_none() {
        state.cooldown = state.cooldown.saturating_sub(1);
    }
    let victim = if wounded && (ticks % 5 == 0 || state.casting.is_some()) {
        target(host, event, master, living, pos, &state)
    } else {
        None
    };
    if let Some((source, entity)) = victim {
        if state.casting.is_none()
            && let Some(mob) = host.mob(master)
            && mob.ai_paused(host) == Some(false)
        {
            state.resume_ai = mob.set_ai_paused(host, true).is_ok();
        }
        if state.advance(source, || {
            if let Some(level) = host.level(event.dimension)
                && let Some(mut random) = level.random(host)
            {
                let delay = 20 + random.next_int_bound(20).unwrap() as u8;
                let _ = level.set_random(host, random);
                delay
            } else {
                20
            }
        }) && let Some(start) = entity.position(host)
            && let Some(health) = host.living(entity).and_then(|mob| mob.health(host))
            && entity.discard(host)
        {
            let _ = living.heal(
                host,
                if source == Source::Monster {
                    2.0
                } else {
                    health
                },
            );
            state.cooldown = 40;
            let _ = master.play_sound(host, "minecraft:entity.item.pickup", 3.0, 0.5);
            if let Some(level) = host.level(event.dimension)
                && let Some(key) = PARTICLES.get()
            {
                let points: Vec<[f64; 3]> = (0..=16)
                    .map(|step| {
                        let mut point = std::array::from_fn(|axis| {
                            start[axis] + (pos[axis] - start[axis]) * f64::from(step) / 16.0
                        });
                        point[1] += 1.5;
                        point
                    })
                    .collect();
                let _ = level.send_particles_at(
                    host,
                    &ParticleOptions::simple(*key),
                    None,
                    &points,
                    [0.03; 3],
                    0.0,
                    1,
                );
            }
        }
    } else {
        state.casting = None;
    }
    if state.casting.is_none() && state.resume_ai {
        if let Some(mob) = host.mob(master) {
            let _ = mob.set_ai_paused(host, false);
        }
        state.resume_ai = false;
    }
    if state.casting.is_some() || state.cooldown > 0 {
        STATES.lock().unwrap().insert(event.entity, state);
    }
    victim.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minions_require_less_than_half_health_and_ignore_monster_cooldown() {
        let mut state = Drain::default();
        assert!(!state.eligible(Source::Monster, 100.0, 100.0));
        assert!(state.eligible(Source::Monster, 99.0, 100.0));
        state.cooldown = 40;
        assert!(!state.eligible(Source::Monster, 49.0, 100.0));
        assert!(!state.eligible(Source::Minion, 50.0, 100.0));
        assert!(state.eligible(Source::Minion, 49.0, 100.0));
    }

    #[test]
    fn switching_sources_restarts_the_cast() {
        let mut state = Drain::default();
        assert!(!state.advance(Source::Monster, || 20));
        assert!(!state.advance(Source::Minion, || 39));
        for _ in 1..39 {
            assert!(!state.advance(Source::Minion, || unreachable!()));
        }
        assert!(state.advance(Source::Minion, || unreachable!()));
        assert_eq!(state.casting, None);
    }
}

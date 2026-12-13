use mod_api::{
    Flow, GameMode, HostSide, InteractionResult, ItemPart, LivingIncomingDamageEvent, PlayerRef,
    ServerHost, UseItemEvent,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const ID: &str = "twilightforest:fortification_scepter";
const PREFIX: &str = "twilightforest.fortification.";
const DECAY: u16 = 240;

struct Guard {
    entity: u32,
    layers: u8,
    timer: u16,
    immunity: u8,
    saved: u8,
}

impl Guard {
    fn lose_layer(&mut self) {
        self.layers = self.layers.saturating_sub(1);
        self.timer = DECAY;
    }

    fn advance(&mut self) {
        self.immunity = self.immunity.saturating_sub(1);
        if self.timer == 0 {
            self.lose_layer();
        } else {
            self.timer -= 1;
        }
    }
}

#[derive(Clone, Default)]
pub struct Shields(Arc<Mutex<BTreeMap<u128, Guard>>>);

fn bypasses_armor(source: &str) -> bool {
    matches!(
        source.strip_prefix("minecraft:"),
        Some(
            "on_fire"
                | "in_wall"
                | "cramming"
                | "drown"
                | "fly_into_wall"
                | "generic"
                | "wither"
                | "dragon_breath"
                | "starve"
                | "fall"
                | "ender_pearl"
                | "freeze"
                | "stalagmite"
                | "magic"
                | "indirect_magic"
                | "out_of_world"
                | "generic_kill"
                | "sonic_boom"
                | "outside_border"
        )
    )
}

fn save(host: &mut dyn ServerHost, player: PlayerRef, layers: u8) {
    let entity = player.entity();
    for tag in entity.tags(host).unwrap_or_default() {
        if tag.starts_with(PREFIX) {
            let _ = entity.remove_tag(host, &tag);
        }
    }
    if layers > 0 {
        let _ = entity.add_tag(host, &format!("{PREFIX}{layers}"));
    }
}

impl Shields {
    fn install(&self, player: PlayerRef, layers: u8) {
        self.0.lock().unwrap().insert(
            player.uuid(),
            Guard {
                entity: player.entity().id(),
                layers,
                timer: DECAY,
                immunity: 0,
                saved: layers,
            },
        );
    }

    pub fn forget(&self, uuid: u128) {
        self.0.lock().unwrap().remove(&uuid);
    }

    pub fn clear(&self, host: &mut dyn ServerHost, uuid: u128) {
        self.forget(uuid);
        if let Some(player) = host.player(uuid) {
            save(host, player, 0);
        }
    }

    pub fn restore(&self, host: &dyn ServerHost, uuid: u128) {
        self.forget(uuid);
        let Some(player) = host.player(uuid) else {
            return;
        };
        if let Some(layers) = player
            .entity()
            .tags(host)
            .unwrap_or_default()
            .iter()
            .filter_map(|tag| tag.strip_prefix(PREFIX)?.parse::<u8>().ok())
            .find(|count| (1..=5).contains(count))
        {
            self.install(player, layers);
        }
    }

    pub fn incoming(&self, event: &LivingIncomingDamageEvent<'_>) -> Flow {
        if bypasses_armor(event.source.damage_type) {
            return Flow::Continue;
        }
        let mut guards = self.0.lock().unwrap();
        let Some(guard) = guards
            .values_mut()
            .find(|guard| guard.entity == event.entity as u32 && guard.layers > 0)
        else {
            return Flow::Continue;
        };
        if guard.immunity == 0 {
            guard.lose_layer();
            guard.immunity = 20;
        }
        Flow::Cancel
    }

    pub fn tick(&self, host: &mut dyn ServerHost, player: PlayerRef) {
        let mut guards = self.0.lock().unwrap();
        let Some(guard) = guards.get_mut(&player.uuid()) else {
            return;
        };
        guard.entity = player.entity().id();
        guard.advance();
        if guard.layers == guard.saved {
            return;
        }
        let layers = guard.layers;
        guard.saved = layers;
        if layers == 0 {
            guards.remove(&player.uuid());
        }
        drop(guards);
        save(host, player, layers);
    }
}

#[mod_api::horizon_part]
impl ItemPart for Shields {
    fn use_item(&self, side: HostSide, event: &mut UseItemEvent<'_>) -> Option<InteractionResult> {
        let HostSide::Server(host) = side else {
            return Some(InteractionResult::Success);
        };
        let player = host.player(event.player)?;
        if player.game_mode(host)? != GameMode::Creative {
            if event.stack.damage() >= 9 || player.has_item_cooldown(host, ID) == Some(true) {
                return Some(InteractionResult::Fail);
            }
            let mut stack = event.stack.clone();
            stack.set_damage(stack.damage() + 1);
            if !matches!(
                host.living(player.entity())?
                    .set_hand_item(host, event.hand, Some(stack)),
                Ok(true)
            ) {
                return Some(InteractionResult::Fail);
            }
            let _ = player.set_item_cooldown(host, ID, 1200);
        }
        self.install(player, 5);
        save(host, player, 5);
        Some(InteractionResult::Success)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decay_resets_after_a_hit() {
        let mut guard = Guard {
            entity: 1,
            layers: 5,
            timer: 1,
            immunity: 0,
            saved: 5,
        };
        guard.lose_layer();
        for _ in 0..DECAY {
            guard.advance();
        }
        assert_eq!(guard.layers, 4);
        guard.advance();
        assert_eq!(guard.layers, 3);
    }
}

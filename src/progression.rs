use mod_api::{
    BreakBlockEvent, EntityPlaceEvent, Flow, GameMode, GameRuleValue, HostSide, Placement,
    PlayerRef, Registrar, RightClickBlockEvent, ServerHost, Text,
};

const CATEGORY: &str = "twilightforest:progression";
const RULE: &str = "twilightforest:twilightforest_enforced_progression";
const NAGA: &str = "twilightforest:progress_naga";

pub fn register(r: &mut dyn Registrar) {
    r.game_rule_category(CATEGORY)
        .expect("Twilight Forest owns its game rule category");
    r.game_rule_bool(RULE, CATEGORY, true)
        .expect("Twilight Forest owns its progression rule");
}

fn completed(saved: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(saved)
        .ok()
        .and_then(|data| data.get(NAGA)?.get("done")?.as_bool())
        .unwrap_or(false)
}

fn locked(host: &dyn ServerHost, player: PlayerRef, pos: [i32; 3]) -> bool {
    if !matches!(
        player.game_mode(host),
        Some(GameMode::Survival | GameMode::Adventure)
    ) {
        return false;
    }
    let Some(level) = player.level(host) else {
        return false;
    };
    if level.dimension_id() != crate::dimension::DIMENSION
        || matches!(
            level.game_rule(host, RULE),
            Ok(Some(GameRuleValue::Bool(false)))
        )
        || !level.structures_at(host, pos).is_some_and(|structures| {
            structures
                .into_iter()
                .any(|entry| entry.in_piece && entry.structure == crate::lich_tower::ID)
        })
    {
        return false;
    }
    !player
        .advancements(host)
        .is_some_and(|saved| completed(&saved))
}

fn deny(host: &mut dyn ServerHost, player: PlayerRef) -> Flow {
    let _ = player.tell(
        host,
        Text::translate("twilightforest.progression.lich_locked", vec![]),
    );
    Flow::Cancel
}

pub fn breaking(host: &mut dyn ServerHost, event: &BreakBlockEvent<'_>) -> Flow {
    let Some(player) = host.players().acting_player() else {
        return Flow::Continue;
    };
    if locked(host, player, event.pos) {
        deny(host, player)
    } else {
        Flow::Continue
    }
}

pub fn placing(host: &mut dyn ServerHost, event: &EntityPlaceEvent) -> Flow {
    let Some(placer) = event.placer else {
        return Flow::Continue;
    };
    let Some(player) = host
        .players()
        .server_players()
        .into_iter()
        .find(|player| player.entity() == placer)
    else {
        return Flow::Continue;
    };
    let is_locked = |pos: mod_api::BlockPos| locked(host, player, [pos.x, pos.y, pos.z]);
    if is_locked(event.pos)
        || matches!(&event.placement, Placement::Multi(blocks) if blocks.iter().any(|block| is_locked(block.pos)))
    {
        deny(host, player)
    } else {
        Flow::Continue
    }
}

pub fn interacting(host: HostSide, event: &mut RightClickBlockEvent<'_>) -> Flow {
    let HostSide::Server(host) = host else {
        return Flow::Continue;
    };
    let Some(player) = host.player(event.click.player) else {
        return Flow::Continue;
    };
    if locked(host, player, event.click.pos) {
        *event.cancellation_result = mod_api::InteractionResult::Fail;
        deny(host, player)
    } else {
        Flow::Continue
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_completed_naga_advancement_unlocks_the_tower() {
        assert!(completed(
            r#"{"twilightforest:progress_naga":{"criteria":{"scale":"date"},"done":true},"DataVersion":1}"#
        ));
        assert!(!completed(
            r#"{"twilightforest:progress_naga":{"criteria":{"scale":"date"},"done":false}}"#
        ));
        assert!(!completed(r#"{"twilightforest:root":{"done":true}}"#));
        assert!(!completed(
            r#"{"twilightforest:progress_naga":{"done":"true"}}"#
        ));
    }
}

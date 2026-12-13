//! The Twilight Forest for Horizon — the portal and the dimension, as one `impl Hooks`.
//!
//! The portal rule is [`runtime`]'s (upstream `TFPortalBlock.recursivelyValidatePortal`): a water
//! pool of at least four blocks, each standing on a sturdy floor, ringed by
//! `#twilightforest:portal/edge` blocks with `#twilightforest:portal/decoration` above them, is lit
//! into `twilightforest:twilight_portal` when a diamond is dropped in. [`portal`] is the glue that
//! asks the game and writes back; this file registers the moment.
//!
//! The dimension is [`dimension`]'s: `twilightforest:twilight_forest` with the jar's dimension
//! type, and a `BiomeSource` that answers `twilightforest:twilight_biomes` from the jar's own
//! biome grid ([`grid`], pure and unit-tested against a Java oracle). `terrain` uses that grid
//! to build the initial explorable landscape described in `PORTING.md`.
//!
//! LOCAL-ONLY until the maintainer approves publication (ARCHITECTURE.md §8): LGPL-2.1, rank 1,
//! publishable under the same licence with this source.

mod canopy;
mod canopy_worldgen;
mod colors;
mod courtyard;
mod lich_tower;
mod lich;
mod lich_bolt;
mod lifedrain;
mod loyal_zombie;
mod fortification;
mod density;
pub mod dimension;
pub mod grid;
mod naga;
mod progression;
pub mod portal;
pub mod protection;
mod roots;
pub mod runtime;
mod terrain;

use mod_api::HostBlockStates;
use std::collections::BTreeMap;
use std::sync::Mutex;

use mod_api::{
    self, AddPackFindersEvent, Flow, Hooks, HostSide, Identifier, PackPosition, PackRegistration,
    PackType, PlayerTickPostEvent, RegisterCommandsEvent, Registrar, RegistrationContext,
    RunModCommandEvent, ServerHost,
};

/// The pack's location inside this package: `assets/twilightforest/datapack/` holds a
/// `pack.mcmeta` and the `data/` tree of the world data (`tools/pack.py::PACK_ROOT`).
///
/// A native package's own `data/` is merged as passive content; the level's worldgen registry
/// reads only packs, so the dimension's noise settings, material rule and biomes reach it only
/// through [`Hooks::add_pack_finders`] (notes.md, "The registered data pack").
const PACK_LOCATION: &str = "twilightforest:assets/twilightforest/datapack";

/// The mod's session state: how many server ticks each player has had, so the 20-tick cadence of
/// upstream's scan counts per player and survives across calls.
///
/// `Hooks` is `Any + Send + Sync` and the macro boxes one `Default` instance for the session, so
/// the state is a `Mutex` field, not a `RefCell` or a `static`.
#[derive(Default)]
struct Mod {
    shields: fortification::Shields,
    ticks: Mutex<BTreeMap<u128, u32>>,
}

struct TwilightLog(&'static str);

#[mod_api::horizon_part]
impl mod_api::BlockPart for TwilightLog {
    fn tool_modified_state(
        &self,
        host: &dyn mod_api::Host,
        event: &mut mod_api::ToolModifiedStateEvent<'_>,
    ) -> Flow {
        if event.tool.ability != mod_api::ToolAbility::AxeStrip {
            return Flow::Continue;
        }
        let metadata = host.block_states();
        let axis = event
            .state
            .property(&metadata, "axis")
            .ok()
            .flatten()
            .unwrap_or("y");
        *event.final_state = host.block_state_id(&format!("{}[axis={axis}]", self.0));
        Flow::Continue
    }
}

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn register_color_resolvers(
        &self,
        _cx: &RegistrationContext,
        event: &mut mod_api::RegisterColorResolversEvent<'_>,
    ) {
        colors::FOLIAGE.get_or_init(|| {
            event
                .resolvers
                .register(std::sync::Arc::new(colors::TwilightFoliage))
        });
        colors::GRASS_DELTA.get_or_init(|| {
            event
                .resolvers
                .register(std::sync::Arc::new(colors::EnchantedGrassDelta))
        });
    }

    fn register_block_tint_sources(
        &self,
        _cx: &RegistrationContext,
        event: &mut mod_api::RegisterBlockTintSourcesEvent<'_>,
    ) {
        for (mode, blocks) in [
            (
                colors::GrassTint::Block,
                vec!["minecraft:grass_block".into()],
            ),
            (
                colors::GrassTint::Plant,
                vec![
                    "minecraft:short_grass".into(),
                    "minecraft:fern".into(),
                    "minecraft:potted_fern".into(),
                    "minecraft:bush".into(),
                    "twilightforest:fiddlehead".into(),
                ],
            ),
            (
                colors::GrassTint::DoublePlant,
                vec!["minecraft:tall_grass".into(), "minecraft:large_fern".into()],
            ),
            (
                colors::GrassTint::SugarCane,
                vec!["minecraft:sugar_cane".into()],
            ),
        ] {
            event.sources.register(
                vec![mod_api::TintLayer::Source(std::sync::Arc::new(
                    colors::TwilightGrass { mode },
                ))],
                blocks,
            );
        }
        // Only layer 1 (the stems) follows the biome; petals keep their texture colour.
        event.sources.register(
            vec![
                mod_api::VanillaTint::Constant(0xFFFF_FFFF).into(),
                mod_api::TintLayer::Source(std::sync::Arc::new(colors::TwilightGrass {
                    mode: colors::GrassTint::Plant,
                })),
            ],
            vec![
                "minecraft:pink_petals".into(),
                "minecraft:wildflowers".into(),
            ],
        );
        event.sources.register(
            vec![mod_api::TintLayer::Source(std::sync::Arc::new(
                colors::TwilightLeaves,
            ))],
            vec![
                "twilightforest:twilight_oak_leaves".into(),
                "twilightforest:canopy_leaves".into(),
                // Vanilla's biome-foliage sources. Birch and spruce have fixed tints;
                // cherry, azalea and pale oak are coloured by their textures instead.
                "minecraft:oak_leaves".into(),
                "minecraft:jungle_leaves".into(),
                "minecraft:acacia_leaves".into(),
                "minecraft:dark_oak_leaves".into(),
                "minecraft:mangrove_leaves".into(),
                "minecraft:vine".into(),
            ],
        );
    }

    /// Once, at startup: the dimension's biome source, its chunk generator and the level itself.
    fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
        canopy_worldgen::register(r);
        let canopy_sapling = r.block_key("twilightforest:canopy_sapling");
        r.block_part(canopy_sapling, canopy::CanopySapling);
        for id in [
            "twilightforest:canopy_leaves",
            "twilightforest:twilight_oak_leaves",
        ] {
            let leaves = r.block_key(id);
            r.block_part(leaves, canopy::TwilightLeaves);
        }
        let log = r.block_key("twilightforest:twilight_oak_log");
        r.block_part(log, TwilightLog("twilightforest:stripped_twilight_oak_log"));
        let wood = r.block_key("twilightforest:twilight_oak_wood");
        r.block_part(
            wood,
            TwilightLog("twilightforest:stripped_twilight_oak_wood"),
        );
        let canopy_log = r.block_key("twilightforest:canopy_log");
        r.block_part(
            canopy_log,
            TwilightLog("twilightforest:stripped_canopy_log"),
        );
        let canopy_wood = r.block_key("twilightforest:canopy_wood");
        r.block_part(
            canopy_wood,
            TwilightLog("twilightforest:stripped_canopy_wood"),
        );
        naga::register(r);
        courtyard::register(r);
        lich_tower::register(r);
        lich::register(r);
        r.entity_tick_each(lich_bolt::ID);
        r.entity_tick_each(lich_bolt::BOMB);
        let _ = lich_bolt::FLAME.set(r.particle_key("minecraft:flame"));
        let _ = lich::PARTICLES.set(r.particle_key("minecraft:damage_indicator"));
        let wand = r.item_key("twilightforest:twilight_scepter");
        r.item_part(wand, lich_bolt::TwilightScepter);
        let drain = r.item_key("twilightforest:lifedrain_scepter");
        r.item_part(drain, lifedrain::Lifedrain);
        let zombie = r.item_key("twilightforest:zombie_scepter");
        r.item_part(zombie, loyal_zombie::Scepter);
        r.entity_tick_each(loyal_zombie::ID);
        let fortification = r.item_key(fortification::ID);
        r.item_part(fortification, self.shields.clone());
        progression::register(r);
        dimension::register(r);
    }

    fn break_block(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::BreakBlockEvent<'_>,
    ) -> Flow {
        progression::breaking(host, event)
    }

    fn entity_place(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::EntityPlaceEvent,
    ) -> Flow {
        progression::placing(host, event)
    }

    fn right_click_block(
        &self,
        host: HostSide,
        event: &mut mod_api::RightClickBlockEvent<'_>,
    ) -> Flow {
        progression::interacting(host, event)
    }

    fn chunk_load(&self, host: &mut dyn ServerHost, event: &mut mod_api::ChunkLoadEvent<'_>) {
        terrain::chunk_loaded(host, event);
    }

    fn render_fog(&self, host: &dyn mod_api::ClientHost, event: &mut mod_api::RenderFogEvent<'_>) {
        use mod_api::client::fog::FogType;

        if event.fog_type != FogType::Atmospheric || event.fog.render_distance_end >= 2.0e9 {
            return;
        }
        let Some(level) = host.local_player().and_then(|player| player.level(host)) else {
            return;
        };
        let pos = event.camera.map(|coordinate| coordinate.floor() as i32);
        if level.client_biome(host, pos).as_deref() == Some("twilightforest:spooky_forest") {
            // This pin can leave biome fog distances out of the final uniforms.
            // Cap the existing values so blindness and other nearer fog still win.
            event.fog.environmental_start = event.fog.environmental_start.min(16.0);
            event.fog.environmental_end = event.fog.environmental_end.min(64.0);
            event.fog.sky_end = event.fog.sky_end.min(64.0);
        }
    }

    fn block_grow_feature(
        &self,
        level: &mut dyn mod_api::LevelRandomHost,
        event: &mut mod_api::BlockGrowFeatureEvent<'_>,
    ) -> Flow {
        if level
            .block_state([event.pos.x, event.pos.y, event.pos.z])
            .and_then(|state| level.state_block(state))
            != Some("twilightforest:twilight_oak_sapling")
        {
            return Flow::Continue;
        }
        // The oak template already draws the 9:1 split. Keep that draw and
        // redirect the selected tree before the host removes the sapling.
        let feature = match event.feature.as_deref() {
            Some("minecraft:oak" | "minecraft:oak_bees_005") => {
                "twilightforest:tree/twilight_oak_tree"
            }
            Some("minecraft:fancy_oak" | "minecraft:fancy_oak_bees_005") => {
                "twilightforest:tree/large_twilight_oak_tree"
            }
            _ => return Flow::Continue,
        };
        *event.feature = Some(feature.into());
        Flow::Continue
    }

    fn register_entity_renderers(
        &self,
        _: &RegistrationContext,
        event: &mut mod_api::RegisterEntityRenderersEvent<'_>,
    ) {
        naga::renderer(event);
        lich::renderer(event);
        lich_bolt::renderer(event);
    }

    fn entity_size(&self, host: &dyn mod_api::Host, event: &mut mod_api::EntitySizeEvent<'_>) {
        if event.entity.kind(host).is_some_and(|kind| lich_bolt::projectile(&kind.id(host))) {
            *event.size = [0.4, 0.4, 0.2];
            return;
        }
        if event
            .entity
            .kind(host)
            .is_some_and(|kind| kind.id(host) == naga::ID)
        {
            *event.size = [1.9, 1.25, 1.05];
        }
    }

    fn player_logged_in(&self, host: &mut dyn ServerHost, event: &mut mod_api::PlayerLoggedInEvent<'_>) {
        self.shields.restore(host, event.player);
    }

    fn player_logged_out(&self, _: &mut dyn ServerHost, event: &mut mod_api::PlayerLoggedOutEvent<'_>) {
        self.shields.forget(event.player);
    }

    fn player_died(&self, host: &mut dyn ServerHost, event: &mut mod_api::PlayerDiedEvent<'_>) {
        self.shields.clear(host, event.player);
    }

    fn living_incoming_damage(
        &self,
        _: &mut dyn mod_api::LevelRandomHost,
        event: &mut mod_api::LivingIncomingDamageEvent<'_>,
    ) -> Flow {
        if event.kind == "minecraft:player" {
            return self.shields.incoming(event);
        }
        if event.kind == lich::SHADOW && event.source.damage_type != "minecraft:generic_kill" {
            return Flow::Cancel;
        }
        if lich_bolt::projectile(event.kind) {
            return lich_bolt::incoming(event);
        }
        lich::incoming(event)
    }

    fn entity_tick_listened(
        &self,
        _: &mut dyn ServerHost,
        event: &mut mod_api::EntityTickListenedEvent,
    ) {
        event.listened = true;
    }

    fn entity_interact(&self, host: HostSide, event: &mut mod_api::EntityInteractEvent<'_>) -> Option<mod_api::InteractionResult> {
        loyal_zombie::feed(host, event)
    }

    fn entity_tick_post(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::EntityTickPostEvent<'_>,
    ) {
        naga::tick(host, event);
        lich::tick(host, event);
        loyal_zombie::tick(host, event);
        if lich_bolt::projectile(event.kind) {
            lich_bolt::tick(host, event);
        }
    }

    fn entity_leave_level(
        &self,
        host: &mut dyn ServerHost,
        event: &mut mod_api::EntityLeaveLevelEvent<'_>,
    ) {
        if event.kind == naga::ID || event.kind == lich::ID {
            naga::remove_bar(host, event.kind, event.entity);
        }
        if event.kind == lich::ID {
            lich::forget(event.entity);
        }
        if lich_bolt::projectile(event.kind) {
            lich_bolt::forget(event.entity);
        }
    }

    fn loot_drops(&self, host: &mut dyn ServerHost, event: &mut mod_api::LootDropsEvent<'_>) {
        naga::loot(host, event);
    }

    /// Offer the carried world data as a server data pack.
    ///
    /// The noise settings, the material rule and the 22 biomes live in
    /// `assets/twilightforest/datapack/`, a real pack (`pack.mcmeta` + `data/`), registered
    /// always-active and hidden so it loads in every world without a screen entry. The
    /// `horizon/` registry declarations stay in the package's own `data/` tree.
    fn add_pack_finders(&self, _host: HostSide, event: &mut AddPackFindersEvent<'_>) {
        if event.packs.pack_type() != PackType::ServerData {
            return;
        }
        // The id is a constant of this crate; a refusal would be a build-time mistake, and the
        // engine reports it (`PackFinderError`) rather than the mod acting on it.
        let Ok(location) = Identifier::parse(PACK_LOCATION) else {
            return;
        };
        let mut pack = PackRegistration::new(
            location,
            PackType::ServerData,
            mod_api::Text::literal("The Twilight Forest data"),
        );
        pack.always_active = true;
        pack.hidden = true;
        pack.position = PackPosition::Bottom;
        let _ = event.packs.add_pack_finders(pack);
    }

    /// `/twilightforest dimension [<x> <y> <z> <seed>]`: the readout the harness asserts on.
    fn register_commands(&self, _host: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        dimension::register_commands(event);
    }

    /// Answer the readout, and let every other usage through.
    fn run_mod_command(
        &self,
        host: &mut dyn ServerHost,
        event: &mut RunModCommandEvent<'_>,
    ) -> Flow {
        dimension::run_command(host, event)
    }

    /// After a player's tick on both logical sides (NeoForge `PlayerTickEvent.Post`): every 20
    /// ticks, scan 32 blocks around that player for a dropped catalyst standing in a framed pool.
    ///
    /// The client half does nothing: the block write and the lightning are the server's.
    fn player_tick_post(&self, host: HostSide, event: &mut PlayerTickPostEvent) {
        let HostSide::Server(host) = host else {
            return;
        };
        self.shields.tick(host, event.player);
        lifedrain::tick(host, event.player);
        portal::on_player_tick(host, event.player, &self.ticks);
    }
}

#[cfg(test)]
mod tests {
    //! The carried world data is a registered server data pack, not the package's passive
    //! `data/` tree (notes.md, "The registered data pack").

    use std::path::{Path, PathBuf};

    use super::PACK_LOCATION;

    /// The package root: the directory `cargo test` runs this crate from.
    fn package() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    }

    fn pack_root() -> PathBuf {
        package().join("assets/twilightforest/datapack")
    }

    /// Every file under `root`, as paths relative to it.
    fn files(root: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(directory) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(&directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    found.push(path.strip_prefix(root).unwrap_or(&path).to_path_buf());
                }
            }
        }
        found
    }

    #[test]
    fn the_finder_registers_the_pack_the_carry_writes() {
        assert_eq!(
            PACK_LOCATION, "twilightforest:assets/twilightforest/datapack",
            "the finder would register a directory the tools do not write"
        );
        let meta = std::fs::read_to_string(pack_root().join("pack.mcmeta"))
            .expect("the pack root has no pack.mcmeta: the finder would refuse the pack");
        assert!(
            meta.contains("\"pack_format\": 121"),
            "pack.mcmeta is not 26.3's data pack format: {meta}"
        );
    }

    #[test]
    fn the_pack_holds_the_registry_files_the_dimension_names() {
        let data = pack_root().join("data/twilightforest");
        for biome in crate::grid::CARRIED {
            let path = format!(
                "worldgen/biome/{}.json",
                biome.id().split_once(':').unwrap().1
            );
            assert!(data.join(&path).is_file(), "missing biome {path}");
        }
        for path in [
            "worldgen/noise_settings/twilight_noise_gen.json",
            "worldgen/material_rule/twilight_noise_gen.json",
            "worldgen/biome/forest.json",
            "worldgen/biome/clearing.json",
            "worldgen/biome/final_plateau.json",
            "worldgen/structure/naga_courtyard.json",
            "worldgen/structure/lich_tower.json",
            "worldgen/structure_set/lich_tower.json",
            "tags/worldgen/biome/valid_lich_tower_biomes.json",
            "worldgen/structure_set/naga_courtyard.json",
            "tags/worldgen/biome/valid_naga_courtyard_biomes.json",
        ] {
            assert!(
                data.join(path).is_file(),
                "the pack is missing {path}: the worldgen registry would not see it"
            );
        }
    }

    #[test]
    fn the_passive_data_tree_holds_only_registry_declarations() {
        let found = files(&package().join("data"));
        assert!(!found.is_empty(), "the package carries no data tree");
        for path in found {
            let shown = path.display();
            assert!(
                path.starts_with("twilightforest/horizon"),
                "a stray file in the passive data tree: {shown}"
            );
        }
    }
}

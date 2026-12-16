//! Game-world logic for trvd: world instances (the hub and adventure worlds) and the registry
//! that routes players between them, player presence, generated terrain, block edits and placed
//! objects with protected areas, cornerstones and class switching, and the simulation: spawned
//! mobs, combat, players' health and the wear of damaged blocks.
//!
//! The crate is sans-IO: trvd decodes client messages into calls on [`Registry`] and encodes the
//! [`Outgoing`] events it gets back, each addressed to one [`SessionId`]. It knows no wire format,
//! and each protocol choice the documents do not settle is marked INFERRED in [`provisional`].
//! Time is an input (`now`), so tests drive the clock. Every block edit passes one check (module
//! `guard`), every entity id comes from one counter ([`EntityIds`]) and events never cross
//! instances. Each zone level, 0 Novice to 15 Uber 12 ([`worlds::ZoneLevel`], FACT), has one
//! adventure world.
//!
//! # Example
//!
//! ```
//! use std::sync::Arc;
//! use std::time::Instant;
//!
//! use libretrv_content::tables::ClassInfo;
//! use libretrv_store::{Actor, Store};
//! use libretrv_world::{
//!     Block, BlockCatalog, BlockId, BlockKey, BlockPos, ClassCatalog, EntityIds, FlatWorlds,
//!     PlayerSeed, Registry, RegistryOptions, SessionId, WorldContent, WorldEvent,
//! };
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut store = Store::open_in_memory()?;
//! // trvd reads both tables from the install with `WorldContent::from_install`.
//! let blocks = BlockCatalog::from_keys([BlockKey::path("placeable/block/textured/stone_01")])?;
//! let knight = ClassInfo {
//!     id: "knight".into(),
//!     display_key: None,
//!     display_name: Some("Knight".into()),
//!     is_variant: false,
//! };
//! let content = Arc::new(WorldContent::new(blocks, ClassCatalog::from_classes(&[knight])?));
//! let factory = FlatWorlds::new(&content.blocks)?;
//! let ids = EntityIds::new(1); // trvd: above every id its hub entry uses
//! let mut registry = Registry::new(content, Box::new(factory), RegistryOptions::default(), ids);
//! registry.ensure_hub(&mut store)?;
//!
//! // An allow-listed account (trvctl, with the operator's peer credentials).
//! let operator = Actor::Admin { uid: 1000, pid: 4242 };
//! let alice = store.accounts().allow(operator, "example-glyph-id", Some("Alice"))?.id;
//!
//! let events = registry.join_hub(&mut store, SessionId(1), PlayerSeed::new(alice))?;
//! assert!(matches!(events[0].event, WorldEvent::Joined { .. }));
//! let edit = registry.edit_block(SessionId(1), BlockPos::new(20, 85, 20), Block::Palette(BlockId(0)))?;
//! assert!(edit.change.is_some());
//!
//! registry.flush_due(&mut store, Instant::now())?; // on a timer
//! registry.leave(&mut store, SessionId(1))?.saved?; // on disconnect
//! registry.flush_all(&mut store)?; // on shutdown
//! # Ok(())
//! # }
//! ```

#![warn(missing_docs)]

pub mod abilities;
pub mod ability_entities;
pub mod adventure;
pub mod adventures;
pub mod allies;
pub mod angler;
pub mod attack;
pub mod baits;
mod block;
pub mod block_kinds;
pub mod boosts;
pub mod building_blocks;
pub mod chests;
mod class;
pub mod club_fixtures;
pub mod club_garden;
pub mod club_heroes;
pub mod club_world;
pub mod clubs;
mod columns;
pub mod combat;
mod content;
mod converters;
pub mod conveyance_forms;
pub mod cooldowns;
mod cornerstone;
pub mod cornerstone_file;
pub mod crafting;
mod critters;
pub mod custom_items;
pub mod dark_hearts;
pub mod data;
pub mod deconstruct;
pub mod delves;
pub mod drops;
pub mod dungeon_reach;
pub mod dungeon_runs;
pub mod dungeons;
mod edits;
pub mod effects;
pub mod energy;
mod entities;
mod error;
mod events;
pub mod explored;
pub mod finder;
pub mod fishing;
pub mod flask;
pub mod flow;
pub mod forge;
pub mod frameworks;
pub mod fuel;
pub mod garden;
pub mod gear;
pub mod gearcraft;
pub mod gems;
pub mod geode;
mod geom;
pub mod golden_thread;
mod grants;
pub mod ground_pool;
mod grow;
mod guard;
pub mod hub_ground;
pub mod hub_plaza;
mod instance;
pub mod invasions;
pub mod inventory;
pub mod item_limits;
mod kept;
pub mod kill_quests;
pub mod liquids;
mod live_plants;
pub mod locks;
pub mod loot;
pub mod loot_tags;
pub mod lootbox;
pub mod market;
pub mod minigame;
pub mod mobs;
pub mod motion;
mod moves;
pub mod nets;
pub mod new_start;
pub mod npcs;
mod objects;
pub mod pads;
pub mod placement_rules;
pub mod progress;
pub mod progression;
pub mod provisional;
mod registry;
mod requirements;
pub mod rested;
mod revive;
pub mod skulls;
pub mod sockets;
pub mod spawner;
pub mod stats;
pub mod stream;
pub mod subclass;
pub mod terraform;
mod terrain;
#[cfg(test)]
pub(crate) mod test_rig;
pub mod tinymt;
pub mod tower;
pub mod town_portal;
pub mod trade;
pub mod traps;
pub mod used_on_grant;
pub mod void_rescue;
pub mod voxels;
pub mod walks;
pub mod wear;
pub mod welcome_back;
pub mod words;
pub mod world_quests;
pub mod worldgen;
pub mod worlds;
pub mod zone_effects;
pub mod zones;

pub use adventure::AdventureGround;
pub use block::{
    BLOCK_ITEM_PREFIX, Block, BlockCatalog, BlockEntry, BlockId, BlockKey, COLOUR_TYPE, GLASS_TYPE,
    GLOW_TYPE, METAL_FLAGS, NearestBlock, colour_distance, stand_in, voxel_material,
};
pub use class::{ClassCatalog, ClassEntry, ClassId, TRIAL_LEVEL};
pub use columns::{
    AIR_CELL, BaseColumn, Beyond, COLUMN_EDGE, COLUMN_HEIGHT, ColumnData, ColumnOverride,
    ColumnSet, ColumnTerrain, EncodedColumn, FlatSummary, HARD_PLAZA_KIND, KiwiShell, MARKED_KINDS,
    MemoCounts, NO_ITEM_CELL_BIT, OPEN_PLAZA_KIND, PROTECTED_CELL_BIT, SKY_LIGHT, SOLID_LIGHT,
    ShellTemplate, block_cell, column_index, column_origin, marked_cell, material_cell, open_cell,
};
pub use combat::{EngineMelee, HitForm, HitKind, RespawnRefusal, Strike, StrikeOutcome};
pub use content::{CHALLENGE_REWARD, MOB_DROPS, Shown, WorldContent};
pub use converters::{world_type, world_type_name};
pub use cornerstone::{
    BAND_ABOVE, BAND_BELOW, CornerstoneSettings, CornerstoneView, LOT_DIMS, LOT_EDGE, PlotSpec,
    PlotState, PlotView, SETTINGS_KEY, SLOTS,
};
pub use crafting::{
    AllTime, CraftEnd, CraftProgress, CraftRefusal, CraftRequest, Crafted, Crafting, History,
};
pub use edits::FlushPolicy;
pub use effects::{MOB_TEAM, PLAYER_TEAM};
pub use error::{CornerstoneRejection, EditRejection, RejectReason, WorldError};
pub use events::{
    BlockChange, Dressed, EntityId, EntityIds, GrownHit, IdRun, Outgoing, PlayerView, SessionId,
    Tombstone, WorldEvent,
};
pub use forge::{ForgeRefusal, UpgradeRequest};
pub use gear::EquipRefusal;
pub use geom::{
    BlockPos, ChunkGeometry, ChunkPos, InvalidChunkGeometry, MAX_CHUNK_EDGE, Position, Rotation,
};
pub use grants::{GrantError, HeldChange};
pub use guard::{EditCause, EditTarget, PLACE_DAMAGE_TYPE, Protection};
pub use instance::{
    EditApplied, Health, InitialArea, Instance, InstanceConfig, InstanceSetup, Rest, StampedCell,
};
pub use inventory::{
    ContainerKind, FishData, Inventory, InventoryChange, InventoryRefusal, InventoryUpdate, Item,
    ItemData, ReliquaryData, Slot,
};
pub use libretrv_store::ObjectId;
pub use loot::{ItemStack, LootCube, LootDrop, LootOutcome, LootPick};
pub use mobs::{
    BossMove, MobAttack, MobKind, MobSeed, MobState, MobView, Ranged, ShooterBasic, SlotTouch,
};
pub use moves::{InventoryError, InventoryRequest};
pub use objects::{MAX_WORLD_OBJECTS, ObjectCatalog, ObjectItem, ObjectSpec, ObjectView};
pub use progress::Progress;
pub use registry::{
    Act, BlocksBroken, Bonuses, CornerstonePlacement, CornerstoneRemoval, DelveKind, Departure,
    FlatWorldPlan, FlatWorlds, FlushReport, KilledMob, MAX_STAMP_CELLS, MobsKilled, MobsRemoved,
    MobsSpawned, ObjectPlacement, ObjectRemoval, ObjectsPlaced, ObjectsRemoved, Overflow,
    PlayerSeed, ProtectionSwitch, Registry, RegistryOptions, ResetOutcome, SaveSummary,
    ServedWorlds, StampOutcome, ToolHits, TransferDecision, TransferOutcome, UnsavedItems,
    UnstampOutcome, WorldFactory, WorldSpec, WorldTarget, stops_idle, world_expired,
};
pub use requirements::HeldTitles;
pub use revive::REVIVER;
pub use stream::StreamSettings;
pub use terrain::{FlatTerrain, TerrainGenerator};
pub use worldgen::{GenSettings, Generator, PlazaCut, PlazaSummary, TintField, plaza};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_types_are_send() {
        fn assert_send<T: Send>() {}
        assert_send::<Registry>();
        assert_send::<Instance>();
        assert_send::<WorldError>();
        assert_send::<Departure>();
        assert_send::<WorldContent>();
        assert_send::<ColumnTerrain>();
        assert_send::<EntityIds>();
        assert_send::<Health>();
        assert_send::<MobView>();
        assert_send::<StrikeOutcome>();
        assert_send::<Inventory>();
        assert_send::<LootOutcome>();
        assert_send::<energy::Energy>();
        assert_send::<cooldowns::Cooldowns>();
        assert_send::<abilities::Prediction>();
        assert_send::<abilities::Interaction>();
        assert_send::<abilities::AbilityInput>();
        assert_send::<effects::EffectStore>();
        assert_send::<mobs::sheet::MobSheet>();
    }
}

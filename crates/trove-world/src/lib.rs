//! Game-world logic for troved: world instances (the hub and adventure worlds) and the registry
//! that routes players between them, player presence, generated terrain, block edits and placed
//! objects with protected areas, cornerstones and class switching (PLAN.md MVP criteria 2 to 5;
//! requirements R2 to R5), and the simulation: spawned mobs, combat, players' health and the wear
//! of damaged blocks.
//!
//! # Sans-IO and protocol-agnostic
//!
//! The crate knows no wire format and opens no socket. troved decodes client messages into calls
//! on [`Registry`] and encodes the [`Outgoing`] events it gets back, each addressed to one
//! [`SessionId`]; troved's `protocol` module holds the forms (the S1 capture shows players
//! arriving, moving, leaving and switching class; block edits, cornerstones and world changes are
//! still to be mapped, S7b and S7c in docs/08-spikes.md). The crate depends on neither trove-codec
//! nor tokio and invents no message layout or type id. What it needs from the protocol it takes
//! from the documents, each item marked with its source and INFERRED where the documents do not
//! settle it, and every such choice lives in [`provisional`].
//!
//! Time is an input: [`Registry::flush_due`], [`Registry::tick`] and the other methods that need
//! it take `now`, so tests drive the clock.
//!
//! # What is verified
//!
//! - The class table (20 classes on build 103-455), the block palette (329 entries) and the
//!   placeable items with their materials (159 block items beyond the palette) are read from the
//!   user's install by trove-content, checked against the install in its tests and in this crate's
//!   install-backed test (docs/research/s6-content-census.md §4, §5.1;
//!   docs/research/s9-map-columns.md section 12).
//! - Persistence goes through trove-store: worlds, protected areas, `chunk_edits`, cornerstone
//!   revisions (the store keeps 20), `profile_meta.active_class_id` and the audit log.
//! - The hub's spawn point is the official hub's (S1); with [`ColumnTerrain`] it is taken from the
//!   map columns of the entry troved replays. The chunk edge of 16 blocks holds for x
//!   and z (S1). The replication radius is a
//!   placeholder, and the class ids and rotations are ours; [`provisional`] lists each.
//!
//! # Rules the crate enforces
//!
//! - A block edit must name air or a palette block and pass one check (module `guard`): inside the
//!   world's bounds, outside every protected area, and in a plot's column only as the client's
//!   policy lets it (the owner of the cornerstone on it, inside its band; [`PlotSpec`]).
//!   The persisted edit layer and a cornerstone's blocks can only be written with a permit from that
//!   check, and claiming a plot checks that it is free and clear of protected areas. No
//!   method bypasses it.
//! - Admin operations ([`Registry::admin_protect`], [`Registry::admin_unprotect`],
//!   [`Registry::admin_reset`], [`Registry::admin_create_world`]) require an [`trove_store::Actor::Admin`],
//!   are audited by the store, and take effect on a loaded instance at once.
//! - A blueprint stamp ([`Registry::admin_stamp`], at most [`MAX_STAMP_CELLS`] blocks) passes
//!   each block through the same check as an edit, refusing every plot's column, and writes
//!   the world's own edits; taking it back ([`Registry::admin_unstamp`]) restores only blocks
//!   nobody changed since. Each writes one audit row with the actor its caller vouches for
//!   (troved's chat commands act as the server, naming the account in the note).
//!   [`BlockCatalog::nearest`] is the one rule that picks a block for a blueprint voxel.
//! - A placed object ([`Registry::place_object`], docs/showcase.md W7) passes the same check as a
//!   block edit and occupies its cell: it needs air and no other object there, and no block is
//!   placed on it ([`RejectReason::Occupied`]). A player takes away only its own objects
//!   ([`Registry::remove_object`]); an admin's ([`Registry::admin_place_objects`],
//!   [`Registry::admin_remove_objects`]) are audited like a stamp.
//! - Gameplay writes use [`RegistryOptions::server`] where the store asks for an actor.
//! - A session and an account are in at most one world; an account has at most one cornerstone
//!   placed; events never cross instances.
//!
//! # Persistence
//!
//! Block edits are batched per 32-block cell and written by [`Registry::flush_due`] (troved's
//! timer), on leave and by [`Registry::flush_all`] (shutdown). Cornerstones are saved by that
//! timer once changed, explicitly ([`Registry::save_cornerstone`]), when their owner leaves the
//! world or moves them, and on shutdown, one revision a claim in the owner's selected slot, and
//! the slot's latest revision is restored at the owner's next claim. Both use the
//! [`voxels`] format, which names blocks by palette path so saved builds survive a palette
//! reorder. Placed objects are written when they are placed or removed (trove-store's
//! `placed_objects`) and loaded with their instance. The current class is stored in
//! `profile_meta.active_class_id`. A player's held items are loaded at its join (trove-store's
//! `items`, the quick slots in `profile_meta`'s `extra`) and each change is written by the next
//! [`Registry::flush_due`], the player's leave or [`Registry::flush_all`].
//!
//! # Sensitive data
//!
//! The crate never sees a ticket, token, password, email or Glyph account id: players are named by
//! local [`trove_store::AccountId`]s, and logs carry local ids only.
//!
//! # Threading
//!
//! Every type is `Send`. troved owns one [`Registry`] and runs it off the async runtime, on the
//! thread that owns the store (blocking SQLite), with the outboxes that carry each session's
//! events to its connection. Every entity id comes from the registry's one counter
//! ([`EntityIds`], given to [`Registry::new`]): placed objects draw theirs inside the registry
//! when a player is first shown them ([`ObjectView::entity`]), mobs at their birth, and troved
//! draws the players' from a clone of it at the world login ([`PlayerSeed::entity`]),
//! so they are known before a player enters and unique across worlds.
//!
//! # Players' health and the switches
//!
//! A player's health lives with the player ([`Registry::player_health`]), full when it joins of
//! the maximum its stats give, stat 2 of its seed's base stats with the modifiers of what it has
//! ([`PlayerSeed::base_stats`], [`stats`]). Its energy ([`energy`]), its cooldowns
//! ([`cooldowns`]) and the generator of its predicted shots ([`abilities::Prediction`]) live
//! with it too: energy full at each join and regenerating at each tick, no cooldown at a join,
//! and the generator seeded with its entity id. Its interaction ([`abilities::Interaction`],
//! docs/abilities-plan.md step 3) checks, queues and starts the abilities the engine runs, which
//! troved hands over in the client's order ([`Registry::ability_input`]): it spends the energy,
//! starts the cooldowns, draws the predicted shots, fires the bullet of each shot it lets
//! through, summons at a summon's release, and puts a self-cast's effects on its caster or, for
//! one with a finder, on the finder's targets. The effects abilities put on
//! players, mobs and ability entities are their instance's ([`effects`]): held, refreshed,
//! intercepted and ended at its tick, their mods on a player's stats or a mob's modifier sheet
//! ([`mobs::sheet`]). So are its bullets and the entities abilities spawn, icicles,
//! explosions and impact entities ([`ability_entities`]), which fly, hit and go at its tick, a
//! projectile sweeping its way and hitting at its birth too, and the target finder of the
//! abilities that pick their targets ([`ability_entities::finder`]). A world's PvP and
//! protection switches are written to the store and put in force at once ([`Registry::set_pvp`],
//! [`Registry::set_protection`]).
//!
//! # Mobs, combat and the tick
//!
//! The simulation troved's world host ran until docs/refactor.md step 5.2 lives here, and troved
//! only turns its events into messages. An admin's mobs are born beside its player
//! ([`Registry::spawn_mobs`], [`mobs`]) and live with their instance in memory. A player's strike
//! hits them, and in a PvP world the other players ([`Registry::strike`], [`combat`]). The tick
//! ([`Registry::tick`], every [`mobs::TICK`]) moves the mobs and lands their swings, heals hurt
//! players and regrows the blocks the block tool wore. The registry decides the block tool's hits
//! too, as the client does: which blocks and placed objects a hit wears and by how much, which it
//! wears out, and the last hit of a block taken away ([`Registry::hit_blocks`],
//! [`Registry::hit_objects`], [`Registry::break_block`], [`wear`]). The events say what happens
//! ([`WorldEvent::MobSpawned`] and the variants after it); how it goes out on the wire, and which
//! messages a client may miss, is troved's.
//!
//! # Map columns and streaming
//!
//! A world whose terrain is made of map columns ([`ColumnTerrain`]: the hub with its entry's
//! columns) sends each column as its instance encodes it ([`Instance::column`]: the world's edits
//! inside it, in the variant its protection switch puts in force), and keeps which columns each
//! player holds ([`stream`], docs/refactor.md step 5.3). It decides which go to a player as it
//! moves ([`Registry::columns_due`]) and which go again after a protection switch
//! ([`Registry::resend_due`]), and placed objects reach the players who hold their column
//! ([`Instance::has_column`]). troved encodes each column and keeps the flow control.
//!
//! # Zones
//!
//! An adventure world's zones are the ones the client computes from `WORLD_DATA` and draws on its
//! map ([`zones`], a port of the client's layout, docs/research/w2-zone-layout-and-map.md): the
//! terrain made from them agrees with the map at every block column.
//!
//! # Worlds of a tier
//!
//! Each zone level, 0 Novice to 15 Uber 12 ([`worlds::ZoneLevel`], FACT), has one adventure world,
//! made on first need from the tier's built-in recipe and a seed ([`Registry::tier_world`]) and
//! kept until an admin makes it anew ([`Registry::admin_regenerate`]). A recipe ([`worlds::Recipe`],
//! ours) gives the world's zones: the sea at the edge, the starting region around the spawn and
//! the tier's biomes, with the game's names and assets. Its ground ([`AdventureGround`],
//! [`adventure`]) is generated from the zone the client's own layout gives each block column, so
//! the map, which draws those zones, shows where each biome's ground lies, and the install's
//! environment blueprints grow on it ([`adventure::decorations`]); [`ColumnSet::adventure`] makes it
//! the columns of a [`ColumnTerrain`].
//!
//! # Inventories, loot and power rank
//!
//! Each player holds an [`Inventory`] ([`inventory`]): its containers and quick slots, with the
//! moves the client's inventory makes as the authority's code makes them (docs/gear-plan.md step
//! 2). It comes with the player's seed ([`PlayerSeed::inventory`]), goes with it from world to
//! world, and is read back with [`Registry::inventory`]. Loot reaches its owner through
//! [`Registry::drop_loot`] ([`loot`]), and [`Registry::power_rank`] gives the power rank the
//! client computes ([`stats`]); both are the seams the worlds work codes against.
//!
//! # Example
//!
//! ```
//! use std::sync::Arc;
//! use std::time::Instant;
//!
//! use trove_content::tables::ClassInfo;
//! use trove_store::{Actor, Store};
//! use trove_world::{
//!     Block, BlockCatalog, BlockId, BlockKey, BlockPos, ClassCatalog, EntityIds, FlatWorlds,
//!     PlayerSeed, Registry, RegistryOptions, SessionId, WorldContent, WorldEvent,
//! };
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut store = Store::open_in_memory()?;
//! // troved reads both tables from the install with `WorldContent::from_install`.
//! let blocks = BlockCatalog::from_keys([BlockKey::path("placeable/block/textured/stone_01")])?;
//! let knight = ClassInfo {
//!     id: "knight".into(),
//!     display_key: None,
//!     display_name: Some("Knight".into()),
//!     is_variant: false,
//! };
//! let content = Arc::new(WorldContent::new(blocks, ClassCatalog::from_classes(&[knight])?));
//! let factory = FlatWorlds::new(&content.blocks)?;
//! let ids = EntityIds::new(1); // troved: above every id its hub entry uses
//! let mut registry = Registry::new(content, Box::new(factory), RegistryOptions::default(), ids);
//! registry.ensure_hub(&mut store)?;
//!
//! // An allow-listed account (trovectl, with the operator's peer credentials).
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
pub mod allies;
pub mod attack;
mod block;
pub mod block_kinds;
pub mod boosts;
pub mod chests;
mod class;
mod columns;
pub mod combat;
mod content;
mod converters;
pub mod cooldowns;
mod cornerstone;
pub mod cornerstone_file;
pub mod crafting;
pub mod data;
pub mod deconstruct;
pub mod drops;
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
pub mod forge;
pub mod fuel;
pub mod garden;
pub mod gear;
pub mod gems;
mod geom;
mod grants;
pub mod ground_pool;
mod guard;
mod instance;
pub mod inventory;
pub mod liquids;
pub mod locks;
pub mod loot;
pub mod loot_tags;
pub mod lootbox;
pub mod mobs;
pub mod motion;
mod moves;
mod objects;
pub mod pads;
pub mod progress;
pub mod provisional;
mod registry;
mod requirements;
pub mod skulls;
pub mod sockets;
pub mod spawner;
pub mod stats;
pub mod stream;
mod terrain;
pub mod tinymt;
pub mod tower;
pub mod traps;
pub mod voxels;
pub mod walks;
pub mod wear;
pub mod worldgen;
pub mod worlds;
pub mod zones;

pub use adventure::AdventureGround;
pub use block::{
    BLOCK_ITEM_PREFIX, Block, BlockCatalog, BlockEntry, BlockId, BlockKey, COLOUR_TYPE, GLASS_TYPE,
    GLOW_TYPE, METAL_FLAGS, NearestBlock, colour_distance, stand_in, voxel_material,
};
pub use class::{ClassCatalog, ClassEntry, ClassId};
pub use columns::{
    AIR_CELL, BaseColumn, Beyond, COLUMN_EDGE, COLUMN_HEIGHT, ColumnData, ColumnOverride,
    ColumnSet, ColumnTerrain, ENCODED_COLUMNS_BYTES, EncodedColumn, FlatSummary, HARD_PLAZA_KIND,
    KiwiShell, MARKED_KINDS, MemoCounts, NO_ITEM_CELL_BIT, OPEN_PLAZA_KIND, PROTECTED_CELL_BIT,
    SKY_LIGHT, SOLID_LIGHT, ShellTemplate, block_cell, column_index, column_origin, marked_cell,
    material_cell, open_cell,
};
pub use combat::{EngineMelee, HitForm, HitKind, RespawnRefusal, Strike, StrikeOutcome};
pub use content::{Shown, WorldContent};
pub use cornerstone::{
    BAND_ABOVE, BAND_BELOW, CornerstoneSettings, CornerstoneView, LOT_DIMS, LOT_EDGE, PlotSpec,
    PlotState, PlotView, SETTINGS_KEY, SLOTS,
};
pub use crafting::{CraftEnd, CraftProgress, CraftRefusal, CraftRequest, Crafting, History};
pub use edits::FlushPolicy;
pub use effects::{MOB_TEAM, PLAYER_TEAM};
pub use error::{CornerstoneRejection, EditRejection, RejectReason, WorldError};
pub use events::{
    BlockChange, Dressed, EntityId, EntityIds, GrownHit, Outgoing, PlayerView, SessionId,
    WorldEvent,
};
pub use forge::{ForgeRefusal, UpgradeRequest};
pub use gear::EquipRefusal;
pub use geom::{
    BlockPos, ChunkGeometry, ChunkPos, InvalidChunkGeometry, MAX_CHUNK_EDGE, Position, Rotation,
};
pub use grants::{GrantError, HeldChange};
pub use guard::{EditCause, EditTarget, PLACE_DAMAGE_TYPE, Protection};
pub use instance::{
    EditApplied, Health, InitialArea, Instance, InstanceConfig, InstanceSetup, StampedCell,
};
pub use inventory::{
    ContainerKind, Inventory, InventoryChange, InventoryRefusal, InventoryUpdate, Item, ItemData,
    Slot,
};
pub use loot::{ItemStack, LootCube, LootDrop, LootOutcome, LootPick};
pub use mobs::{
    BossMove, MobAttack, MobKind, MobSeed, MobState, MobView, Ranged, ShooterBasic, SlotTouch,
};
pub use moves::{InventoryError, InventoryRequest};
pub use objects::{MAX_WORLD_OBJECTS, ObjectCatalog, ObjectItem, ObjectSpec, ObjectView};
pub use progress::Progress;
pub use registry::{
    Act, BlocksBroken, CornerstonePlacement, CornerstoneRemoval, Departure, FlatWorldPlan,
    FlatWorlds, FlushReport, MAX_STAMP_CELLS, MobsRemoved, MobsSpawned, ObjectPlacement,
    ObjectRemoval, ObjectsPlaced, ObjectsRemoved, PlayerSeed, ProtectionSwitch, Registry,
    RegistryOptions, ResetOutcome, SaveSummary, ServedWorlds, StampOutcome, ToolHits,
    TransferDecision, TransferOutcome, UnstampOutcome, WorldFactory, WorldSpec, WorldTarget,
    world_expired,
};
pub use stream::StreamSettings;
pub use terrain::{FlatTerrain, TerrainGenerator};
pub use trove_store::ObjectId;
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

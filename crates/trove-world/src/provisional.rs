//! Every choice this crate makes that the documents do not settle, in one place.
//!
//! Nothing below is confirmed on the wire: protocol knowledge so far comes from one prior-art client
//! (P1) and static analysis of the exe, and the world-side messages are not mapped at all yet. Each
//! item names its source and the spike that settles it (docs/08-spikes.md): **S7b** decodes
//! `WORLD_MAP_DATA`, chunks, spawn and movement ticks; **S7c** block edits, cornerstones, class change
//! and world change. When a capture contradicts an item, change it here; the rest of the crate takes
//! its values from this module.
//!
//! Choices that are ours by design (the protected centre, world bounds, flush timing) are here too,
//! because they are the knobs an operator or the next capture is most likely to turn.
//!
//! # Conventions the code relies on (not constants)
//!
//! - **Y is up**, and arrays of blocks (chunks, cornerstone volumes, persisted edit cells) are
//!   linearised with **X fastest, then Z, then Y**: `index = x + z * size_x + y * size_x * size_z`.
//!   INFERRED from the kiwib v5 blueprint layout (docs/research/p4-content-formats.md §2.6) under
//!   hypothesis H12, that chunk payloads share the blueprint encoding
//!   (docs/03-investigation-answers.md §2.8). S7b.
//! - **One position unit is one block edge**: the block at `(x, y, z)` fills the unit cube from
//!   `(x, y, z)` to `(x + 1, y + 1, z + 1)`. INFERRED; S7b.
//! - **Block ids are catalog positions**: a [`crate::BlockId`] is the position of an entry in
//!   `prefabs/blocks/mapping/mapping.binfab` (docs/research/s6-content-census.md §5.1, read by
//!   `trove_content::tables::BlockPalette`), followed by the install's block items the palette
//!   does not list ([`crate::BlockCatalog::with_items`]). Ours: no message carries a block id. The
//!   client names the held item, and map cells hold a voxel type and colour, the entry's material
//!   (docs/research/s9-map-columns.md section 12). Persisted voxels do not depend on the ids: they
//!   store the path and material (see [`crate::voxels`]).
//! - **Air is not a palette entry**: [`crate::Block::Air`] is our own value. On the wire it is a map
//!   cell of kind 0 (OBSERVED, docs/research/s9-map-columns.md section 3).
//! - **Rotation is yaw and pitch** in radians ([`crate::Rotation`]). Ours: on the wire rotations
//!   travel as unit quaternions, and the real client's `MovementUpdate` carries no facing at all
//!   (docs/research/s1-gameplay-messages.md sections 3.1 to 3.3), so troved keeps a player's
//!   rotation as it was.
//! - **Class ids are table positions**: [`crate::ClassId`] numbers the class table sorted by file
//!   stem from 0 (see [`crate::ClassCatalog`]), and the same number is stored in trove-store's
//!   `profile_meta.active_class_id`. Ours: the client's class numbers are not table positions
//!   (s1-gameplay-messages section 4.2), and troved translates between the two.
//! - **A cornerstone holds the edits made inside its volume**, relative to the volume's minimum
//!   corner; positions it never edited show the host world. When its owner leaves the world it is
//!   picked up (saved if changed, then removed). INFERRED: the documents only say that cornerstone
//!   voxels may arrive as map data when a cornerstone is placed or visited (H9,
//!   docs/03-investigation-answers.md §2.7); the rest is our choice, modelled on the game as
//!   played. S7c.
//! - **Players spawn instance-wide, move within a radius**: spawns and despawns reach every player
//!   of the instance, movement only those within [`DEFAULT_INTEREST_RADIUS`]. Ours. S1 shows the
//!   official server replicating players' movement at any distance and other entities within
//!   about 90 blocks (s1-gameplay-messages section 3.5).

use std::time::Duration;

/// Edge length, in blocks, of the chunks an instance hands to troved for streaming.
///
/// INFERRED placeholder. The client keeps "a radius of chunk columns" and queues chunk updates
/// (docs/research/s6-content-census.md §6, rows 1 to 10), but nothing local gives the size; S7b
/// decodes it from `WORLD_MAP_DATA` (docs/03-investigation-answers.md §2.8, H10 and H12). The
/// chunk geometry is a per-instance parameter ([`crate::InstanceConfig::chunk`]) and persisted
/// edits do not depend on it, so changing it needs no data migration.
pub const DEFAULT_CHUNK_EDGE: u32 = 16;

/// Lowest entity id the registry hands out ([`crate::EntityIds`]). P1 ignores a zero entity id in
/// `WORLD_LOCAL_PLAYER_LOADED` (docs/research/p1-message-layer.md, that message), so ids start at 1.
pub const FIRST_ENTITY_ID: u64 = 1;

/// A player's base maximum health when its host names none ([`crate::PlayerSeed::base_stats`]).
/// Ours: troved names one for every player, the maximum its hub entry's players have.
pub const DEFAULT_MAX_HEALTH: f64 = 1000.0;

/// Radius, in blocks, within which a player's movement reaches other players of the same
/// instance. Ours: the official server replicates players at any distance (S1, module docs).
pub const DEFAULT_INTEREST_RADIUS: f32 = 128.0;

/// How far, in blocks, a player position may lie outside the world's bounds (falling below the
/// ground layer, jumping above the build height) before a move is refused. Ours.
pub const MOVEMENT_MARGIN: f32 = 64.0;

/// Size of a cornerstone volume in blocks (x, y, z). X and Z are FACT: the client's
/// `PlayClaimEffect` plays `gameplay_cornerstone_spawn_lot_16x16_01.pkfx` centred at the plot plus
/// (8, 0, 8) (docs/research/wire-decode-server-features.md section 2.2). The height is an INFERRED
/// placeholder until a capture or `prefabs/cornerstone.binfab` component 0x92 gives it; S7c.
pub const CORNERSTONE_SIZE: [u32; 3] = [16, 40, 16];

/// Position of the anchor block (where the player places the cornerstone) inside the volume,
/// counted from its minimum corner. X and Z are FACT: the plot sits at the lot's minimum corner
/// (same section). The 8 layers below the anchor are an INFERRED placeholder; S7c.
pub const CORNERSTONE_ANCHOR: [u32; 3] = [0, 8, 0];

/// Whether hub instances accept cornerstones. In the game as played, cornerstones go on plots in
/// adventure worlds (INFERRED, not in the documents; S7c); the hub accepts them here so MVP 3 can
/// be met with the hub alone.
pub const HUB_ALLOWS_CORNERSTONES: bool = true;

/// Name of the hub world in the store (`trovectl world list`). Ours.
pub const HUB_WORLD_NAME: &str = "hub";

/// Label of the hub's default protected area in the store. Ours.
pub const HUB_CENTRE_LABEL: &str = "hub centre";

/// Hub bounds, inclusive (minimum and maximum block). Ours.
pub const HUB_BOUNDS: ([i32; 3], [i32; 3]) = ([-256, 0, -256], [255, 255, 255]);

/// Adventure world bounds, inclusive. Ours; the real worlds are larger and streamed (S7b).
pub const ADVENTURE_BOUNDS: ([i32; 3], [i32; 3]) = ([-1024, 0, -1024], [1023, 255, 1023]);

/// Top layer of the flat ground (inclusive) of adventure worlds. Ours: PLAN.md MVP 2 accepts flat
/// terrain (docs/03-investigation-answers.md §2.8; H13 says no terrain rules ship client-side, so
/// the generator is ours: docs/research/s6-content-census.md §7).
pub const FLAT_SURFACE_Y: i32 = 31;

/// Thickness of the flat ground layer: 32 layers, `y = 0..=31` in an adventure world. Ours.
pub const FLAT_DEPTH: u32 = 32;

/// The column `(x, z)` of the hub's spawn block, the centre of its plaza. OBSERVED: the official
/// hub's spawn is (63.5, 85.1, 64.5), and logins land within 2 blocks of it on each axis
/// (docs/research/s1-gameplay-messages.md section 3.4). The hub's terrain stays ours; its spawn is
/// the official one, so that a client placed there by entry content taken from a capture stands
/// where troved thinks it does.
pub const HUB_SPAWN_COLUMN: [i32; 2] = [63, 64];

/// Top layer of the hub's flat ground (inclusive): the official hub's floors are level at y 85.0
/// (OBSERVED, s1-gameplay-messages section 7), so the spawn is at (63.5, 85, 64.5).
///
/// That is S1's hub. The s1b entry troved replays is another map, whose spawn column tops out at y
/// 89 (docs/research/s9-map-columns.md section 7). With map streaming, troved gives the hub a
/// [`crate::ColumnTerrain`] instead, which takes the floor from the entry's columns.
pub const HUB_SURFACE_Y: i32 = 84;

/// Half-width of the hub's square plaza around spawn: the plaza is 33 x 33 blocks. Ours.
pub const HUB_PLAZA_RADIUS: u32 = 16;

/// The hub's protected centre: the plaza's footprint around [`HUB_SPAWN_COLUMN`], over the whole
/// height of the hub. Admins change it with `trovectl world protect|unprotect`. Ours (PLAN.md MVP
/// 2).
pub const HUB_PROTECTED_CENTRE: ([i32; 3], [i32; 3]) = ([47, 0, 48], [79, 255, 80]);

/// Palette path prefixes tried, in order, for the flat ground layer. Ours: any palette entry works;
/// a textured block looks most like ground.
pub const GROUND_BLOCK_PREFIXES: &[&str] = &["placeable/block/textured/", "placeable/block/"];

/// Palette path prefixes tried, in order, for the hub plaza. Ours.
pub const PLAZA_BLOCK_PREFIXES: &[&str] = &["placeable/block/color/", "placeable/block/"];

/// Persisted block edits are written at most this long after the first unsaved edit (troved calls
/// [`crate::Registry::flush_due`] on a timer). Ours.
pub const FLUSH_DELAY: Duration = Duration::from_secs(5);

/// ... or as soon as this many edit cells are unsaved. Ours.
pub const FLUSH_MAX_DIRTY_CELLS: usize = 64;

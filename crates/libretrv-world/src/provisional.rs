//! Every choice this crate makes that the documents do not settle, in one place.
//!
//! Each item names its source; when a capture contradicts one, change it here, as the rest of the
//! crate takes its values from this module. Choices that are ours by design (the protected centre,
//! world bounds, flush timing) are here too, because they are the knobs an operator or the next
//! capture is most likely to turn. The conventions the code relies on:
//! - **Y is up**, and arrays of blocks are linearised **X fastest, then Z, then Y**:
//!   `index = x + z * size_x + y * size_x * size_z` (INFERRED from the kiwib v5 blueprint layout,
//!   docs/research/p4-content-formats.md §2.6).
//! - **One position unit is one block edge** (INFERRED).
//! - **Block ids are catalog positions** ([`crate::BlockId`]) in
//!   `prefabs/blocks/mapping/mapping.binfab`, then the install's block items
//!   ([`crate::BlockCatalog::with_items`]); no message carries one (ours), and persisted voxels
//!   store the path ([`crate::voxels`]).
//! - **Air is not a palette entry** ([`crate::Block::Air`]); on the wire it is a cell of kind 0
//!   (OBSERVED, docs/research/s9-map-columns.md section 3).
//! - **Rotation is yaw and pitch** in radians ([`crate::Rotation`]; ours).
//! - **Class ids are table positions** ([`crate::ClassId`], [`crate::ClassCatalog`]; ours), which
//!   trvd translates to the client's numbers.
//! - **A cornerstone holds the edits made inside its band** ([`crate::LOT_DIMS`]) and is picked up
//!   when its owner leaves the world (INFERRED; UNKNOWN until a capture shows a leave).
//! - **Players spawn instance-wide, move within a radius** ([`DEFAULT_INTEREST_RADIUS`]; ours).

use std::time::Duration;

/// Edge length, in blocks, of the chunks an instance hands to trvd for streaming.
/// INFERRED placeholder. The client keeps "a radius of chunk columns" and queues chunk updates
/// (docs/research/s6-content-census.md §6, rows 1 to 10); the wire's map columns hold chunks of 16
/// (OBSERVED, docs/research/s9-map-columns.md). It is a per-instance parameter
/// ([`crate::InstanceConfig::chunk`]) that persisted edits do not depend on, so changing it needs
/// no data migration.
pub const DEFAULT_CHUNK_EDGE: u32 = 16;

/// Lowest entity id the registry hands out ([`crate::EntityIds`]). P1 ignores a zero entity id in
/// `WORLD_LOCAL_PLAYER_LOADED` (docs/research/p1-message-layer.md, that message), so ids start at 1.
pub const FIRST_ENTITY_ID: u64 = 1;

/// Radius, in blocks, within which a player's movement reaches other players of the same
/// instance. Ours: the official server replicates players at any distance (S1).
pub const DEFAULT_INTEREST_RADIUS: f32 = 128.0;

/// How far, in blocks, a player position may lie outside the world's bounds (falling below the
/// ground layer, jumping above the build height) before a move is refused. Ours.
pub const MOVEMENT_MARGIN: f32 = 64.0;

/// Name of the hub world in the store (`trvctl world list`). Ours.
pub const HUB_WORLD_NAME: &str = "hub";

/// Label of the hub's default protected area in the store. Ours.
pub const HUB_CENTRE_LABEL: &str = "hub centre";

/// Hub bounds, inclusive (minimum and maximum block). Ours.
pub const HUB_BOUNDS: ([i32; 3], [i32; 3]) = ([-256, 0, -256], [255, 255, 255]);

/// Adventure world bounds, inclusive: ±8,192, the client's clamp of its seed warm-up box (FACT,
/// w2 section 1), around the official worlds' land, which reaches some 5,900 blocks from the
/// origin before the Sea of Regret (OBSERVED, the sea ring at hex ring 30 of 115-block hexes).
pub const ADVENTURE_BOUNDS: ([i32; 3], [i32; 3]) = ([-8192, 0, -8192], [8191, 255, 8191]);

/// Top layer of the flat ground (inclusive) of adventure worlds. Ours: flat
/// terrain (H13 says no terrain rules ship client-side, so
/// the generator is ours: docs/research/s6-content-census.md §7).
pub const FLAT_SURFACE_Y: i32 = 31;

/// Thickness of the flat ground layer: 32 layers, `y = 0..=31` in an adventure world. Ours.
pub const FLAT_DEPTH: u32 = 32;

/// The column `(x, z)` of the hub's spawn block, the centre of its plaza. OBSERVED: the official
/// hub's spawn is (63.5, 85.1, 64.5), and logins land within 2 blocks of it on each axis
/// (docs/research/s1-gameplay-messages.md section 3.4). The hub's terrain stays ours; its spawn is
/// the official one, so that a client placed there by entry content taken from a capture stands
/// where trvd thinks it does.
pub const HUB_SPAWN_COLUMN: [i32; 2] = [63, 64];

/// Top layer of the hub's flat ground (inclusive): the official hub's floors are level at y 85.0
/// (OBSERVED, s1-gameplay-messages section 7), so the spawn is at (63.5, 85, 64.5).
pub const HUB_SURFACE_Y: i32 = 84;

/// Half-width of the hub's square plaza around spawn: the plaza is 33 x 33 blocks. Ours.
pub const HUB_PLAZA_RADIUS: u32 = 16;

/// The hub's protected centre: the plaza's footprint around [`HUB_SPAWN_COLUMN`], over the whole
/// height of the hub. Admins change it with `trvctl world protect|unprotect`. Ours.
pub const HUB_PROTECTED_CENTRE: ([i32; 3], [i32; 3]) = ([47, 0, 48], [79, 255, 80]);

/// Palette path prefixes tried, in order, for the flat ground layer. Ours: any palette entry works;
/// a textured block looks most like ground.
pub const GROUND_BLOCK_PREFIXES: &[&str] = &["placeable/block/textured/", "placeable/block/"];

/// Palette path prefixes tried, in order, for the hub plaza. Ours.
pub const PLAZA_BLOCK_PREFIXES: &[&str] = &["placeable/block/color/", "placeable/block/"];

/// Persisted block edits are written at most this long after the first unsaved edit (trvd calls
/// [`crate::Registry::flush_due`] on a timer). Ours.
pub const FLUSH_DELAY: Duration = Duration::from_secs(5);

/// ... or as soon as this many edit cells are unsaved. Ours.
pub const FLUSH_MAX_DIRTY_CELLS: usize = 64;

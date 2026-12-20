//! Every choice this crate makes that the documents do not settle, in one place.

use std::time::Duration;

/// Edge length, in blocks, of the chunks an instance hands to trvd for streaming.
pub const DEFAULT_CHUNK_EDGE: u32 = 16;

/// Lowest entity id the registry hands out ([`crate::EntityIds`]). The client ignores a zero entity
/// id in `WORLD_LOCAL_PLAYER_LOADED` (that message), so ids
/// start at 1.
pub const FIRST_ENTITY_ID: u64 = 1;

/// Radius, in blocks, within which a player's movement reaches other players of the same
/// instance. The official server replicates players at any distance.
pub const DEFAULT_INTEREST_RADIUS: f32 = 128.0;

/// How far, in blocks, a player position may lie outside the world's bounds before a move is
/// refused. That covers falling below the ground layer and jumping above the build height.
pub const MOVEMENT_MARGIN: f32 = 64.0;

/// Name of the hub world in the store (`trvctl world list`).
pub const HUB_WORLD_NAME: &str = "hub";

/// Label of the hub's default protected area in the store.
pub const HUB_CENTRE_LABEL: &str = "hub centre";

/// Hub bounds, inclusive (minimum and maximum block).
pub const HUB_BOUNDS: ([i32; 3], [i32; 3]) = ([-256, 0, -256], [255, 255, 255]);

/// Adventure world bounds, inclusive: +/-8,192, the client's clamp of its seed warm-up box, around
/// the official worlds' land. That land reaches some 5,900 blocks from the origin before the Sea
/// of Regret (the sea ring at hex ring 30 of 115-block hexes).
pub const ADVENTURE_BOUNDS: ([i32; 3], [i32; 3]) = ([-8192, 0, -8192], [8191, 255, 8191]);

/// Top layer of the flat ground (inclusive) of adventure worlds. No terrain rules ship with
/// the client, so the generator is trvd's.
pub const FLAT_SURFACE_Y: i32 = 31;

/// Thickness of the flat ground layer: 32 layers, `y = 0..=31` in an adventure world.
pub const FLAT_DEPTH: u32 = 32;

/// The column `(x, z)` of the hub's spawn block, the centre of its plaza.
pub const HUB_SPAWN_COLUMN: [i32; 2] = [63, 64];

/// Top layer of the hub's flat ground (inclusive): the official hub's floors are level at y 85.0,
/// so the spawn is at (63.5, 85, 64.5).
pub const HUB_SURFACE_Y: i32 = 84;

/// Half-width of the hub's square plaza around spawn: the plaza is 33 x 33 blocks.
pub const HUB_PLAZA_RADIUS: u32 = 16;

/// The hub's protected centre: the plaza's footprint around [`HUB_SPAWN_COLUMN`], over the whole
/// height of the hub. Admins change it with `trvctl world protect|unprotect`.
pub const HUB_PROTECTED_CENTRE: ([i32; 3], [i32; 3]) = ([47, 0, 48], [79, 255, 80]);

/// Palette path prefixes tried, in order, for the flat ground layer. Any palette entry works, and a
/// textured block looks most like ground.
pub const GROUND_BLOCK_PREFIXES: &[&str] = &["placeable/block/textured/", "placeable/block/"];

/// Palette path prefixes tried, in order, for the hub plaza.
pub const PLAZA_BLOCK_PREFIXES: &[&str] = &["placeable/block/color/", "placeable/block/"];

/// Persisted block edits are written at most this long after the first unsaved edit (trvd calls
/// [`crate::Registry::flush_due`] on a timer).
pub const FLUSH_DELAY: Duration = Duration::from_secs(5);

/// Persisted block edits are also written as soon as this many edit cells are unsaved.
pub const FLUSH_MAX_DIRTY_CELLS: usize = 64;

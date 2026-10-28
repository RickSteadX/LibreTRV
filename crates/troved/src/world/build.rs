//! Block edits on the wire (item 2 of docs/showcase.md, steps W5 and W7): what a player's build
//! requests are, how a block becomes a map cell, and the wear of damaged blocks.
//!
//! # Requests
//!
//! The client names no block id (FACT, docs/research/wire-decode-server-features.md section 1.1):
//! it begins an interaction with the item it holds (`BeginOrQueueInteraction`, the item's prefab
//! path), and the item RPCs of that interaction (same counter) carry positions in their payload
//! (`crate::world::actions`):
//!
//! | RPC (component) | Payload | Request |
//! |---|---|---|
//! | `SetPlacement` (50) | `(vec3 block, vec3, int, int)` | [`BuildRequest::Place`] of the held block item at the first vec3; [`BuildRequest::PlaceObject`] of a held item that places an object (`trove_world::ObjectCatalog`), turned by the fourth parameter |
//! | `DamageBlocks` (69) | `(list[vec3])` | [`BuildRequest::Damage`] of each block |
//! | `ConfirmBlockDestruction` (69) | `(vec3)` | [`BuildRequest::Destroy`]; on a placed object's cell, its pick-up |
//! | `SetTarget` (69) | `(vec3)` | none (no answer OBSERVED) |
//!
//! The world host carries a request out against trove-world ([`super::host::WorldHost::build`]),
//! only within [`BUILD_REACH`] of where trove-world has the player.
//!
//! # Placed objects (W7)
//!
//! A held item that places an object (a decoration, a crafting station) is placed as an object
//! spawned from the prefab its placement material names, on the first vec3's cell, turned by
//! `SetPlacement`'s fourth parameter in quarter turns (INFERRED from one OBSERVED placement; the
//! client's code reads that parameter as a 2-bit value of the building tool and the third as a
//! block's rotation, docs/research/protocol-map/world.md section 2.1;
//! docs/research/s9-map-columns.md section 14). Until capture D5 shows
//! the official pick-up request, the block tool picks an object up: `DamageBlocks` on its cell
//! wears it like a block and takes it at tuning.yaml's `wear.object_max_health`,
//! `ConfirmBlockDestruction` at once, for its owner or an admin only. No inventory delta follows
//! either way (D5).
//!
//! # Blocks as map cells
//!
//! A map cell holds a block kind, a data word and a light word ([`trove_content::kiwi::Cell`]).
//! [`trove_world::material_cell`] is the one place where a block's material becomes a cell, and
//! [`trove_world::Instance::cell_at`] the one place that says which cell the client is shown at a
//! position; the study behind the first is docs/research/s9-map-columns.md section 12:
//!
//! - kind: the material's block type. OBSERVED: in 22 kinds of the captured maps (dirt, grass,
//!   stone and 19 more), solid cells hold data words that equal a value of a block item or palette
//!   entry of the same type.
//! - data: the material's value (`0xRRGGBB`, or a variant index) as it is, in bits 0-23, and 0
//!   above (the rotation and the other small fields the building tool writes there). OBSERVED with
//!   the client's chunk grammar: every solid cell of kinds 1, 2 and 3 of the s1b entry holds its
//!   material's value unchanged (docs/research/protocol-map/world.md section 2.3; the r-low order of
//!   s9 section 12 was the 16-bit rotation of the shifted reader). UNKNOWN for the colour kinds (18
//!   glass, 24 placeable colour, 55 glowing): no captured colour cell holds a palette or item
//!   colour. The flags go nowhere here.
//! - light: 0 for a block, sky light 15 for air (OBSERVED in most cells, s9 section 3).
//!
//! Which override list carries what is in [`protocol::override_lists`] (FACT for 103-457).
//!
//! # Wear
//!
//! `DamageBlocks` wears a block down as the client does (FACT, docs/research/protocol-map/mining.md
//! sections 1 and 2): each hit of the block tool does [`hit_damage`] of the player's stat 14,
//! `trunc(stat14 × 0.1)`, up to what the block has left of the maximum health of its kind
//! ([`trove_world::block_kinds::max_health`]), and goes to the players of the world as
//! `MAPDATA_BLOCK_DAMAGE` with the tool's power ([`BLOCK_TOOL_POWER`], which the client never
//! reads) and the hitter ([`protocol::block_damage`]). A hit of 0 is never sent: it would clear the
//! block's crack (mining.md section 1.4). No hit is taken that the client would refuse (section
//! 2.2): on a block harder than the tool's power, on a cell with wire bit 30, or in a column
//! another id owns. A block whose wear reaches its maximum goes, as the authority's own tally makes
//! it go (section 1.5), and so does a block the client confirms broken
//! (`ConfirmBlockDestruction`, accepted whatever the wear, ours; the official rule takes a confirm
//! within two hits of the maximum): either way the rest of its health goes to every player as one
//! last hit with the hitter, then the block change to air, as the official server sent them.
//! trove-world decides each hit and keeps the wear, in memory per world, and regrows it on its
//! tick ([`trove_world::wear`]; `Registry::hit_blocks`, `Registry::hit_objects`,
//! `Registry::break_block`, docs/refactor.md steps 5.2 and 5.4): troved gives it the tool,
//! [`BLOCK_TOOL_POWER`] and [`hit_damage`], keeps the reach and sends its events
//! (`crate::world::host`). tuning.yaml's `wear.regrow_after_ms` after its last hit, a block that
//! still stands regrows, one damage message with the negative amount, without power or hitter
//! (OBSERVED form and delay, docs/research/s1-gameplay-messages.md section 6.2; the official server
//! sometimes split it in steps).

use std::collections::BTreeMap;

use bytes::Bytes;
use trove_codec::RawMessage;
use trove_content::kiwi::Cell;
use trove_world::{BlockCatalog, BlockId, BlockPos};

use super::net_event::{self, Param};
use crate::protocol::{self, CellOverride};

/// How far from the player's feet a placement may reach, in blocks (straight-line distance to the
/// block's centre); ours.
pub(crate) const BUILD_REACH: f32 = 12.0;

/// How far a hit or a destruction may reach: generous, since ranged attacks break blocks from afar
/// and a refusal puts a block the client already took away back (the owner's check of
/// 2026-10-22: mined blocks must stay gone); ours.
pub(crate) const BREAK_REACH: f32 = 64.0;

/// Most blocks one `DamageBlocks` names that are taken; ours (S1's carried one each).
pub(crate) const MAX_DAMAGE_CELLS: usize = 16;

/// The stat the block tool's damage reads: 14, the exe's Mining, the game's Lasermancy (FACT, the
/// stat getter `FUN_1408f2530(stats, 0xE)`, docs/research/protocol-map/mining.md section 1.1).
pub(crate) const MINING_STAT: usize = 14;

/// The block tool's power, its `DamageParameters` field 2: a block of a higher hardness takes no
/// damage (OBSERVED in the install's `prefabs/ability_delete_block.binfab`, component 0x8A; the
/// rule FACT, mining.md section 2.2). troved sends it as `MAPDATA_BLOCK_DAMAGE` field 4, where the
/// official server put it (OBSERVED, mining.md section 1.5).
pub(crate) const BLOCK_TOOL_POWER: u32 = 300;

/// The block tool's factor of the Mining term, `DamageParameters` field 12 (OBSERVED: 1.0 in the
/// tool's prefab, mining.md section 1).
const BLOCK_TOOL_FACTOR: f32 = 1.0;

/// The block tool's own damage, `DamageParameters` field 31 (OBSERVED: 0 in the tool's prefab).
const BLOCK_TOOL_DAMAGE: f32 = 0.0;

/// What one hit of the block tool does to a block for a player whose stat 14 is `stat14`: the
/// client's own amount, `trunc((float)(stat14 × f12) × 0.1 + f31)`, 0 when that is not above 0
/// (FACT, `FUN_140765c00`, mining.md section 1.1). Stat 14 at 1,000, troved's
/// (`crate::world::content::BaseStats::of`), does 100 a hit.
pub(crate) fn hit_damage(stat14: f32) -> u32 {
    // The client multiplies in single precision, by the double 0.1, and goes back to a float.
    let damage =
        (f64::from(stat14 * BLOCK_TOOL_FACTOR) * 0.1 + f64::from(BLOCK_TOOL_DAMAGE)) as f32;
    if damage > 0.0 && damage.is_finite() {
        // Finite and positive: `as` truncates, saturating at u32::MAX.
        damage.trunc() as u32
    } else {
        0
    }
}

/// Most stored edits sent to a player when it enters a world (nearest first): one full blueprint
/// stamp ([`super::stamp::MAX_STAMP_VOXELS`]); ours. They share frames ([`frames`]), about 0.6 MB
/// for the most, under a third of the map-data outbox ([`super::host::MAP_OUTBOX_BYTES`]).
pub(crate) const MAX_ENTRY_EDITS: usize = super::stamp::MAX_STAMP_VOXELS;

/// Most bytes of block changes that share one map-data frame ([`frames`]); ours. The official
/// server batched its map data except the columns (OBSERVED, docs/research/s1-capture-results.md
/// section 5; docs/research/wire-decode-connection-world.md section 9).
pub(crate) const MAP_FRAME_BYTES: usize = 64 * 1024;

/// Edge of a map chunk in blocks (FACT, s9 section 1).
const CHUNK_EDGE: i32 = 16;

/// A build request of one player (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BuildRequest {
    /// Place the block the held item at `item` (its prefab path) places at `pos`
    /// ([`BlockCatalog::item_block`]).
    Place { pos: [i32; 3], item: Bytes },
    /// Place the object the held item at `item` places on the cell `pos`, turned by
    /// `orientation` (`SetPlacement`'s fourth parameter; module docs).
    PlaceObject {
        pos: [i32; 3],
        item: Bytes,
        orientation: i64,
    },
    /// Wear the blocks at `positions` down.
    Damage { positions: Vec<[i32; 3]> },
    /// Take the block at `pos` away.
    Destroy { pos: [i32; 3] },
}

impl BuildRequest {
    /// The request's name, for logs.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::Place { .. } => "place",
            Self::PlaceObject { .. } => "place object",
            Self::Damage { .. } => "damage",
            Self::Destroy { .. } => "destroy",
        }
    }
}

/// An item RPC payload's parameters: the nested parameters before the final `0x00`
/// (s7-net-events section 3.1).
fn payload_params(payload: &[u8]) -> Option<Vec<Param>> {
    let inner = payload.strip_suffix(&[0x00]).unwrap_or(payload);
    net_event::parse_params(inner).ok()
}

/// A kind-8 vec3 as block coordinates, when each fits an `i32`.
fn block_of(value: &Param) -> Option<[i32; 3]> {
    let Param::Vec3([x, y, z]) = value else {
        return None;
    };
    Some([
        i32::try_from(*x).ok()?,
        i32::try_from(*y).ok()?,
        i32::try_from(*z).ok()?,
    ])
}

/// `SetPlacement`'s block: the first vec3 of `(vec3, vec3, int, int)` (FACT layout; the second
/// vec3 equalled the first in 5 of the 6 S1 placements, its meaning is UNKNOWN).
pub(crate) fn placement_block(payload: &[u8]) -> Option<[i32; 3]> {
    placement(payload).map(|(pos, _)| pos)
}

/// `SetPlacement`'s block and its fourth parameter, the orientation (0 when it is missing or not
/// an int). OBSERVED in S1: the ints (0, 0) with the 5 blocks, (0, 1) with the crafting station,
/// whose spawn came turned a quarter (docs/research/s9-map-columns.md section 14).
pub(crate) fn placement(payload: &[u8]) -> Option<([i32; 3], i64)> {
    match payload_params(payload)?.as_slice() {
        [first @ Param::Vec3(_), Param::Vec3(_), rest @ ..] => {
            let orientation = match rest {
                [_, Param::Int(orientation), ..] => *orientation,
                _ => 0,
            };
            Some((block_of(first)?, orientation))
        }
        _ => None,
    }
}

/// Quarter turns of a placed object from `SetPlacement`'s orientation int (module docs).
pub(crate) fn quarter_turns(orientation: i64) -> u8 {
    // `rem_euclid(4)` is 0 to 3.
    orientation.rem_euclid(4) as u8
}

/// `DamageBlocks`' blocks, `(list[vec3])`; at most [`MAX_DAMAGE_CELLS`], the rest dropped.
pub(crate) fn damaged_blocks(payload: &[u8]) -> Option<Vec<[i32; 3]>> {
    let params = payload_params(payload)?;
    let [Param::List(list), ..] = params.as_slice() else {
        return None;
    };
    let blocks: Vec<[i32; 3]> = list
        .iter()
        .filter_map(block_of)
        .take(MAX_DAMAGE_CELLS)
        .collect();
    (!blocks.is_empty()).then_some(blocks)
}

/// `ConfirmBlockDestruction`'s and `SetTarget`'s block, `(vec3)`.
pub(crate) fn target_block(payload: &[u8]) -> Option<[i32; 3]> {
    match payload_params(payload)?.as_slice() {
        [first, ..] => block_of(first),
        [] => None,
    }
}

/// The block the held item at `path` places, if it places one ([`BlockCatalog::item_block`]).
pub(crate) fn item_block(blocks: &BlockCatalog, path: &[u8]) -> Option<BlockId> {
    blocks.item_block(std::str::from_utf8(path).ok()?)
}

/// The minimum corner of the 16³ chunk holding `pos`, and the cell's index in it,
/// `y·256 + z·16 + x` (OBSERVED order, s9 section 7).
pub(crate) fn chunk_cell(pos: [i32; 3]) -> ([i32; 3], u16) {
    let corner = pos.map(|v| v.div_euclid(CHUNK_EDGE) * CHUNK_EDGE);
    let [x, y, z] = pos.map(|v| v.rem_euclid(CHUNK_EDGE));
    // Each local coordinate is below 16, so the index is below 4096.
    let index = (y * 256 + z * 16 + x) as u16;
    (corner, index)
}

/// The `MAPDATA_BLOCK_CHANGE`s that show `cells`: one per chunk, in chunk order, its cells in
/// index order (the last of a cell named twice wins).
pub(crate) fn block_changes(cells: impl IntoIterator<Item = ([i32; 3], Cell)>) -> Vec<RawMessage> {
    let mut chunks: BTreeMap<[i32; 3], BTreeMap<u16, Cell>> = BTreeMap::new();
    for (pos, cell) in cells {
        let (corner, index) = chunk_cell(pos);
        chunks.entry(corner).or_default().insert(index, cell);
    }
    chunks
        .into_iter()
        .map(|(corner, cells)| {
            let overrides: Vec<CellOverride> = cells
                .into_iter()
                .map(|(index, cell)| CellOverride {
                    cell: index,
                    kind: cell.kind,
                    data: cell.data,
                    light: cell.light,
                })
                .collect();
            protocol::block_change(corner, &overrides)
        })
        .collect()
}

/// `messages` in order, in frames of at most [`MAP_FRAME_BYTES`] encoded bytes each (a larger
/// message alone in its own).
pub(crate) fn frames(messages: Vec<RawMessage>) -> Vec<Vec<RawMessage>> {
    let mut frames: Vec<Vec<RawMessage>> = Vec::new();
    let mut bytes = 0;
    for message in messages {
        let len = message.encoded_len();
        match frames.last_mut() {
            Some(frame) if bytes + len <= MAP_FRAME_BYTES => {
                frame.push(message);
                bytes += len;
            }
            _ => {
                frames.push(vec![message]);
                bytes = len;
            }
        }
    }
    frames
}

/// Whether the centre of the block at `pos` lies within [`BUILD_REACH`] of `at`.
pub(crate) fn within_reach(at: [f32; 3], pos: [i32; 3]) -> bool {
    within(at, pos, BUILD_REACH)
}

/// Whether the centre of the block at `pos` lies within [`BREAK_REACH`] of `at`.
pub(crate) fn within_break_reach(at: [f32; 3], pos: [i32; 3]) -> bool {
    within(at, pos, BREAK_REACH)
}

fn within(at: [f32; 3], pos: [i32; 3], reach: f32) -> bool {
    let distance_squared: f64 = (0..3)
        .map(|i| {
            let centre = f64::from(pos[i]) + 0.5;
            let d = centre - f64::from(at[i]);
            d * d
        })
        .sum();
    let reach = f64::from(reach);
    distance_squared.is_finite() && distance_squared <= reach * reach
}

/// A block position as trove-world's.
pub(crate) fn block_pos(pos: [i32; 3]) -> BlockPos {
    let [x, y, z] = pos;
    BlockPos::new(x, y, z)
}

#[cfg(test)]
mod tests {
    use trove_codec::generated::exe_103_457 as wire;
    use trove_codec::typed::Message;

    use super::*;
    use crate::reading;

    fn payload(params: &[Param]) -> Vec<u8> {
        let mut bytes = net_event::encode_params(params);
        bytes.push(0x00);
        bytes
    }

    #[test]
    fn payloads_read_as_the_captures_show_them() {
        // SetPlacement (vec3, vec3, int, int)·00, 17 to 19 B in S1.
        let place = payload(&[
            Param::Vec3([70, 91, -12]),
            Param::Vec3([69, 91, -10]),
            Param::Int(0),
            Param::Int(3),
        ]);
        assert!((17..=24).contains(&place.len()), "{}", place.len());
        assert_eq!(placement_block(&place), Some([70, 91, -12]));
        assert_eq!(placement(&place), Some(([70, 91, -12], 3)));
        // Without the ints the orientation is 0.
        let bare = payload(&[Param::Vec3([1, 2, 3]), Param::Vec3([1, 2, 3])]);
        assert_eq!(placement(&bare), Some(([1, 2, 3], 0)));
        assert_eq!(quarter_turns(1), 1);
        assert_eq!(quarter_turns(5), 1);
        assert_eq!(quarter_turns(-1), 3);
        assert_eq!(placement_block(&payload(&[Param::Vec3([1, 2, 3])])), None);
        assert_eq!(placement_block(b"\x00"), None);
        // DamageBlocks (list[vec3])·00: `16 02 01 10 <x y z> 00`.
        let damage = [
            0x16, 0x02, 0x01, 0x10, 0x80, 0x01, 0xa0, 0x01, 0x81, 0x01, 0x00,
        ];
        assert_eq!(damaged_blocks(&damage), Some(vec![[64, 80, -65]]));
        let many: Vec<Param> = (0..40).map(|i| Param::Vec3([i, 1, 2])).collect();
        let blocks = damaged_blocks(&payload(&[Param::List(many)])).unwrap();
        assert_eq!(blocks.len(), MAX_DAMAGE_CELLS);
        assert_eq!(damaged_blocks(&payload(&[Param::List(Vec::new())])), None);
        // ConfirmBlockDestruction and SetTarget (vec3)·00.
        assert_eq!(
            target_block(&payload(&[Param::Vec3([5, 6, 7])])),
            Some([5, 6, 7])
        );
        assert_eq!(target_block(&payload(&[Param::Int(5)])), None);
        // Coordinates beyond i32 are refused.
        assert_eq!(
            target_block(&payload(&[Param::Vec3([i64::from(i32::MAX) + 1, 0, 0])])),
            None
        );
        assert_eq!(target_block(&payload(&[Param::text("")])), None);
    }

    #[test]
    fn cells_group_into_one_change_per_chunk() {
        let cell = |kind| Cell {
            kind,
            data: 1,
            light: 0,
        };
        assert_eq!(
            chunk_cell([70, 91, -12]),
            ([64, 80, -16], 11 * 256 + 4 * 16 + 6)
        );
        assert_eq!(chunk_cell([-1, 0, 15]), ([-16, 0, 0], 15 * 16 + 15));
        let changes = block_changes([
            ([70, 91, -12], cell(1)),
            ([71, 91, -12], cell(2)),
            ([70, 91, -12], cell(3)),
            ([-1, 0, 15], cell(0)),
        ]);
        assert_eq!(changes.len(), 2);
        let (corner, cells) = reading::parse_block_change(&changes[0]).unwrap();
        assert_eq!(corner, [-16, 0, 0]);
        assert_eq!(cells.len(), 1);
        let (corner, cells) = reading::parse_block_change(&changes[1]).unwrap();
        assert_eq!(corner, [64, 80, -16]);
        let kinds: Vec<(u16, u16)> = cells.iter().map(|c| (c.cell, c.kind)).collect();
        assert_eq!(kinds, [(2886, 3), (2887, 2)], "the last of a cell wins");
        assert_eq!(
            wire::MapdataBlockChange::from_raw(&changes[1])
                .unwrap()
                .overrides
                .data_high,
            Some(vec![1, 1])
        );
    }

    #[test]
    fn changes_share_frames_up_to_the_budget_in_order() {
        let cell = Cell {
            kind: 21,
            data: 0x00FF_0000,
            light: 0,
        };
        // Ten half-full chunks of 2,048 cells each: one change apiece, about 18 KB each.
        let cells = (0..10).flat_map(|chunk| {
            (0..2048).map(move |i| ([chunk * 16 + i % 16, i / 256, i / 16 % 16], cell))
        });
        let changes = block_changes(cells);
        assert_eq!(changes.len(), 10);
        let sizes: Vec<usize> = changes.iter().map(RawMessage::encoded_len).collect();
        assert!(
            sizes
                .iter()
                .all(|&size| size > 4096 && size < MAP_FRAME_BYTES)
        );
        let order: Vec<RawMessage> = changes.clone();
        let framed = frames(changes);
        assert!(framed.len() > 1 && framed.len() < 10, "{}", framed.len());
        for frame in &framed {
            let bytes: usize = frame.iter().map(RawMessage::encoded_len).sum();
            assert!(bytes <= MAP_FRAME_BYTES);
        }
        assert_eq!(framed.concat(), order, "nothing lost or reordered");
        // One message alone fills one frame, whatever its size; none gives none.
        assert_eq!(frames(order[..1].to_vec()).len(), 1);
        assert!(frames(Vec::new()).is_empty());
    }

    #[test]
    fn reach_is_measured_to_the_blocks_centre() {
        let at = [10.0, 80.0, 10.0];
        assert!(within_reach(at, [10, 80, 10]));
        assert!(within_reach(at, [21, 80, 10]));
        assert!(!within_reach(at, [22, 80, 10]));
        assert!(!within_reach([f32::NAN, 0.0, 0.0], [0, 0, 0]));
        assert!(within_break_reach(at, [22, 80, 10]));
        assert!(within_break_reach(at, [73, 80, 10]));
        assert!(!within_break_reach(at, [74, 80, 10]));
    }

    #[test]
    fn the_block_tool_does_the_clients_own_damage() {
        // troved's stat 14 of 1,000 does 100 a hit; under 10 does nothing (mining.md section 1.1).
        assert_eq!(hit_damage(1000.0), 100);
        assert_eq!(hit_damage(250.0), 25);
        assert_eq!(hit_damage(1001.0), 100, "truncated");
        assert_eq!(hit_damage(10.0), 1);
        assert_eq!(hit_damage(9.0), 0);
        assert_eq!(hit_damage(0.0), 0);
        assert_eq!(hit_damage(-50.0), 0);
        assert_eq!(hit_damage(f32::NAN), 0);
        let base = crate::world::content::BaseStats::of(trove_world::data::Data::builtin());
        assert_eq!(hit_damage(base.0[MINING_STAT]), 100);
    }
}

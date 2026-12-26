//! Block edits on the wire: what a player's build
//! requests are, how a block becomes a map cell, and the wear of damaged blocks.

use std::collections::BTreeMap;
use std::sync::Arc;

use bytes::Bytes;
use libretrv_codec::RawMessage;
use libretrv_content::blueprint::anchor_object_turns;
use libretrv_content::kiwi::Cell;
use libretrv_world::{BlockCatalog, BlockId, BlockPos};

use super::net_event::{self, Param};
use crate::protocol::{self, CellOverride};

/// How far from the player's feet a placement may reach, in blocks (straight-line distance to the
/// block's centre).
pub(crate) const BUILD_REACH: f32 = 12.0;

/// How far a hit or a destruction may reach: generous, since ranged attacks break blocks from afar
/// and a refusal puts a block the client already took away back (mined blocks must stay gone).
pub(crate) const BREAK_REACH: f32 = 64.0;

/// Most blocks one `DamageBlocks` names that are taken. The official client names one each.
pub(crate) const MAX_DAMAGE_CELLS: usize = 16;

/// The stat the block tool's damage reads: 14, the exe's Mining, the game's Lasermancy (the
/// stat getter `FUN_1408f2530(stats, 0xE)`).
pub(crate) const MINING_STAT: usize = 14;

/// The block tool's power, its `DamageParameters` field 2: a block of a higher hardness takes no
/// damage (seen in the install's `prefabs/ability_delete_block.binfab`, component 0x8A; the
/// rule). trvd sends it as `MAPDATA_BLOCK_DAMAGE` field 4, where the official server put it.
pub(crate) const BLOCK_TOOL_POWER: u32 = 300;

/// The block tool's damage type: mining (`ability_delete_block` f11 3).
pub(crate) const BLOCK_TOOL_TYPE: i64 = libretrv_content::tables::MINING_DAMAGE_TYPE;

/// The block tool's factor of the Mining term, `DamageParameters` field 12 (1.0 in the
/// tool's prefab).
const BLOCK_TOOL_FACTOR: f32 = 1.0;

/// The block tool's own damage, `DamageParameters` field 31 (0 in the tool's prefab).
const BLOCK_TOOL_DAMAGE: f32 = 0.0;

/// What one hit of the block tool does to a block for a player whose stat 14 is `stat14`: the
/// client's own amount, `trunc((float)(stat14 * f12) * 0.1 + f31)`, 0 when that is not above 0
/// (`FUN_140765c00`).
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
/// stamp ([`super::stamp::MAX_STAMP_VOXELS`]).
pub(crate) const MAX_ENTRY_EDITS: usize = super::stamp::MAX_STAMP_VOXELS;

/// Most bytes of the messages that share one frame (`super::host::Lane`). The official
/// server batched its map data except the columns.
pub(crate) const MAP_FRAME_BYTES: usize = 64 * 1024;

/// Edge of a map chunk in blocks (s9 section 1).
const CHUNK_EDGE: i32 = 16;

/// Most cells a dragged line places (build 457 `FUN_14077ef20`).
pub(crate) const MAX_LINE: usize = 20;

/// The block kind a line of which is one cell (build 457 `FUN_14077ef20`: type 177).
pub(crate) const SINGLE_KIND: u16 = 177;

/// The component wire id whose item places one cell at a time (build 457 `FUN_14077ef20`: index
/// 0x1ED, wire id twice the index).
pub(crate) const SINGLE_COMPONENT: u64 = 0x3DA;

/// The building tool's bits of a placed cell's data word, wire bits 24 to 28 (build 457
/// `FUN_14077f260`).
pub(crate) const TOOL_MASK: u32 = 0x1F00_0000;

/// A build request of one player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BuildRequest {
    /// Place the block the held item at `item` (its prefab path) places
    /// ([`BlockCatalog::item_block`]) at `pos`, or on the line from `pos` to `to`,
    /// each cell's data word carrying `tool` in its bits 24 to 28 ([`tool_bits`]).
    Place {
        pos: [i32; 3],
        item: Bytes,
        to: Option<[i32; 3]>,
        tool: u32,
    },
    /// Place the object the held item at `item` places on the cell `pos`, turned by
    /// `orientation` and hung by `tilt` (`SetPlacement`'s fourth and third parameters: the tool
    /// sets the third to 1 on a wall, `FUN_140584540`).
    PlaceObject {
        pos: [i32; 3],
        item: Bytes,
        orientation: i64,
        tilt: i64,
    },
    /// Build the framework of the held item at `item` (its prefab path), the blueprint `name`, on
    /// the cell `pos`, turned by `rotation`; `blueprint` is that blueprint once the
    /// connection has read it off the async runtime.
    Framework {
        pos: [i32; 3],
        item: Bytes,
        rotation: i64,
        name: String,
        blueprint: Option<super::stamp::Loaded>,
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
            Self::Framework { .. } => "framework",
            Self::Damage { .. } => "damage",
            Self::Destroy { .. } => "destroy",
        }
    }
}

/// An item RPC payload's parameters: the nested parameters before the final `0x00`.
pub(crate) fn payload_params(payload: &[u8]) -> Option<Vec<Param>> {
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

/// `SetPlacement`'s block and its fourth parameter, the orientation (0 when it's missing or not
/// an int). In S1 the ints were (0, 0) with the 5 blocks, and (0, 1) with the crafting station,
/// whose spawn came turned a quarter.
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

/// A framework's `SetPlacement`: its cell and rotation, `(vec3, int)` (build 457 `FUN_1401330b0`),
/// or the building tool's `(vec3, vec3, int, int)` read as [`placement`]; a missing int reads 0.
pub(crate) fn framework_placement(payload: &[u8]) -> Option<([i32; 3], i64)> {
    match payload_params(payload)?.as_slice() {
        [Param::Vec3(_), Param::Vec3(_), ..] => placement(payload),
        [cell @ Param::Vec3(_), rest @ ..] => {
            let rotation = match rest {
                [Param::Int(rotation), ..] => *rotation,
                _ => 0,
            };
            Some((block_of(cell)?, rotation))
        }
        _ => None,
    }
}

/// The blueprint name of a framework's 0x324 path (its file stem: `frameworks/FW_x.blueprint`
/// and `2024/placeables/frameworks/FW_x` both name `FW_x`, as the install's blueprints are found by
/// stem).
pub(crate) fn framework_name(path: &str) -> &str {
    let stem = path.rsplit('/').next().unwrap_or(path);
    stem.strip_suffix(".blueprint").unwrap_or(stem)
}

/// `SetPlacement`'s two corners, its rotation and its value, `(vec3, vec3, int, int)`; a missing
/// int reads 0.
pub(crate) fn placement_line(payload: &[u8]) -> Option<([i32; 3], [i32; 3], i64, i64)> {
    match payload_params(payload)?.as_slice() {
        [from @ Param::Vec3(_), to @ Param::Vec3(_), rest @ ..] => {
            let int = |at: usize| match rest.get(at) {
                Some(Param::Int(value)) => *value,
                _ => 0,
            };
            Some((block_of(from)?, block_of(to)?, int(0), int(1)))
        }
        _ => None,
    }
}

/// The building tool's bits of the data word of a cell it places turned by `rotation` with the
/// value `value`: `(rotation & 7) << 24 | (value & 3) << 27` (build 457 `FUN_14077f260`). The
/// client's own tool starts with value 3 (`FUN_140778d50`).
pub(crate) fn tool_bits(rotation: i64, value: i64) -> u32 {
    // Masked to 3 and 2 bits, each fits.
    ((rotation & 7) as u32) << 24 | ((value & 3) as u32) << 27
}

/// The data word of a placed cell of `material_data` with the tool's bits `tool`: the material's
/// value in bits 0 to 23, the tool's in 24 to 28 (`(data & 0xE0FFFFFF) | tool`, build 457).
pub(crate) fn placed_word(material_data: u32, tool: u32) -> u32 {
    (material_data & !TOOL_MASK) | (tool & TOOL_MASK)
}

/// The cells a dragged line from `from` to `to` places, in order, at most `cap`: the client's own
/// walk (build 457 `FUN_140903c60` with `FUN_140780050`). It takes each cell crossed by the segment
/// between the corners' centres. It steps along the axis whose next boundary is nearest (ties to y,
/// then z before x).
pub(crate) fn line_cells(from: [i32; 3], to: [i32; 3], cap: usize) -> Option<Vec<[i32; 3]>> {
    let mut cells: Vec<[i32; 3]> = Vec::new();
    // The visit: false once the cap is reached, the walk then stopped.
    let mut visit = |cell: [i32; 3]| {
        if cells.len() >= cap {
            return false;
        }
        cells.push(cell);
        true
    };
    let walked = if from == to {
        visit(from)
    } else {
        let start = from.map(|at| at as f32 + 0.5);
        let end = to.map(|at| at as f32 + 0.5);
        let delta: [f32; 3] = std::array::from_fn(|axis| end[axis] - start[axis]);
        let length = delta.iter().map(|d| d * d).sum::<f32>().sqrt();
        let direction = delta.map(|d| d / length);
        let step = direction.map(|d| if d >= 0.0 { 1 } else { -1 });
        let mut cell = from;
        let mut next: [f32; 3] = std::array::from_fn(|axis| {
            let edge = cell[axis] + i32::from(step[axis] > 0);
            if direction[axis] == 0.0 {
                f32::MAX
            } else {
                (edge as f32 - start[axis]) / direction[axis]
            }
        });
        let span: [f32; 3] = std::array::from_fn(|axis| {
            if direction[axis] == 0.0 {
                f32::MAX
            } else {
                step[axis] as f32 / direction[axis]
            }
        });
        let mut walked = visit(cell);
        while walked {
            let axis = if next[0] < next[1] {
                if next[2] <= next[0] { 2 } else { 0 }
            } else if next[2] <= next[1] {
                2
            } else {
                1
            };
            next[axis] += span[axis];
            cell[axis] += step[axis];
            let past = if step[axis] > 0 {
                cell[axis] > to[axis]
            } else {
                cell[axis] < to[axis]
            };
            if past {
                break;
            }
            walked = visit(cell);
        }
        walked
    };
    let short = cells.len() == cap && cells.last() != Some(&to);
    (walked && !short).then_some(cells)
}

/// The quarter turns of `SetPlacement`'s orientation int, +90 degrees each.
pub(crate) fn quarter_turns(orientation: i64) -> u8 {
    // `rem_euclid(4)` is 0 to 3.
    orientation.rem_euclid(4) as u8
}

/// A placed object's quarter turns from `SetPlacement`'s orientation int: the client counts them as
/// a blueprint anchor's, from a yaw of 180 degrees (`FUN_140586d90`).
pub(crate) fn object_turns(orientation: i64) -> u8 {
    anchor_object_turns(quarter_turns(orientation))
}

/// How an object hangs from `SetPlacement`'s third parameter, the tool's three bits.
pub(crate) fn object_tilt(tilt: i64) -> u8 {
    // Masked to 3 bits, it fits.
    (tilt & 7) as u8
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

/// The minimum corner of the 16^3 chunk holding `pos`, and the cell's index in it,
/// `y * 256 + z * 16 + x`.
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
    block_changes_with(cells, Vec::new())
}

/// [`block_changes`] whose list 4 carries `bodies`, the block entities of their cells
/// ([`protocol::block_change_with`]), list 4 alone where no cell of its chunk changed.
pub(crate) fn block_changes_with(
    cells: impl IntoIterator<Item = ([i32; 3], Cell)>,
    bodies: impl IntoIterator<Item = ([i32; 3], Arc<[u8]>)>,
) -> Vec<RawMessage> {
    type Chunk = (BTreeMap<u16, Cell>, BTreeMap<u16, Arc<[u8]>>);
    let mut chunks: BTreeMap<[i32; 3], Chunk> = BTreeMap::new();
    for (pos, cell) in cells {
        let (corner, index) = chunk_cell(pos);
        chunks.entry(corner).or_default().0.insert(index, cell);
    }
    for (pos, body) in bodies {
        let (corner, index) = chunk_cell(pos);
        chunks.entry(corner).or_default().1.insert(index, body);
    }
    chunks
        .into_iter()
        .map(|(corner, (cells, bodies))| {
            let overrides: Vec<CellOverride> = cells
                .iter()
                .map(|(&index, cell)| CellOverride {
                    cell: index,
                    kind: cell.kind,
                    data: cell.data,
                    light: cell.light,
                })
                .collect();
            let bodies: Vec<(u16, &[u8])> = (bodies.iter())
                .map(|(&index, body)| (index, &body[..]))
                .collect();
            protocol::block_change_with(corner, &overrides, &bodies)
        })
        .collect()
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

/// A block position as libretrv-world's.
pub(crate) fn block_pos(pos: [i32; 3]) -> BlockPos {
    let [x, y, z] = pos;
    BlockPos::new(x, y, z)
}

#[cfg(test)]
mod tests {
    use libretrv_codec::generated::exe_103_457 as wire;
    use libretrv_codec::typed::Message;

    use super::*;
    use crate::reading;

    fn payload(params: &[Param]) -> Vec<u8> {
        let mut bytes = net_event::encode_params(params);
        bytes.push(0x00);
        bytes
    }

    #[test]
    fn payloads_match_captures() {
        // SetPlacement (vec3, vec3, int, int) * 00, 17 to 19 B in S1.
        let place = payload(&[
            Param::Vec3([70, 91, -12]),
            Param::Vec3([69, 91, -10]),
            Param::Int(0),
            Param::Int(3),
        ]);
        assert!((17..=24).contains(&place.len()), "{}", place.len());
        assert_eq!(placement(&place), Some(([70, 91, -12], 3)));
        let line = placement_line(&place);
        assert_eq!(line, Some(([70, 91, -12], [69, 91, -10], 0, 3)));
        // Without the ints the orientation is 0.
        let bare = payload(&[Param::Vec3([1, 2, 3]), Param::Vec3([1, 2, 3])]);
        assert_eq!(placement(&bare), Some(([1, 2, 3], 0)));
        assert_eq!(quarter_turns(1), 1);
        assert_eq!(quarter_turns(5), 1);
        assert_eq!(quarter_turns(-1), 3);
        assert_eq!(placement_line(&payload(&[Param::Vec3([1, 2, 3])])), None);
        assert_eq!(placement_line(b"\x00"), None);
        // DamageBlocks (list[vec3]) * 00: `16 02 01 10 <x y z> 00`.
        let damage = [
            0x16, 0x02, 0x01, 0x10, 0x80, 0x01, 0xa0, 0x01, 0x81, 0x01, 0x00,
        ];
        assert_eq!(damaged_blocks(&damage), Some(vec![[64, 80, -65]]));
        let many: Vec<Param> = (0..40).map(|i| Param::Vec3([i, 1, 2])).collect();
        let blocks = damaged_blocks(&payload(&[Param::List(many)])).unwrap();
        assert_eq!(blocks.len(), MAX_DAMAGE_CELLS);
        assert_eq!(damaged_blocks(&payload(&[Param::List(Vec::new())])), None);
        // ConfirmBlockDestruction and SetTarget (vec3) * 00.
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
    fn reads_framework_placement() {
        let short = payload(&[Param::Vec3([3, 4, 5]), Param::Int(2)]);
        assert_eq!(framework_placement(&short), Some(([3, 4, 5], 2)));
        let bare = payload(&[Param::Vec3([3, 4, 5])]);
        assert_eq!(framework_placement(&bare), Some(([3, 4, 5], 0)));
        let long = payload(&[
            Param::Vec3([3, 4, 5]),
            Param::Vec3([3, 4, 5]),
            Param::Int(0),
            Param::Int(1),
        ]);
        assert_eq!(framework_placement(&long), Some(([3, 4, 5], 1)));
        assert_eq!(
            framework_name("frameworks/FW_undead_tree_large.blueprint"),
            "FW_undead_tree_large"
        );
        assert_eq!(
            framework_name("2024/placeables/frameworks/FW_wrestling_ring"),
            "FW_wrestling_ring"
        );
    }

    #[test]
    fn drag_follows_client_line() {
        let line = payload(&[
            Param::Vec3([0, 5, 0]),
            Param::Vec3([6, 5, 0]),
            Param::Int(2),
            Param::Int(3),
        ]);
        assert_eq!(placement_line(&line), Some(([0, 5, 0], [6, 5, 0], 2, 3)));
        assert_eq!(tool_bits(2, 3), 0x1A00_0000);
        assert_eq!(placed_word(0xFF2C_7001, tool_bits(2, 3)), 0xFA2C_7001);
        // Seven cells along x, in order.
        let cells = line_cells([0, 5, 0], [6, 5, 0], 20).unwrap();
        assert_eq!(cells, (0..7).map(|x| [x, 5, 0]).collect::<Vec<_>>());
        // Backwards too, and a single cell.
        assert_eq!(line_cells([2, 0, 0], [0, 0, 0], 3).unwrap().len(), 3);
        assert_eq!(line_cells([1, 2, 3], [1, 2, 3], 1), Some(vec![[1, 2, 3]]));
        // A cap short of the second corner refuses the whole line.
        assert_eq!(line_cells([0, 5, 0], [6, 5, 0], 5), None);
        assert_eq!(
            line_cells([0, 5, 0], [6, 5, 0], 7).map(|c| c.len()),
            Some(7)
        );
        assert_eq!(line_cells([0, 0, 0], [0, 0, 0], 0), None);
        // A diagonal crosses through edges: the tie steps y before x, so each cell touches the last.
        let diagonal = line_cells([0, 0, 0], [2, 2, 0], 20).unwrap();
        assert_eq!(
            diagonal,
            [[0, 0, 0], [0, 1, 0], [1, 1, 0], [1, 2, 0], [2, 2, 0]]
        );
        for pair in diagonal.windows(2) {
            let steps: i32 = (0..3).map(|i| (pair[1][i] - pair[0][i]).abs()).sum();
            assert_eq!(steps, 1);
        }
    }

    #[test]
    fn cells_group_per_chunk() {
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
    fn reach_measured_to_centre() {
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
    fn block_tool_matches_client_damage() {
        // trvd's stat 14 of 1,000 does 100 a hit; under 10 does nothing.
        assert_eq!(hit_damage(1000.0), 100);
        assert_eq!(hit_damage(250.0), 25);
        assert_eq!(hit_damage(1001.0), 100, "truncated");
        assert_eq!(hit_damage(10.0), 1);
        assert_eq!(hit_damage(9.0), 0);
        assert_eq!(hit_damage(0.0), 0);
        assert_eq!(hit_damage(-50.0), 0);
        assert_eq!(hit_damage(f32::NAN), 0);
        let base = crate::world::content::BaseStats::of(libretrv_world::data::Data::builtin());
        assert_eq!(hit_damage(base.0[MINING_STAT]), 100);
    }
}

//! What a block converter in its `TransformerPrefab` mode does to the world's cells (Shadow Titans
//! step S1b; `trove_content::tables::converter`). Each act the effects queued ([`crate::effects`])
//! puts its block in each cell its shape meets about its holder (`cells::overlaps`) that its
//! `Supported` filter takes ([`block_kinds::supported`]) and its kinds let in (FACT
//! `FUN_140624200`), while its holder lives and its end has not come (ours: the holder's removal
//! comes first in the tick of its end, so that it puts nothing after; Shadow Titans step HK3): the
//! block's kind, the cell's flags with its own set and cleared, value 0, the quarter turn of its
//! caster's facing (FACT, exe 103-457 `FUN_1406279d0`, `FUN_1408f9540`; INFERRED that the caster
//! is its holder, the effect entity whose 0x140 applies it, born facing its bone's heading), lit
//! as a placed block's (ours), in a world type it does not refuse ([`world_type`]), in one block
//! change to every player present, who then touch what they stand on ([`crate::traps`]). The cells
//! go in the world's transient layer, never saved, and with `lasts` go back that much later unless
//! they changed (FACT: a change of kind cancels it, `FUN_1409268a0`), in one block change per
//! tick. A cell an edit, a cornerstone or a placed object holds, or a protected area, is not taken
//! (ours: the transient layer lies under them, and a block is never placed in an object's cell; the
//! exe skips protected cells).

use std::time::{Duration, Instant};

use tracing::debug;
use trove_content::kiwi::Cell;
use trove_content::tables::BlockTransformer;
use trove_store::WorldKind;

use crate::ability_entities::cells::{shape_cells, turned};
use crate::block::Block;
use crate::block_kinds;
use crate::columns::SOLID_LIGHT;
use crate::events::{BlockChange, EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::BlockPos;
use crate::instance::Instance;

/// An act the effects queued (module docs): the converter's, its holder and where it stood and
/// faced.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Conversion {
    pub(crate) transformer: BlockTransformer,
    pub(crate) holder: EntityId,
    pub(crate) at: [f32; 3],
    pub(crate) yaw: f32,
}

/// A converted cell that goes back (module docs): when, where, the cell put there and the
/// transient one it replaced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Revert {
    at: Instant,
    pos: BlockPos,
    put: Cell,
    was: Option<Cell>,
}

/// The world type of `kind`'s worlds in the exe's table (FACT, `0x1413455C0`: 10 Hub, 11 Home,
/// 12 Adventure): a run and the tower's lobby are served as adventure worlds (`WORLD_DATA` mode
/// 12), and a cornerstone world is a player's own (INFERRED; never an instance), so a piñata, of
/// "Hub and Club worlds" and Home in its 0x1DE, may be thrown there.
pub(crate) fn world_type(kind: WorldKind) -> i64 {
    match kind {
        WorldKind::Hub => 10,
        WorldKind::Cornerstone => 11,
        WorldKind::Adventure | WorldKind::Run | WorldKind::TowerLobby => 12,
    }
}

/// The quarter turn of a cell put by a holder facing `yaw`, wire data bits 27 and 28 (FACT,
/// `FUN_1408f9540`): 0 or 2 along ±z, else 1 or 3 along ±x.
fn quarter(yaw: f32) -> u32 {
    let (x, z) = yaw.sin_cos();
    match (z.abs() >= x.abs(), z >= 0.0, x >= 0.0) {
        (true, true, _) => 0,
        (true, false, _) => 2,
        (false, _, true) => 1,
        (false, _, false) => 3,
    }
}

impl Instance {
    /// The converters' part of the tick at `now` (module docs): the cells due go back, then each
    /// act queued puts its cells.
    pub(crate) fn tick_converters(&mut self, now: Instant) -> Vec<Outgoing> {
        let mut changes = vec![self.revert_due(now)];
        for act in std::mem::take(&mut self.sim.converting) {
            let ents = &self.sim.ents;
            let ends = [
                ents.lifetime.get(&act.holder),
                ents.removal.get(&act.holder),
            ];
            let ended = ends.into_iter().flatten().any(|end| *end <= now);
            if self.sim.live(act.holder) && !ended {
                changes.push(self.convert(&act, now));
            }
        }
        let laid = changes[1..].iter().any(|put| !put.is_empty());
        let mut events: Vec<Outgoing> = (changes.into_iter().filter(|put| !put.is_empty()))
            .flat_map(|put| self.to_all(&WorldEvent::BlocksChanged(put)))
            .collect();
        let present: Vec<SessionId> = self.sim.players.keys().copied().filter(|_| laid).collect();
        for session in present {
            events.extend(self.follow_touches(session, now));
        }
        events
    }

    /// The cells `act` puts at `now` (module docs).
    fn convert(&mut self, act: &Conversion, now: Instant) -> Vec<BlockChange> {
        let transformer = &act.transformer;
        let world = world_type(self.kind());
        let allowed = transformer.allowed.is_empty() || transformer.allowed.contains(&world);
        if !allowed || transformer.refused.contains(&world) {
            return Vec::new();
        }
        let blocks = &self.content().blocks;
        let kind_of = |id| u16::try_from(blocks.material(id)?.block_type).ok();
        let found = blocks.item_block(&transformer.block);
        let Some((id, kind)) = found.and_then(|id| Some((id, kind_of(id)?))) else {
            debug!(block = %transformer.block, "a converter's block the catalog lacks; nothing put");
            return Vec::new();
        };
        let offset = turned(transformer.offset, act.yaw);
        let anchor = [0, 1, 2].map(|axis| act.at[axis] + offset[axis]);
        let [set, clear] = transformer.flags.map(|flags| (flags & 7) << 29);
        let (open, bounds, block) = (self.is_open(), self.config().bounds, Block::Palette(id));
        let mut changes = Vec::new();
        for pos in shape_cells(transformer.shape, anchor, act.yaw) {
            let below = BlockPos::new(pos.x, pos.y - 1, pos.z);
            let (Some(cell), Some(under)) = (self.cell_at(pos, open), self.cell_at(below, open))
            else {
                continue;
            };
            let [let_in, refused] = &transformer.kinds;
            let takes = (transformer.air || cell.is_solid())
                && (let_in.is_empty() || let_in.contains(&cell.kind))
                && !refused.contains(&cell.kind)
                && block_kinds::supported(cell.kind, under.kind, below.y)
                && pos.is_in(&bounds)
                && self.is_generated(pos)
                && self.object_at(pos).is_none()
                && self.protection_at(pos).is_none();
            if !takes {
                continue;
            }
            let data = (((cell.data & 0xE000_0000) | set) & !clear) | (quarter(act.yaw) << 27);
            let put = Cell {
                kind,
                data,
                light: SOLID_LIGHT,
            };
            let was = self.transient.get(pos);
            self.transient.set(pos, put);
            let lasts = transformer.lasts.map(Duration::try_from_secs_f32);
            if let Some(at) = lasts.and_then(|lasts| now.checked_add(lasts.ok()?)) {
                self.reverts.push(Revert { at, pos, put, was });
            }
            changes.push(BlockChange { pos, block });
        }
        changes
    }

    /// The converted cells due by `now` go back where they still hold what was put (module docs):
    /// those a player is shown.
    fn revert_due(&mut self, now: Instant) -> Vec<BlockChange> {
        let due: Vec<Revert> = self.reverts.extract_if(.., |r| r.at <= now).collect();
        let mut changes = Vec::new();
        for Revert { pos, put, was, .. } in due {
            if self.transient.get(pos) != Some(put) {
                continue;
            }
            match was {
                Some(cell) => self.transient.set(pos, cell),
                None => self.transient.remove(pos),
            }
            if self.is_generated(pos) {
                let block = self.block_at(pos);
                changes.push(BlockChange { pos, block });
            }
        }
        changes
    }
}

//! What a block converter in its `TransformerPrefab` mode does to the world's cells (Shadow Titans
//! step S1b; `trove_content::tables::converter`). Each act the effects queued ([`crate::effects`])
//! puts its block in each cell its shape meets about its holder (`cells::overlaps`) that its
//! `Supported` filter takes, when it holds one ([`block_kinds::supported`]), its kinds let in (FACT
//! `FUN_140624200`) and whose stored flags hold none its `Flags` refuses, while its holder lives
//! and its end has not come (ours: the holder's removal comes first in the tick of its end, so that
//! it puts nothing after; Shadow Titans step HK3): the block's kind, the cell's flags with its own
//! set and cleared, value 0, the quarter turn of its caster's facing (FACT, exe 103-457
//! `FUN_1406279d0`, `FUN_1408f9540`; INFERRED that the caster is its holder, the effect entity
//! whose 0x140 applies it, born facing its bone's heading), lit as a placed block's (ours), in a
//! world type it does not refuse ([`world_type`]), in one block change to every player present, who
//! then touch what they stand on ([`crate::traps`]). The cells go in the world's transient layer,
//! never saved, and with `lasts` go back that much later unless they changed (FACT: a change of
//! kind cancels it, `FUN_1409268a0`), in one block change per tick. A cell an edit, a cornerstone
//! or a placed object holds, or a protected area, is not taken (ours: the transient layer lies
//! under them, and a block is never placed in an object's cell; the exe skips protected cells).
//!
//! What a converter with `lasts` lays of a liquid that flows ([`FLOWS`]: acid) is a patch
//! ([`Flow`]) that spreads while its holder lives, every tuning.yaml `liquids.flow_ms` from its
//! first act: each flowing cell of it with two sources of any patch beside it, along
//! x or z at its level, becomes a source, then each source puts the flowing liquid, data 0, in each
//! air cell beside it that a converter could take (OBSERVED 103-463 capture 2026-11-14: an
//! isolated Hydrakken pool's 12 cells grew to 26, the ring along their sides, in 1.5 s; two pools
//! side by side to about 48 over 5 s; flowing acid's bits 27 to 31 zero; INFERRED the rule, ours
//! the period, the four sides and data 0). Only patches count as sources, so the patches grow no
//! further than one cell past their sources' box, and none past `liquids.flow_most` cells (ours).
//! The cells it spread go back with its first act's, `lasts` after it (OBSERVED: every cell of a
//! patch, the flowed ones too, 155, in one batch 12 s and a tick on).

use std::collections::BTreeSet;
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

/// The liquids a converter lays that flow, each with the kind it flows as (module docs; FACT the
/// kinds, `crate::liquids`): acid, 83, as flowing acid, 84 (OBSERVED 103-463 capture 2026-11-14,
/// 343 sets beside the Hydrakken's pools).
const FLOWS: [(u16, u16); 1] = [(83, 84)];

/// A patch of a liquid that flows, which one holder's converter laid (module docs).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Flow {
    holder: EntityId,
    /// The liquid's block, the source cell the converter put and the flowing cell it spreads.
    block: Block,
    source: Cell,
    flowing: Cell,
    /// Its source cells, the converter's and those a spread turned, and the flowing ones.
    sources: BTreeSet<BlockPos>,
    flowed: BTreeSet<BlockPos>,
    /// Its next spread.
    next: Instant,
    /// When its first act's cells go back, and so the flowed ones.
    back: Instant,
}

/// The four cells beside `pos` along x and z.
fn beside(pos: BlockPos) -> [BlockPos; 4] {
    [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|(x, z)| BlockPos::new(pos.x + x, pos.y, pos.z + z))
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
    /// act queued puts its cells, then the patches due spread.
    pub(crate) fn tick_converters(&mut self, now: Instant) -> Vec<Outgoing> {
        let mut changes = vec![self.revert_due(now)];
        for act in std::mem::take(&mut self.sim.converting) {
            if self.holds_on(act.holder, now) {
                changes.push(self.convert(&act, now));
            }
        }
        changes.push(self.flow_due(now));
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

    /// Whether the converter's holder `holder` lives at `now` and its end has not come (module
    /// docs).
    fn holds_on(&self, holder: EntityId, now: Instant) -> bool {
        let ents = &self.sim.ents;
        let ends = [ents.lifetime.get(&holder), ents.removal.get(&holder)];
        let ended = ends.into_iter().flatten().any(|end| *end <= now);
        self.sim.live(holder) && !ended
    }

    /// The cell at `pos` and the one under it where a converter may put a cell (module docs): in
    /// the world's bounds, of its generated terrain, with no object and no protected area.
    fn convertible(&self, pos: BlockPos) -> Option<(Cell, Cell)> {
        let (open, below) = (self.is_open(), BlockPos::new(pos.x, pos.y - 1, pos.z));
        let (cell, under) = (self.cell_at(pos, open)?, self.cell_at(below, open)?);
        let free = pos.is_in(&self.config().bounds)
            && self.is_generated(pos)
            && self.object_at(pos).is_none()
            && self.protection_at(pos).is_none();
        free.then_some((cell, under))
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
        let block = Block::Palette(id);
        let lasts = transformer.lasts.map(Duration::try_from_secs_f32);
        let back = lasts.and_then(|lasts| now.checked_add(lasts.ok()?));
        let mut changes = Vec::new();
        let mut laid = Vec::new();
        for pos in shape_cells(transformer.shape, anchor, act.yaw) {
            let Some((cell, under)) = self.convertible(pos) else {
                continue;
            };
            let [let_in, refused] = &transformer.kinds;
            let takes = (transformer.air || cell.is_solid())
                && (let_in.is_empty() || let_in.contains(&cell.kind))
                && !refused.contains(&cell.kind)
                && cell.data >> 29 & transformer.refused_flags == 0
                && (!transformer.supported
                    || block_kinds::supported(cell.kind, under.kind, pos.y - 1));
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
            if let Some(at) = back {
                self.reverts.push(Revert { at, pos, put, was });
            }
            changes.push(BlockChange { pos, block });
            laid.push((pos, put));
        }
        if let Some(back) = back {
            self.note_patch(act.holder, block, &laid, (back, now));
        }
        changes
    }

    /// Notes the cells `laid` of `block` that `holder`'s converter put at `now`, going back at
    /// `back`, in its patch when they hold a liquid that flows (module docs).
    fn note_patch(
        &mut self,
        holder: EntityId,
        block: Block,
        laid: &[(BlockPos, Cell)],
        (back, now): (Instant, Instant),
    ) {
        let Some(&(_, source)) = laid.first() else {
            return;
        };
        let Some(&(_, kind)) = FLOWS.iter().find(|(liquid, _)| *liquid == source.kind) else {
            return;
        };
        let laid = laid.iter().map(|(pos, _)| *pos);
        if let Some(flow) = self.flows.iter_mut().find(|flow| flow.holder == holder) {
            flow.sources.extend(laid);
            return;
        }
        let step = self.content().data.tuning().liquids.flow;
        let flowing = Cell {
            kind,
            data: 0,
            light: SOLID_LIGHT,
        };
        self.flows.push(Flow {
            holder,
            block,
            source,
            flowing,
            sources: laid.collect(),
            flowed: BTreeSet::new(),
            next: now + step,
            back,
        });
    }

    /// The patches' spreads due by `now` (module docs), those gone back forgotten: the cells they
    /// change.
    fn flow_due(&mut self, now: Instant) -> Vec<BlockChange> {
        self.flows.retain(|flow| flow.back > now);
        let mut changes = Vec::new();
        for index in 0..self.flows.len() {
            let (holder, next) = (self.flows[index].holder, self.flows[index].next);
            if next <= now && self.holds_on(holder, now) {
                changes.extend(self.spread(index, now));
            }
        }
        changes
    }

    /// The `index`th patch's spread at `now` (module docs): the cells it changes.
    fn spread(&mut self, index: usize, now: Instant) -> Vec<BlockChange> {
        let liquids = self.content().data.tuning().liquids;
        // A patch's sources that still hold its liquid.
        let held = |flow: &Flow| -> Vec<BlockPos> {
            let kind = |pos: &BlockPos| self.transient.get(*pos).map(|cell| cell.kind);
            let held = flow
                .sources
                .iter()
                .filter(|pos| kind(pos) == Some(flow.source.kind));
            held.copied().collect()
        };
        let sources: BTreeSet<BlockPos> = self.flows.iter().flat_map(held).collect();
        let mut flow = self.flows[index].clone();
        let from = held(&flow);
        flow.next = now + liquids.flow;
        let mut changes = Vec::new();
        // A flowing cell between two sources becomes one.
        let between: Vec<BlockPos> = (flow.flowed.iter())
            .filter(|pos| self.transient.get(**pos) == Some(flow.flowing))
            .filter(|pos| beside(**pos).iter().filter(|n| sources.contains(n)).count() >= 2)
            .copied()
            .collect();
        for pos in between {
            self.transient.set(pos, flow.source);
            let revert = self
                .reverts
                .iter_mut()
                .find(|r| r.pos == pos && r.put == flow.flowing);
            if let Some(revert) = revert {
                revert.put = flow.source;
            }
            flow.flowed.remove(&pos);
            flow.sources.insert(pos);
            changes.push(BlockChange {
                pos,
                block: flow.block,
            });
        }
        // Each source puts the flowing liquid in the air beside it.
        for pos in from.into_iter().flat_map(beside) {
            if flow.sources.len() + flow.flowed.len() >= liquids.flow_most {
                break;
            }
            let open = self.convertible(pos).filter(|(cell, under)| {
                !cell.is_solid() && block_kinds::supported(cell.kind, under.kind, pos.y - 1)
            });
            if open.is_none() {
                continue;
            }
            let (was, put) = (self.transient.get(pos), flow.flowing);
            self.transient.set(pos, put);
            self.reverts.push(Revert {
                at: flow.back,
                pos,
                put,
                was,
            });
            flow.flowed.insert(pos);
            changes.push(BlockChange {
                pos,
                block: flow.block,
            });
        }
        self.flows[index] = flow;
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

//! What a block converter in its `TransformerPrefab` mode does to the world's cells
//! (`libretrv_content::tables::converter`). Each act the effects queued ([`crate::effects`])
//! puts its block in each cell its shape meets about its holder (`cells::overlaps`) that its
//! `Supported` filter takes, when it holds one ([`block_kinds::supported`]), its kinds let in (FACT
//! `FUN_140624200`) and whose stored flags hold none its `Flags` refuses, while its holder lives
//! (ours), turned to its caster's facing (FACT, exe 103-457 `FUN_1406279d0`, `FUN_1408f9540`;
//! INFERRED that the caster is its holder), in a world type it allows ([`world_type`]). The cells
//! go in the world's transient layer, never saved, and with `lasts` go back unless they changed
//! (FACT: a change of kind cancels it, `FUN_1409268a0`); a cell an edit, a cornerstone, an object
//! or a protected area holds is not taken (ours).
//!
//! A liquid's cells wake the one liquid flow ([`crate::flow`]) as their holder's patch, by its row
//! of data/liquids.yaml (OBSERVED, 103-463 capture: an isolated Hydrakken pool's 12 cells
//! grew to 26 in 1.5 s; two pools side by side to about 48 over 5 s; flowing acid's bits 27 to 31
//! zero), and the cells the patch flowed go back with its first cells that do (OBSERVED: every cell
//! of a patch, the flowed ones too, 155, in one batch 12 s and a tick on).

use std::collections::HashSet;
use std::time::{Duration, Instant};

use libretrv_content::kiwi::Cell;
use libretrv_content::tables::BlockTransformer;
use libretrv_store::WorldKind;
use tracing::debug;

use crate::ability_entities::cells::{shape_cells, turned};
use crate::block::Block;
use crate::block_kinds;
use crate::columns::SOLID_LIGHT;
use crate::events::{BlockChange, EntityId, Outgoing, SessionId};
use crate::flow::Origin;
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

/// A converted cell that goes back (module docs): when, its holder, where, the cell put there and
/// the transient one it replaced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Revert {
    at: Instant,
    holder: EntityId,
    pos: BlockPos,
    put: Cell,
    was: Option<Cell>,
}

/// A minigame world's type in the exe's table ([`world_type`]).
pub(crate) const MINIGAME_WORLD_TYPE: i64 = 14;

/// The world type of `kind`'s worlds in the exe's table (FACT, `0x1413455C0`: 10 Hub, 11 Home,
/// 12 Adventure, 15 Storage): a run, the tower's lobby and the Sky Realm are served as adventure
/// worlds (`WORLD_DATA` mode 12, OBSERVED the Sky Realm's); a club's world is Home, the type the files' club rules name (FACT:
/// fishing refuses it, `$FishFail_InClubWorld`), and a vault club's Storage; a
/// cornerstone world is a player's own (INFERRED; never an instance); a minigame's world is
/// Minigame, 14 (OBSERVED its `WORLD_DATA` mode); the geode hub is a Hub (OBSERVED, its
/// `WORLD_TRANSFER` f4 10); the tutorial world is Tutorial, 0 (FACT, the same table; OBSERVED its
/// `WORLD_DATA` mode 0). So a piñata, of "Hub and Club worlds" and Home in its 0x1DE, may be
/// thrown in a club's world.
pub(crate) fn world_type(kind: WorldKind) -> i64 {
    match kind {
        WorldKind::Hub | WorldKind::GeodeHub => 10,
        WorldKind::Cornerstone | WorldKind::Club => 11,
        WorldKind::Adventure | WorldKind::Run | WorldKind::TowerLobby | WorldKind::SkyRealm => 12,
        WorldKind::Minigame => MINIGAME_WORLD_TYPE,
        WorldKind::VaultClub => 15,
        WorldKind::Tutorial => 0,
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
        let back = self.revert_due(now);
        let mut events = self.tell_changes(back, None);
        let mut laid = false;
        for act in std::mem::take(&mut self.sim.converting) {
            if self.holds_on(act.holder, now) {
                let put = self.convert(&act, now);
                laid |= !put.is_empty();
                events.extend(self.tell_patch(put, act.holder));
            }
        }
        if laid {
            let present: Vec<SessionId> = self.sim.players.keys().copied().collect();
            for session in present {
                events.extend(self.follow_touches(session, now));
            }
        }
        events
    }

    /// Whether the converter's holder `holder` lives at `now` and its end has not come (module
    /// docs).
    fn holds_on(&self, holder: EntityId, now: Instant) -> bool {
        self.sim.live(holder) && self.sim.ents.end(holder).is_none_or(|end| end > now)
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
                let holder = act.holder;
                self.reverts.push(Revert {
                    at,
                    holder,
                    pos,
                    put,
                    was,
                });
            }
            changes.push(BlockChange { pos, block });
        }
        if let Some(first) = changes.first() {
            let (holder, cells) = (act.holder, changes.len());
            debug!(?holder, block = %transformer.block, cells, at = ?first.pos, "a converter put its cells");
        }
        changes
    }

    /// The holder whose converted cell `pos` shows, while it shows it and goes back: the patch a
    /// flow fed by that cell belongs to ([`crate::flow`]).
    pub(crate) fn patch_at(&self, pos: BlockPos) -> Option<EntityId> {
        let shown = self.transient.get(pos)?;
        (self.reverts.iter().rev())
            .find(|revert| revert.pos == pos && revert.put == shown)
            .map(|revert| revert.holder)
    }

    /// The converted cells due by `now` go back where they still hold what was put, and the cells
    /// their holders' patches flowed with them (module docs): those a player is shown.
    fn revert_due(&mut self, now: Instant) -> Vec<BlockChange> {
        let due: Vec<Revert> = self.reverts.extract_if(.., |r| r.at <= now).collect();
        let mut holders = Vec::new();
        let mut back = Vec::new();
        for Revert {
            holder,
            pos,
            put,
            was,
            ..
        } in due
        {
            if !holders.contains(&holder) {
                holders.push(holder);
            }
            if self.transient.get(pos) != Some(put) {
                continue;
            }
            match was {
                Some(cell) => self.transient.set(pos, cell),
                None => self.transient.remove(pos),
            }
            back.push(pos);
        }
        for holder in holders {
            back.extend(self.flow.drop_origin(Origin::Patch(holder)));
        }
        let mut seen = HashSet::new();
        back.retain(|&pos| seen.insert(pos) && self.is_generated(pos));
        back.into_iter()
            .map(|pos| BlockChange {
                pos,
                block: self.block_at(pos),
            })
            .collect()
    }
}

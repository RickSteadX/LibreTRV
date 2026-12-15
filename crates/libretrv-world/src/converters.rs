//! What a block converter in its `TransformerPrefab` or `Transformer` mode does to the world's
//! cells (`libretrv_content::tables::converter`). Each act the effects queued ([`crate::effects`])
//! puts its block in each cell its shape meets about its holder (`cells::overlaps`) that its
//! `Supported` filter takes, when it holds one ([`block_kinds::supported`]), its kinds let in (FACT
//! `FUN_140624200`) and whose stored flags hold none its `Flags` refuses, while its holder lives
//! (ours), turned to its caster's facing (FACT, exe 103-457 `FUN_1406279d0`, `FUN_1408f9540`;
//! INFERRED that the caster is its holder), in a world type it allows ([`world_type`]). The cells
//! go in the world's transient layer, never saved, and with `lasts` go back unless they changed
//! (FACT: a change of kind cancels it, `FUN_1409268a0`); a cell an edit, a cornerstone, an object
//! or a protected area holds is not taken (ours). A `Transformer`'s cell keeps its quarter turn,
//! and one that spares its holder skips the cells the holder's box meets, a player's box at its
//! size (ours for any other holder).
//!
//! A converter of the chosen block (`transformerprefabequipped`, the Bovine Buildmaster's and the
//! Seed Sower's) lays the block its holder's player chose in build mode on the cells of its
//! `groundpath`: across the way its player moves, a row 1.5 blocks behind it, in each column the
//! air cell over a ground of the kinds its filter lets in (INFERRED that it lays over the ground,
//! not in it: the sower's seeds, of kind 62, and the Buildmaster's "trail of the blocks", FACT its
//! text), none while it stands (FACT `FUN_140628870`, under 0.1 blocks² a second²). Each cell is
//! its player's own placing from the build bag (`crate::Registry::lay_chosen`): the world's edit,
//! the block's own value under the converter's turn and flags (as the building tool keeps it),
//! refused where it may not build or where its item's placement rules refuse it
//! ([`crate::placement_rules`]), a seed planted as a seed is, the bag spent, its player told too.
//!
//! A liquid's cells wake the one liquid flow ([`crate::flow`]) as their holder's patch, by its row
//! of data/liquids.yaml (OBSERVED, 103-463 capture: an isolated Hydrakken pool's 12 cells
//! grew to 26 in 1.5 s; two pools side by side to about 48 over 5 s; flowing acid's bits 27 to 31
//! zero), and the cells the patch flowed go back with its first cells that do (OBSERVED: every cell
//! of a patch, the flowed ones too, 155, in one batch 12 s and a tick on).

use std::collections::HashSet;
use std::time::{Duration, Instant};

use libretrv_content::kiwi::Cell;
use libretrv_content::tables::{BlockTransformer, Cells, PutBlock};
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
use crate::inventory::ContainerKind;
use crate::motion::{PLAYER_BOUNDS, body_box};
use crate::worldgen::MATERIAL_BITS;

/// An act the effects queued (module docs): the converter's, its holder and where it stood and
/// faced.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Conversion {
    pub(crate) transformer: BlockTransformer,
    pub(crate) holder: EntityId,
    pub(crate) at: [f32; 3],
    pub(crate) yaw: f32,
}

/// A cell a converter of the chosen block lays (module docs): its holder's player, where, and the
/// turn and flags its cell gets over the chosen block's own (wire bits 27 to 31).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Laying {
    pub(crate) session: SessionId,
    pub(crate) pos: BlockPos,
    pub(crate) bits: u32,
}

/// What an act puts in each cell it takes: a block of its kind, or its player's chosen block,
/// which its player places (module docs).
#[derive(Clone, Copy)]
enum Put {
    Block(Block, u16),
    Chosen(SessionId),
}

/// A converted cell that goes back (module docs): when, its holder, where, the cell put there, the
/// transient one it replaced and the cell shown before it, which it shows again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Revert {
    at: Instant,
    holder: EntityId,
    pos: BlockPos,
    put: Cell,
    was: Option<Cell>,
    shown: Cell,
}

/// A minigame world's type in the exe's table ([`world_type`]).
pub(crate) const MINIGAME_WORLD_TYPE: i64 = 14;

/// The world type of a delve's world (FACT, the exe's world types).
const DELVE_WORLD_TYPE: i64 = 17;

/// The world type of `kind`'s worlds in the exe's table (FACT, `0x1413455C0`: 10 Hub, 11 Home,
/// 12 Adventure, 15 Storage): a run, the tower's lobby and the Sky Realm are served as adventure
/// worlds (`WORLD_DATA` mode 12, OBSERVED the Sky Realm's); a club's world is Home, the type the files' club rules name (FACT:
/// fishing refuses it, `$FishFail_InClubWorld`), and a vault club's Storage; a
/// cornerstone world is a player's own (INFERRED; never an instance); a minigame's world is
/// Minigame, 14 (OBSERVED its `WORLD_DATA` mode); the geode hub is a Hub (OBSERVED, its
/// `WORLD_TRANSFER` f4 10); the tutorial world is Tutorial, 0 (FACT, the same table; OBSERVED its
/// `WORLD_DATA` mode 0). So a piñata, of "Hub and Club worlds" and Home in its 0x1DE, may be
/// thrown in a club's world. A delve's world is Delve, 17 (FACT, the same table; OBSERVED its
/// `WORLD_DATA` mode), a geode cave's Discovery, 16.
pub fn world_type(kind: WorldKind) -> i64 {
    match kind {
        WorldKind::Hub | WorldKind::GeodeHub => 10,
        WorldKind::Cornerstone | WorldKind::Club => 11,
        WorldKind::Adventure | WorldKind::Run | WorldKind::TowerLobby | WorldKind::SkyRealm => 12,
        WorldKind::Minigame => MINIGAME_WORLD_TYPE,
        WorldKind::VaultClub => 15,
        WorldKind::Tutorial => 0,
        WorldKind::Delve => DELVE_WORLD_TYPE,
        WorldKind::GeodeCave => crate::stats::DISCOVERY_WORLD_TYPE,
    }
}

/// The name of world type `world_type` in the exe's table (FACT, `0x1413455C0`), the world a
/// `requestWorld` objective names; `None` for a number the table lacks.
#[must_use]
pub const fn world_type_name(world_type: i64) -> Option<&'static str> {
    Some(match world_type {
        0 => "Tutorial",
        1 => "Tutorial2",
        10 => "Hub",
        11 => "Home",
        12 => "Adventure",
        13 => "Arena",
        14 => "PVP",
        15 => "Storage",
        16 => "Discovery",
        17 => "Delve",
        18 => "AdventureRestricted",
        20 => "Museum",
        100 => "Other",
        _ => return None,
    })
}

/// A cell's quarter turn, wire data bits 27 and 28.
const TURN_BITS: u32 = 3 << 27;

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
    /// the world's bounds, with no object, and, unless a player `places` it, of the world's
    /// generated terrain and in no protected area.
    fn convertible(&self, pos: BlockPos, places: bool) -> Option<(Cell, Cell)> {
        let (open, below) = (self.is_open(), BlockPos::new(pos.x, pos.y - 1, pos.z));
        let (cell, under) = (self.cell_at(pos, open)?, self.cell_at(below, open)?);
        let free = pos.is_in(&self.config().bounds)
            && self.object_at(pos).is_none()
            && (places || self.is_generated(pos) && self.protection_at(pos).is_none());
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
        let put = match &transformer.put {
            // The chosen block is its player's to place (`crate::Registry::lay_chosen`).
            PutBlock::Chosen { kinds } => match self.chosen_by(act.holder, kinds) {
                Some(session) => Put::Chosen(session),
                None => return Vec::new(),
            },
            other => match self.put_block(other) {
                Some((block, kind)) => Put::Block(block, kind),
                None => {
                    debug!(put = ?other, "a converter's block the catalog lacks; nothing put");
                    return Vec::new();
                }
            },
        };
        let (cells, air) = match &transformer.cells {
            &Cells::Shape { shape, offset, air } => {
                let offset = turned(offset, act.yaw);
                let anchor = [0, 1, 2].map(|axis| act.at[axis] + offset[axis]);
                (shape_cells(shape, anchor, act.yaw), air)
            }
            Cells::GroundPath {
                depth,
                width,
                ground,
            } => (self.ground_path(act.holder, *depth, *width, ground), true),
        };
        let [set, clear] = transformer.flags.map(|flags| (flags & 7) << 29);
        let factor = self.sim.size_factor(act.holder);
        let holder_box = body_box(act.at, PLAYER_BOUNDS.map(|side| side * factor));
        let spared = |pos: BlockPos| {
            let corner = pos.to_array().map(|at| at as f32);
            let (low, high) = holder_box;
            transformer.spare_holder
                && (0..3).all(|i| low[i] < corner[i] + 1.0 && corner[i] < high[i])
        };
        let lasts = transformer.lasts.map(Duration::try_from_secs_f32);
        let back = lasts.and_then(|lasts| now.checked_add(lasts.ok()?));
        // A cave's converters take their cells in (y, x, z) order, a cap the first of them
        // (OBSERVED gap-2-8; crate::geode::clouds::restores_listed). A capped one (the cave
        // pathpainter's, the Mysticism vent scroll's) does nothing elsewhere, as before G6.
        let listed = crate::geode::clouds::restores_listed(world);
        if transformer.cap.is_some() && !listed {
            return Vec::new();
        }
        let mut cells = cells;
        if listed {
            cells.sort_by_key(|pos| (pos.y, pos.x, pos.z));
        }
        let most = transformer.cap.map_or(usize::MAX, |cap| cap as usize);
        let mut taken = 0usize;
        let mut changes = Vec::new();
        for pos in cells {
            if taken >= most {
                break;
            }
            let Some((cell, under)) = self.convertible(pos, matches!(put, Put::Chosen(_))) else {
                continue;
            };
            let [let_in, refused] = &transformer.kinds;
            let takes = (air || cell.is_solid())
                && (let_in.is_empty() || let_in.contains(&cell.kind))
                && !refused.contains(&cell.kind)
                && cell.data >> 29 & transformer.refused_flags == 0
                && (!transformer.supported
                    || block_kinds::supported(cell.kind, under.kind, pos.y - 1));
            if !takes || spared(pos) {
                continue;
            }
            let turn = match transformer.put {
                PutBlock::Kind(_) => cell.data & TURN_BITS,
                _ => quarter(act.yaw) << 27,
            };
            let data = (((cell.data & 0xE000_0000) | set) & !clear) | turn;
            taken += 1;
            let (block, kind) = match put {
                Put::Block(block, kind) => (block, kind),
                Put::Chosen(session) => {
                    let bits = data & !MATERIAL_BITS;
                    self.laying.push(Laying { session, pos, bits });
                    continue;
                }
            };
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
                    shown: cell,
                });
            }
            changes.push(BlockChange { pos, block });
        }
        if let Some(first) = changes.first() {
            let (holder, cells) = (act.holder, changes.len());
            let put = &transformer.put;
            debug!(?holder, ?put, cells, at = ?first.pos, "a converter put its cells");
        }
        changes
    }

    /// The block a converter puts and its kind ([`PutBlock`]): a placeable's, or the block of a
    /// kind's cell of value 0; `None` for one the catalog lacks, or the chosen block, its player's
    /// to place.
    fn put_block(&self, put: &PutBlock) -> Option<(Block, u16)> {
        let blocks = &self.content().blocks;
        match put {
            PutBlock::Placeable(path) => {
                let id = blocks.item_block(path)?;
                let kind = u16::try_from(blocks.material(id)?.block_type).ok()?;
                Some((Block::Palette(id), kind))
            }
            PutBlock::Kind(kind) => Some((self.block_of(*kind, 0)?, *kind)),
            PutBlock::Chosen { .. } => None,
        }
    }

    /// The open cells of a `groundpath` (module docs): across the way `holder` moves, a row of
    /// `width` cells 1.5 blocks behind it, in each the first cell over a ground of `ground`'s
    /// kinds within `depth` under its feet; none while it stands (moves under 0.1 blocks² a
    /// second²).
    fn ground_path(
        &self,
        holder: EntityId,
        depth: u32,
        width: u32,
        ground: &[u16],
    ) -> Vec<BlockPos> {
        let open = self.is_open();
        let Some(player) = self
            .sim
            .players
            .values()
            .find(|player| player.entity == holder)
        else {
            return Vec::new();
        };
        let velocity @ [vx, vy, vz] = player.velocity;
        if vx * vx + vz * vz < 0.1 {
            return Vec::new();
        }
        let length = (vx * vx + vy * vy + vz * vz).sqrt();
        let at = player.position.to_array();
        let [x, y, z] = [0, 1, 2].map(|i| (at[i] - velocity[i] / length * 1.5).floor() as i32);
        // The row runs along x while it moves along z more than along x, else along z.
        let along_x = vx.abs() <= vz.abs();
        let half = (width / 2) as i32;
        let mut cells = Vec::new();
        for step in (0..width as i32).map(|step| step - half) {
            let (x, z) = if along_x {
                (x + step, z)
            } else {
                (x, z + step)
            };
            for down in 0..depth as i32 {
                let pos = BlockPos::new(x, y - down, z);
                let below = BlockPos::new(x, y - down - 1, z);
                let (Some(cell), Some(under)) =
                    (self.cell_at(pos, open), self.cell_at(below, open))
                else {
                    break;
                };
                if cell.kind == 0 && ground.contains(&under.kind) {
                    cells.push(pos);
                    break;
                }
            }
        }
        cells
    }

    /// The player that is `holder`, when the block it chose in build mode is of one of `kinds`,
    /// any when empty (as a `BlockType` lets in).
    fn chosen_by(&self, holder: EntityId, kinds: &[u16]) -> Option<SessionId> {
        let (&session, player) = (self.sim.players.iter()).find(|(_, p)| p.entity == holder)?;
        let bag = player.inventory.container(ContainerKind::Build)?;
        let item = &bag.get(player.chosen_block?)?.item.prefab;
        let blocks = &self.content().blocks;
        let kind = blocks.material(blocks.item_block(item)?)?.block_type;
        let lets_in = kinds.is_empty() || kinds.iter().any(|&k| i64::from(k) == kind);
        lets_in.then_some(session)
    }

    /// The holder whose converted cell `pos` shows, while it shows it and goes back: the patch a
    /// flow fed by that cell belongs to ([`crate::flow`]).
    pub(crate) fn patch_at(&self, pos: BlockPos) -> Option<EntityId> {
        let shown = self.transient.get(pos)?;
        (self.reverts.iter().rev())
            .find(|revert| revert.pos == pos && revert.put == shown)
            .map(|revert| revert.holder)
    }

    /// The restores to come in the column at `origin`, which its blob lists in a world type
    /// [`crate::geode::clouds::restores_listed`] names: each cell still holding what was put, the
    /// cell it shows again, at the cave's age when it goes back (ours for the world clock).
    pub(crate) fn scheduled_in(&self, origin: [i32; 2]) -> Vec<crate::columns::Scheduled> {
        let Some(cave) = self.geode.as_ref() else {
            return Vec::new();
        };
        if !crate::geode::clouds::restores_listed(world_type(self.kind())) {
            return Vec::new();
        }
        let inside = |pos: BlockPos| {
            (origin[0]..origin[0] + 16).contains(&pos.x)
                && (origin[1]..origin[1] + 16).contains(&pos.z)
        };
        (self.reverts.iter())
            .filter(|revert| {
                inside(revert.pos) && self.transient.get(revert.pos) == Some(revert.put)
            })
            .map(|revert| crate::columns::Scheduled {
                time: revert
                    .at
                    .saturating_duration_since(cave.created)
                    .as_secs_f64(),
                pos: revert.pos.to_array(),
                cell: revert.was.unwrap_or(revert.shown),
            })
            .collect()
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

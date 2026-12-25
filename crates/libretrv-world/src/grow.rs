//! The grass and dirt around the players: covered grass turns to dirt, bare dirt to grass, in
//! the worlds of natural ground (the hub, the adventure worlds and the Sky Realm).

use std::collections::BTreeMap;
use std::f32::consts::TAU;
use std::sync::LazyLock;
use std::time::Instant;

use libretrv_content::tables::PlacementMaterial;
use libretrv_store::{WorldId, WorldKind};

use crate::adventure::sky::AIR_CURRENT;
use crate::block::{Block, BlockCatalog};
use crate::block_kinds::{self, CellClass};
use crate::columns::{NO_ITEM_CELL_BIT, PROTECTED_CELL_BIT, column_origin};
use crate::events::{BlockChange, Outgoing};
use crate::geom::BlockPos;
use crate::guard;
use crate::instance::Instance;
use crate::worlds::Biome;

/// Grass's cell kind (the install's `placeable/block/natural/` grass items).
const GRASS: u16 = 2;

/// Dirt's cell kind (as [`GRASS`]).
const DIRT: u16 = 1;

/// Air's cell kind.
const AIR: u16 = 0;

/// The grass and dirt tick of one world: its dice and when it next runs.
#[derive(Debug, Clone)]
pub(crate) struct Turf {
    dice: u64,
    next: Option<Instant>,
}

impl Turf {
    /// The tick of the world `world`, whose dice it seeds.
    pub(crate) fn new(world: WorldId) -> Self {
        Self {
            dice: (world.0 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
            next: None,
        }
    }

    /// A number in `[0, 1)` (xorshift64).
    fn unit(&mut self) -> f32 {
        let mut x = self.dice;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.dice = x;
        (x >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// The land biomes' grass and dirt values, each row's grass surface over its dirt soil, in
/// [`Biome::ALL`]'s order, each pair once.
fn pairs() -> &'static [(u32, u32)] {
    static PAIRS: LazyLock<Vec<(u32, u32)>> = LazyLock::new(|| {
        let mut pairs = Vec::new();
        for biome in Biome::ALL {
            let ground = &biome.row().ground;
            let (surface, soil) = (ground.surface, ground.soil);
            let pair = (
                block_kinds::variant(surface.data),
                block_kinds::variant(soil.data),
            );
            if (surface.kind, soil.kind) == (GRASS, DIRT) && !pairs.contains(&pair) {
                pairs.push(pair);
            }
        }
        pairs
    });
    &PAIRS
}

/// What a cell of `kind` and `value` turns into: the other half of its pair, `None` for a cell
/// that is neither grass nor dirt of a pair.
fn turned(kind: u16, value: u32) -> Option<(u16, u32)> {
    pairs().iter().find_map(|&(grass, dirt)| match kind {
        GRASS if value == grass => Some((DIRT, dirt)),
        DIRT if value == dirt => Some((GRASS, grass)),
        _ => None,
    })
}

/// The block whose cell is exactly `kind` and `value`, `None` when the catalog has none.
fn natural(blocks: &BlockCatalog, (kind, value): (u16, u32)) -> Option<Block> {
    let material = PlacementMaterial {
        block_type: i64::from(kind),
        flags: 0,
        value: i64::from(value),
    };
    let found = blocks.nearest(material)?;
    (found.same_type && found.distance == 0.0).then_some(Block::Palette(found.id))
}

impl Instance {
    /// Whether the cell at `pos` may turn on `roll` by the classes its terrain keeps
    /// ([`CellClass`]): grass turns under a cell that stops a player, at the first rate, and
    /// dirt under air, at the second. Most draws end here, with no cell of the ground made; a
    /// column whose classes are not kept says nothing.
    fn may_turn(&self, pos: BlockPos, roll: f64, (to_dirt, to_grass): (f64, f64)) -> bool {
        let terrain = self.column_terrain();
        if !terrain.is_some_and(|terrain| terrain.has_classes(column_origin(pos.x, pos.z))) {
            return true;
        }
        let blocks = self.blocks();
        if blocks.class_at(pos) != CellClass::WalkSolid {
            return false;
        }
        match blocks.class_at(BlockPos::new(pos.x, pos.y + 1, pos.z)) {
            CellClass::WalkSolid | CellClass::PlayersOnly => roll < to_dirt,
            CellClass::Free => roll < to_grass,
            CellClass::BulletsOnly => false,
        }
    }

    /// The grass and dirt tick at `now`, when it is due: what turned, told to every
    /// player present.
    pub(crate) fn tick_turf(&mut self, now: Instant) -> Vec<Outgoing> {
        let tuning = self.content().data.tuning().turf;
        let most = tuning.to_dirt.max(tuning.to_grass);
        let ticks = matches!(
            self.kind(),
            WorldKind::Hub | WorldKind::Adventure | WorldKind::SkyRealm | WorldKind::Tutorial
        );
        if most <= 0.0 || !ticks {
            return Vec::new();
        }
        match self.turf.next {
            Some(next) if now < next => return Vec::new(),
            Some(_) => self.turf.next = Some(now + tuning.every),
            None => {
                self.turf.next = Some(now + tuning.every);
                return Vec::new();
            }
        }
        let feet: Vec<[f32; 3]> = (self.sim.players.values())
            .filter(|player| player.death.is_none())
            .map(|player| player.position.to_array())
            .collect();
        let height = tuning.height.max(0);
        // Whole columns are drawn, each cell of one with its own roll: a cell turns as often as if
        // the cells were drawn one by one, and the ground is worked out for far fewer columns.
        let area = std::f64::consts::PI * f64::from(tuning.reach).powi(2);
        let draws = area * most / 60.0 * tuning.every.as_secs_f64();
        let open = self.is_open();
        let mut turns: BTreeMap<BlockPos, Block> = BTreeMap::new();
        for [x, y, z] in feet {
            let whole = draws.floor();
            let n = whole as usize + usize::from(f64::from(self.turf.unit()) < draws - whole);
            let columns: Vec<[i32; 2]> = (0..n)
                .map(|_| {
                    let r = tuning.reach * self.turf.unit().sqrt();
                    let a = TAU * self.turf.unit();
                    [x + r * a.cos(), z + r * a.sin()].map(|v| v.floor() as i32)
                })
                .collect();
            let cells = columns.into_iter().flat_map(|[cx, cz]| {
                (-height..=height).map(move |dy| BlockPos::new(cx, y.floor() as i32 + dy, cz))
            });
            for pos in cells {
                let roll = f64::from(self.turf.unit()) * most;
                // Most draws are in the air or deep in the ground: the kept classes rule them out
                // first, then the column's layers.
                if !self.may_turn(pos, roll, (tuning.to_dirt, tuning.to_grass))
                    || self.blocks().lacks(pos, &[GRASS, DIRT])
                {
                    continue;
                }
                let Some(cell) = self.cell_at(pos, open) else {
                    continue;
                };
                if cell.data & (NO_ITEM_CELL_BIT | PROTECTED_CELL_BIT) != 0
                    || !matches!(cell.kind, GRASS | DIRT)
                {
                    continue;
                }
                // The cell above is read for grass and dirt alone: most draws meet neither.
                let above = BlockPos::new(pos.x, pos.y + 1, pos.z);
                let above = self.cell_at(above, open).map_or(AIR, |cell| cell.kind);
                let (due, rate) = match cell.kind {
                    GRASS => (
                        block_kinds::collides(above) && above != AIR_CURRENT,
                        tuning.to_dirt,
                    ),
                    _ => (above == AIR, tuning.to_grass),
                };
                let into = turned(cell.kind, block_kinds::variant(cell.data));
                let block = into.and_then(|into| natural(&self.content().blocks, into));
                if let (true, true, Some(block)) = (due, roll < rate, block) {
                    turns.insert(pos, block);
                }
            }
        }
        let mut changes = Vec::new();
        let mut were = Vec::new();
        for (pos, block) in turns {
            let Ok(permit) = guard::authorize_stamp(&self.rules(), pos) else {
                continue;
            };
            let was = self.block_at(pos);
            if self.write_block(&permit, block) {
                changes.push(BlockChange { pos, block });
                were.push(was);
            }
        }
        self.tell_replaced(changes, &were, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn biome_grass_pairs_with_dirt() {
        // The radiant grass and dirt (the install's items), and the highlands'.
        assert_eq!(turned(GRASS, 9), Some((DIRT, 8)));
        assert_eq!(turned(DIRT, 8), Some((GRASS, 9)));
        assert_eq!(turned(GRASS, 0), Some((DIRT, 0)));
        // What `Instance::may_turn` rests on.
        let classes = [GRASS, DIRT, AIR].map(CellClass::of);
        assert_eq!(
            classes,
            [CellClass::WalkSolid, CellClass::WalkSolid, CellClass::Free]
        );
        // Stone and an unpaired grass turn into nothing.
        assert_eq!(turned(3, 9), None);
        assert_eq!(turned(GRASS, 999), None);
        // Each grass and each dirt in one pair alone.
        let all = pairs();
        for (k, a) in all.iter().enumerate() {
            assert!(
                all[k + 1..].iter().all(|b| b.0 != a.0 && b.1 != a.1),
                "{all:?}"
            );
        }
    }
}

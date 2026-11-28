//! The grass and dirt around the players: covered grass turns to dirt, bare dirt to grass, in
//! the worlds of natural ground (the hub, the adventure worlds and the Sky Realm).
//!
//! OBSERVED, the Radiant Ruins capture (17 minutes, one player): 5,431 grass cells turned to dirt
//! and 117 dirt cells to grass, all of them within 33 blocks of the player (the farthest change)
//! and 18 below to 16 above it, sent as block changes of one or two cells (3,511 and 766 messages) and kept in the
//! columns sent later (587 of 587). The grass that turned lay under another solid cell (5,406 of
//! 5,431), a median 3 below the top; the dirt had air above it. Within 32 blocks of the player (a
//! radius) and 16 up or down, a covered grass cell turned at 0.087 a minute (5,345 over 61,514
//! cell-minutes) and a bare dirt cell at 0.13 a minute (110 over 850). An earlier capture's 223
//! grass-to-dirt changes in another world fit the same tick (INFERRED).
//!
//! trvd's tick (tuning.yaml's `turf`): every `every_ms`, around each living player, cells drawn
//! at random in the cylinder of radius `reach` and `height` up and down, as many as make each
//! cell's chance a tick its rate (`to_dirt`, `to_grass`, a minute). A grass cell under a cell
//! that stops a player ([`block_kinds::collides`], but an air current) turns to the grass block's
//! paired dirt, a dirt cell under air to its paired grass; the pairs go by block value, from the
//! land biomes' rows (data/biomes.yaml `worldgen`, each row's grass surface over its dirt soil),
//! the first row's pair where two rows share a block. Ours: dirt under the air of a cave turns to
//! grass as dirt under the sky does (the capture saw no cave). The changes are
//! the world's edits, kept like a player's, and every player present is told them in one block
//! change. Ours: a cell the generator marked (no item, protected; [`NO_ITEM_CELL_BIT`],
//! [`PROTECTED_CELL_BIT`]) stays, and so do the protected areas and every lot
//! ([`guard::authorize_stamp`]); the worlds whose ground players build (cornerstone and club
//! worlds) and the runs and the tower's lobby have no tick; two players near each other tick the
//! cells they share twice as often.

use std::collections::BTreeMap;
use std::f32::consts::TAU;
use std::sync::LazyLock;
use std::time::Instant;

use libretrv_content::tables::PlacementMaterial;
use libretrv_store::{WorldId, WorldKind};

use crate::adventure::sky::AIR_CURRENT;
use crate::block::{Block, BlockCatalog};
use crate::block_kinds;
use crate::columns::{NO_ITEM_CELL_BIT, PROTECTED_CELL_BIT};
use crate::events::{BlockChange, Outgoing};
use crate::geom::BlockPos;
use crate::guard;
use crate::instance::Instance;
use crate::worlds::Biome;

/// Grass's cell kind (FACT, the install's `placeable/block/natural/` grass items).
const GRASS: u16 = 2;

/// Dirt's cell kind (FACT, as [`GRASS`]).
const DIRT: u16 = 1;

/// Air's cell kind.
const AIR: u16 = 0;

/// The grass and dirt tick of one world (module docs): its dice and when it next runs.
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
    /// The grass and dirt tick at `now`, when it is due (module docs): what turned, told to every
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
        let volume =
            std::f64::consts::PI * f64::from(tuning.reach).powi(2) * f64::from(2 * height + 1);
        let draws = volume * most / 60.0 * tuning.every.as_secs_f64();
        let open = self.is_open();
        let mut turns: BTreeMap<BlockPos, Block> = BTreeMap::new();
        for [x, y, z] in feet {
            let whole = draws.floor();
            let n = whole as usize + usize::from(f64::from(self.turf.unit()) < draws - whole);
            for _ in 0..n {
                let (r, a) = (
                    tuning.reach * self.turf.unit().sqrt(),
                    TAU * self.turf.unit(),
                );
                let dy = (self.turf.unit() * (2 * height + 1) as f32) as i32 - height;
                let pos = BlockPos::new(
                    (x + r * a.cos()).floor() as i32,
                    y.floor() as i32 + dy,
                    (z + r * a.sin()).floor() as i32,
                );
                let roll = f64::from(self.turf.unit()) * most;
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
    fn the_land_biomes_pair_their_grass_with_their_dirt() {
        // The radiant grass and dirt (FACT, the install's items), and the highlands'.
        assert_eq!(turned(GRASS, 9), Some((DIRT, 8)));
        assert_eq!(turned(DIRT, 8), Some((GRASS, 9)));
        assert_eq!(turned(GRASS, 0), Some((DIRT, 0)));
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

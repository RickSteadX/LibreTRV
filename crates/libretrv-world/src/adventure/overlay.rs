//! World-gen liquids settled at load (design wg2 3.10, backlog CS5 G10): the ground's part.
//!
//! The official server runs its liquid flow over a map column's world-gen liquid once it loads
//! the column (OBSERVED, the aw capture: of its 248,641 liquid cell changes in 12 adventure
//! worlds, 233,436 came with no player's change or damage within 24 blocks in the two minutes
//! before, the median a world 4 to 28 s after their map column first arrived). Seas pour over
//! lower ground at zone borders and fill the dungeons sunk in them, dragon03's lava runs down
//! its grooves, Neon City's plasma off its channels; an air cell beside a sea turns flowing at
//! level 8, then still between two still sides, then covered (the commonest run, 12,144 of the
//! 40,159 cells of world 30). Neon's and dragon02's first copies already hold flowed cells
//! (their surveys), as a column the server loaded earlier had flowed into them.
//!
//! trvd settles the same way with one rule, [`crate::flow`]'s: the first time a world sends a
//! map column of generated ground, its flow runs from the column's loose liquid cells
//! (`Instance::settle_loaded`), at once within a budget, so the column goes out with its flows
//! in it (ours: the official's first copies of Giantlands show the air its flows fill later),
//! and at the ticks after. Neon's spills and dragon02's springs are that same flow from the
//! still cells their shapes put; no shape settles its own, and the shapes' overlay slot stays
//! empty. The flowed cells sit in the flow's layer, as a player's flow does, and a liquid cell
//! the ground holds is raised or covered, never lowered, so nothing drains a generated spill.
//!
//! This module names where a settle starts: the cells of the map column that hold a liquid of a
//! flow's row beside an open cell (air or a plant, as the flow lays its cells over them) to a
//! side or under it. They are noted as [`AdventureGround::column`] makes the column, from its
//! cells, so a column made on the ground pool's threads costs the world nothing more when it goes
//! out; a cell beside the column is read from its block column's profile (no decoration, dungeon
//! or cave there). A sea that pours into a column sent before it starts in the sea's column, when
//! that one goes out, and the cells it lays in the other are told as any flow's.

use std::sync::{Arc, LazyLock};

use libretrv_content::kiwi::{self, Cell};

use super::{AdventureGround, Profile};
use crate::columns::{AIR_CELL, COLUMN_EDGE, ColumnData};
use crate::flow::open_kind;

/// The map columns whose loose liquid cells the ground keeps a generation (ours): those made
/// ahead of the stream and not sent yet, a few hundred a world, a few thousand with many
/// players; a column missed is made again as it goes out.
pub(super) const LOOSE_MEMO: usize = 4_096;

/// The cells of a map column a settle starts from, by world `x`, `y`, `z`
/// ([`AdventureGround::loose_liquids`]).
pub(crate) type Loose = Arc<[[i32; 3]]>;

/// The four sides of a block column.
const SIDES: [[i32; 2]; 4] = [[1, 0], [-1, 0], [0, 1], [0, -1]];

impl AdventureGround {
    /// The cells of the map column at `origin` (a multiple of 16 on both axes) its world's
    /// liquid flow starts from as the world first sends it: its liquid cells beside an open cell
    /// to a side or under them (design wg2 3.10, backlog CS5 G10). Kept since its column was
    /// made, else the column is made again. None in the Sky Realm, whose water keeps to its own
    /// rule.
    #[must_use]
    pub fn loose_liquids(&self, origin: [i32; 2]) -> Arc<[[i32; 3]]> {
        if self.sky.is_some() {
            return Loose::default();
        }
        let key = (origin[0], origin[1]);
        if let Some(kept) = self.loose.get(&key) {
            return kept;
        }
        if self.column(origin).is_err() {
            self.loose.put(key, Loose::default());
        }
        self.loose.get(&key).unwrap_or_default()
    }

    /// Notes the loose liquid cells of `column`, the map column at `origin` as
    /// [`AdventureGround::column`] made it, whose cells reach up to `top` at most.
    pub(super) fn note_loose(&self, origin: [i32; 2], column: &ColumnData, top: i32) {
        let is = |cell: Cell| KINDS[usize::from(cell.kind)];
        // The chunks a liquid may lie in, read from the lowest to the highest.
        let wet: Vec<usize> = (0..kiwi::COLUMN_CHUNKS)
            .filter(|&k| column.chunk_any(k, |cell| is(cell) == Is::Wet))
            .collect();
        let (Some(&low), Some(&high)) = (wet.first(), wet.last()) else {
            self.loose.put((origin[0], origin[1]), Loose::default());
            return;
        };
        let read = column.map_chunks(low..high + 1, is);
        // The cell at column-local `x`, `z` and height `y`, at its index in the chunks read.
        let (edge, base) = (COLUMN_EDGE, (low * kiwi::CHUNK_EDGE) as i32);
        let at = |x: i32, y: i32, z: i32| {
            let index = ((y - base) * edge + z) * edge + x;
            match usize::try_from(index) {
                Ok(index) => read[index],
                // Under the chunks read, at 0 to 255: the conversions are exact.
                Err(_) => is((column.cell(x as usize, y as usize, z as usize)).unwrap_or(AIR_CELL)),
            }
        };
        // The profiles of the block columns beside the column, read as a liquid needs them.
        let mut beside: Vec<((i32, i32), Profile)> = Vec::new();
        let mut outside = |x: i32, y: i32, z: i32| -> Is {
            let profile = match beside.iter().find(|(at, _)| *at == (x, z)) {
                Some(&(_, profile)) => profile,
                None => {
                    let profile = self.profile_alone(x, z);
                    beside.push(((x, z), profile));
                    profile
                }
            };
            is(profile.cell(y))
        };
        let mut loose = Vec::new();
        for index in (0..read.len()).filter(|&index| read[index] == Is::Wet) {
            // At most 16 chunks of 4,096 cells: the conversion is exact.
            let index = index as i32;
            let (x, z, y) = (
                index % edge,
                index / edge % edge,
                base + index / (edge * edge),
            );
            if y < 1 || y > top {
                continue;
            }
            let open = at(x, y - 1, z) == Is::Open
                || SIDES.iter().any(|&[dx, dz]| {
                    let (nx, nz) = (x + dx, z + dz);
                    let side = if (0..edge).contains(&nx) && (0..edge).contains(&nz) {
                        at(nx, y, nz)
                    } else {
                        outside(origin[0] + nx, y, origin[1] + nz)
                    };
                    side == Is::Open
                });
            if open {
                loose.push([origin[0] + x, y, origin[1] + z]);
            }
        }
        self.loose.put((origin[0], origin[1]), Loose::from(loose));
    }
}

/// What a settle reads of a cell: a liquid of a flow's row, open (air or a plant, which a flow
/// lays its cells over), or neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Is {
    Wet,
    Open,
    Other,
}

/// What a settle reads of a cell of each kind, by kind: a map column's cells are many.
static KINDS: LazyLock<Vec<Is>> = LazyLock::new(|| {
    let liquids = crate::data::Data::builtin().liquids();
    let is = |kind| match kind {
        kind if liquids.wets(kind) => Is::Wet,
        kind if open_kind(kind) => Is::Open,
        _ => Is::Other,
    };
    (0..=u16::MAX).map(is).collect()
});

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use libretrv_store::{Store, WorldId};

    use super::super::shapes::{
        ComposeAt, DEFAULT_REACH, Layers, LiquidKind, SettleAt, Settled, Shape,
    };
    use super::*;
    use crate::columns::{ColumnSet, ColumnTerrain};
    use crate::geom::BlockPos;
    use crate::test_rig::{flat_hub, palette, registry};
    use crate::worlds::{Biome, ZoneLevel};
    use crate::{BlockCatalog, ClassCatalog, Registry, WorldContent, WorldFactory, WorldSpec};

    /// A made-up shape of flat ground at 100 in map columns, on every fourth row of them a sheet
    /// of still lava flush with its top, beside a pit two deep east of it, and four columns on one
    /// of plasma beside another, as Neon City's channels and dragon02's springs stand by lower
    /// ground.
    #[derive(Debug)]
    struct Pits;

    impl Pits {
        /// What the map column of block `(x, z)` holds: its height and its liquid sheet.
        fn plot(x: i32, z: i32) -> (i32, Option<LiquidKind>) {
            let (i, j) = (
                x.div_euclid(16).rem_euclid(8),
                z.div_euclid(16).rem_euclid(4),
            );
            match (i, j) {
                (0, 1) => (100, Some(LiquidKind::Lava)),
                (4, 1) => (100, Some(LiquidKind::Plasma)),
                (1 | 5, 1) => (98, None),
                _ => (100, None),
            }
        }
    }

    impl Shape for Pits {
        fn field(&self, x: i32, z: i32, _: f64) -> f64 {
            f64::from(Self::plot(x, z).0)
        }

        fn settle(&self, at: &SettleAt<'_>) -> Settled {
            let plain = Settled::plain(at.blended);
            match Self::plot(at.x, at.z).1 {
                Some(kind) if at.plateau >= 1.0 => Settled {
                    liquid: Some((plain.height, kind)),
                    ..plain
                },
                _ => plain,
            }
        }

        fn compose(&self, at: &mut ComposeAt<'_, '_>) -> Layers {
            let ground = &Biome::Highlands.row().ground;
            let mut layers = Layers::plain(ground.surface, ground.soil, 4, ground.stone);
            layers.top = (at.natural.wet.liquid).map(|(_, kind)| kind.cell(0));
            layers
        }

        fn reach(&self) -> f64 {
            DEFAULT_REACH
        }

        fn base(&self) -> f64 {
            100.0
        }

        fn version(&self) -> u32 {
            0
        }

        fn floods(&self) -> bool {
            false
        }

        fn shore(&self) -> Option<Cell> {
            None
        }

        fn tunnels(&self) -> f64 {
            0.0
        }
    }

    /// A world of [`Pits`] ground, and the origins of its first lava map column past the
    /// spawn's plateau.
    fn pits_world() -> (Registry, WorldId, [i32; 2]) {
        pits_world_with(None)
    }

    /// [`pits_world`] whose flow reads `liquids` for data/liquids.yaml where given.
    fn pits_world_with(liquids: Option<&str>) -> (Registry, WorldId, [i32; 2]) {
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let classes = ClassCatalog::from_classes(&[crate::test_rig::class("knight")]).unwrap();
        let mut content = WorldContent::new(blocks, classes);
        if let Some(text) = liquids {
            let data = crate::data::Data::clone(crate::data::Data::builtin());
            content.data = Arc::new(data.with_liquids(text).unwrap());
        }
        let content = Arc::new(content);
        let flat = flat_hub(&content.blocks);
        let blocks = content.blocks.clone();
        let factory = move |spec: &WorldSpec<'_>| {
            let mut setup = flat.setup(spec)?;
            if let Some(world) = spec.tier {
                let ground = AdventureGround::new(world, super::super::tests::template())?
                    .with_shapes(|_, _| Some(Arc::new(Pits) as Arc<dyn Shape>));
                let spawn = ground.spawn_column();
                let set = ColumnSet::adventure(ground, [crate::column_origin(spawn[0], spawn[1])])?;
                setup.generator = Box::new(ColumnTerrain::from_set(set, &blocks, spawn)?);
            }
            Ok(setup)
        };
        let mut registry = registry(content, factory);
        let mut store = Store::open_in_memory().unwrap();
        let world = registry
            .tier_world(&mut store, ZoneLevel::NOVICE, 0, 1)
            .unwrap();
        let ground = registry
            .instance_mut(world)
            .unwrap()
            .adventure_ground()
            .unwrap();
        let [sx, sz] = ground.spawn_column();
        let x = (sx + 64).div_euclid(128) * 128 + 128;
        let z = (sz + 64).div_euclid(64) * 64 + 80;
        (registry, world, [x, z])
    }

    /// Made-up still lava and plasma beside lower ground spill as their columns first go out
    /// (what the send's looks leave, the ticks finish): level 8 over the pit's edge, a fall into
    /// it, then a level less a block, the spills at rest: a flow woken over them changes nothing.
    #[test]
    fn still_lava_and_plasma_beside_lower_ground_spill_as_their_columns_go_out() {
        // The lava's and the plasma's map columns, past the spawn's plateau.
        let (mut registry, world, [x, z]) = pits_world();
        let instance = registry.instance_mut(world).unwrap();
        instance.settle_loaded(&[[x, z], [x + 64, z]]);
        instance.flow_to_rest(&[]);

        let mut spilled = Vec::new();
        for (pit, flowing) in [(x + 16, 69), (x + 80, 71)] {
            for pz in z..z + 16 {
                // Level 8 over the edge, falling (0x18) under it, then 7 down to 1 a block.
                let mut cells = vec![
                    (BlockPos::new(pit, 100, pz), 8),
                    (BlockPos::new(pit, 99, pz), 0x18),
                ];
                let run = (1..8).zip((1..8).rev());
                cells.extend(run.map(|(k, level)| (BlockPos::new(pit + k, 99, pz), level)));
                for (pos, data) in cells {
                    let cell = instance.cell_at(pos, false).unwrap();
                    assert_eq!((cell.kind, cell.data), (flowing, data), "{pos:?}");
                    spilled.push(pos);
                }
            }
        }
        assert_eq!(
            instance.flow_counts().layer,
            spilled.len(),
            "the spills' cells and none else"
        );
        assert_eq!(instance.flow_to_rest(&spilled), [], "at rest");
    }

    /// Lava columns sent once a send's load looks ran out settle at the next ticks, oldest
    /// first, while other flows hold the queue at its cap: a full queue drops none of their
    /// settles, which nothing would wake again.
    #[test]
    fn columns_sent_past_the_load_looks_settle_at_the_ticks_though_the_queue_is_full() {
        let (mut registry, world, [x, z]) = pits_world();
        let instance = registry.instance_mut(world).unwrap();
        // Lava sheets east of the sent ones, woken a cell at a time until the queue drops one.
        let sheets = (1..6).flat_map(|a| (0..5).map(move |b| [x + 128 * a, z + 64 * b]));
        let cells = sheets.flat_map(|[ox, oz]| {
            (0..256).map(move |i| BlockPos::new(ox + i / 16, 100, oz + i % 16))
        });
        for cell in cells {
            instance.wake_changes(&[cell], &[]);
            if instance.flow_counts().dropped > 0 {
                break;
            }
        }
        assert!(instance.flow_counts().dropped > 0, "the queue at its cap");

        let sent: Vec<[i32; 2]> = (0..9).map(|b| [x, z + 64 * b]).collect();
        instance.settle_loaded(&sent);
        let mut now = Instant::now();
        for _ in 0..20 {
            now += Duration::from_millis(50);
            instance.tick_liquids(now);
        }
        for [ox, oz] in sent {
            // Level 8 over each pit's edge.
            let edge = instance
                .cell_at(BlockPos::new(ox + 16, 100, oz), false)
                .unwrap();
            assert_eq!(
                (edge.kind, edge.data),
                (69, 8),
                "the column at ({ox}, {oz})"
            );
        }
    }

    /// The spills a world's columns settle as they first go out are its own, as its ground is:
    /// past the layer's `layer_most` they still spill whole, and the flow of a change after them
    /// still lays its cells.
    #[test]
    fn spills_settled_at_load_leave_the_layers_cap_to_the_flows_of_changes() {
        let text = include_str!("../../../../data/liquids.yaml");
        let small = text.replace("layer_most: 65536", "layer_most: 100");
        assert_ne!(small, text, "liquids.yaml's layer_most");
        let (mut registry, world, [x, z]) = pits_world_with(Some(&small));
        let instance = registry.instance_mut(world).unwrap();
        // The lava's and the plasma's spills: 9 cells a row of 16 each, past the cap of 100.
        instance.settle_loaded(&[[x, z], [x + 64, z]]);
        instance.flow_to_rest(&[]);
        assert_eq!(
            instance.flow_counts().layer,
            2 * 16 * 9,
            "both spills whole"
        );

        // A change at the east edge of another lava sheet, never sent: its flow over the pit's
        // edge.
        let edge = BlockPos::new(x + 16, 100, z + 64);
        instance.wake_changes(&[BlockPos::new(x + 15, 100, z + 64)], &[]);
        instance.flow_to_rest(&[]);
        let cell = instance.cell_at(edge, false).unwrap();
        assert_eq!((cell.kind, cell.data), (69, 8), "the change's flow");
    }
}

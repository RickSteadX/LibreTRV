//! The spawn shrines of an adventure world (docs/worldgen.md section 6, "The spawn shrines"):
//! the official server's outposts, one in each starting zone (INFERRED: every official adventure
//! world's 8 starting zones each name a `target_outpost_<word>` list, OBSERVED in 12 of 12 worlds
//! and 6 of 6 goldens, and s1 shows two whole shrines).
//!
//! - **The pads** are the dungeon archive's `shrine/<folder>/spawn_pad_01` blueprints, read in
//!   place as one-piece kits ([`ShrinePads::load`]), a zone's pad its outpost's by data/kits.yaml's
//!   `spawn_shrines` ([`SpawnShrines::pad_of`]); a starting zone of trvd's own recipes takes its
//!   tier's official outpost ([`crate::worlds::official::AdventureWorlds::outpost`]). The install
//!   ships none (FACT): like a lair, a shrine is the server's.
//! - **Where it stands**: the world spawn's shrine with its plug on the spawn's column, turned so
//!   that its plug faces the data's `turns` (OBSERVED: the Highlands pads, plug facing 0, turned
//!   180°; the tutorial's start village, plug facing 2, unturned, its anchors where the capture's
//!   objects stood; INFERRED the rule), its floor the spawn's plateau; each other starting hex's on
//!   its site (else its centre), turned by a draw (ours; OBSERVED, another world's second shrine
//!   turned a quarter), its floor and ramp as a land dungeon's
//!   (`AdventureGround::on_ground`), inside its hex's cell. A pad's plug stands one cell above
//!   its floor, as every kit's: its stone steps rise three cells over the ground and its walking
//!   floor is four over it (FACT, the pads' layers).
//! - **Its ground**: flat at its floor within its footprint and easing back around it, nothing
//!   growing there, as a dungeon's ([`crate::adventure::dungeons`]); its cells take the place of whatever
//!   they meet, every one protected and with the no-item bit but its ore, which stays breakable
//!   and gives its ore (`columns::stamp_marks`; OBSERVED, the tutorial's mining pits:
//!   their rock with both bits, their ore with neither), its colours made structure; an upward
//!   updraft source lifts its air current as the Sky Realm's do ([`crate::adventure::sky::lift`]).
//! - **Its objects**: every anchor that names a prefab ([`crate::dungeons::PlacedDungeon::objects`]), but those
//!   the data leaves out, each turned with the pad, where the official server's stand
//!   (`settled`): a station or a sign in its anchor's cell; an NPC creature risen out of the
//!   pad's blocks it is born in, else dropped onto the first under it.
//! - **What trvd serves of them** (trvd's world host): the adventure giver
//!   (`npc/outpost/<biome>_adventure`, an `AdventureSourceComponent` holder, FACT), the biome's
//!   workbench and the donation bench (crafting stations), the Loot Collector, the Rejuvenation
//!   Station, the personal chest, and the Outpost Merchant, the catastrophe pentapod and the armor
//!   forge as NPC stores, their catalogs data/merchants.yaml's. The Rally Blade, the how-to sign
//!   and the Qubesly stand as decoration: their interaction is cancelled.
//! - **The arrival**: the spawn's column tops out at the beam (kind 59, which stops no player),
//!   so a player arrives standing on it and falls some 24 blocks onto the floor
//!   ([`crate::ColumnTerrain`]'s spawn; OBSERVED, s1's first move at the shrine's centre about a
//!   block under its beam, falling; INFERRED that it began on the beam).
//! - **What a zone's dungeon list stands** is data/kits.yaml's `spawn_shrines.lists` row of it
//!   ([`crate::data::ListUse`]); every list a recipe names has one, or the recipe does not load.
//! - **Points of interest**: a biome zone whose list's row names `targets` stands those pads,
//!   each its count of times, in each of its hexes within the map's rings of the spawn
//!   (`MAP_RINGS`): the first on the hex's site as a starting hex's shrine other than the spawn's,
//!   the others at points drawn `AROUND` it, clear of those before (OBSERVED: the tutorial's
//!   peaceful zone, its `target_peaceful_tutorial_sebastian`, held Sebastian and his horse and
//!   mining pits with their carts in each of the three hexes of the village's ring the capture
//!   saw; the archive's `tutorial/peaceful_sebastian` and `tutorial/mining_pit`; the points ours).
//! - **Outposts**: the zones whose list's row names `outposts` stand that pad its count of times
//!   in the world, each on the site of a hex of its own within the map's rings, the hexes nearest
//!   the spawn first, a ring's in a drawn order, a hex where it does not fit passed over (OBSERVED:
//!   the tutorial's highlands zones, `lair_highlands_outpost_plugsocket`, held 3 outposts with the
//!   Highlands pad's objects, its Qubesly and adventure giver among them; the hexes ours).
//! - **Without the archive**, or a pad that does not read, the zone holds no shrine and the
//!   spawn stays on its plateau (ours).
//! - **An island world** (the Cursed Skylands; notes/sky/plan.md U9): each start's pad, its row's
//!   turn, its plug on the centre of the 128-square holding its hex's site (OBSERVED at (-4, 0),
//!   its record at (4, 0); INFERRED for the other four starts, notes/sky/gap-1-6.md section 3.8),
//!   its blueprint's origin (its lowest cell) one over the natural top there (ours, from one pad),
//!   none over the void; the ground over that top within its footprints carved
//!   (`super::sky::carve`; OBSERVED at (-4, 0): origin y 89 over a ground carved to 88).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use libretrv_content::dungeon::{Kit, KitError, KitLimits, load_poi};
use libretrv_content::kiwi::Cell;

use super::dungeons::{CLEAR_MARGIN, FLOOR_RAMP, FLOOR_RAMP_MOST, MAP_RINGS};
use super::shapes::Level;
use super::{AdventureGround, sky};
use crate::block_kinds;
use crate::columns::{FNV_START, NO_ITEM_CELL_BIT, PROTECTED_CELL_BIT, fnv, stamp_marks};
use crate::data::{ListUse, PadRecord, SpawnShrines};
use crate::dungeons::{
    DungeonCells, FilePieces, KitClass, Layout, PieceSource, Placed, PlacedDungeon, turn,
};
use crate::geom::BlockPos;
use crate::objects::ObjectSpec;
use crate::worldgen::mix;
use crate::worlds::ZoneRole;
use crate::worlds::official::{AdventureWorlds, KitList};
use crate::zones::{Hex, Placement};

/// The archive's spawn pads data/kits.yaml names, read as one-piece kits, with where their cells
/// come from and the data that chooses them.
pub struct ShrinePads {
    kits: BTreeMap<String, Arc<Kit>>,
    source: Arc<dyn PieceSource>,
    data: SpawnShrines,
}

impl std::fmt::Debug for ShrinePads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShrinePads")
            .field("pads", &self.kits.keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

impl ShrinePads {
    /// The pads `kits`, by their data path, their cells from `source`, chosen by `data`.
    #[must_use]
    pub fn new(
        kits: impl IntoIterator<Item = (String, Arc<Kit>)>,
        source: Arc<dyn PieceSource>,
        data: SpawnShrines,
    ) -> Self {
        Self {
            kits: kits.into_iter().collect(),
            source,
            data,
        }
    }

    /// Every pad `data` names, read in place from the archive's `poi` folder `root` within
    /// `limits` (one without a plug rooted at its origin, a UGC prop's), and those that did not
    /// read with why.
    #[must_use]
    pub fn load(
        root: &Path,
        data: &SpawnShrines,
        limits: &KitLimits,
    ) -> (Self, Vec<(String, KitError)>) {
        let (mut kits, mut failed) = (Vec::new(), Vec::new());
        for pad in data.named() {
            match load_poi(&root.join(format!("{pad}.blueprint")), limits) {
                Ok(kit) => kits.push((pad.to_owned(), Arc::new(kit))),
                Err(error) => failed.push((pad.to_owned(), error)),
            }
        }
        let source = Arc::new(FilePieces::new(*limits));
        (Self::new(kits, source, data.clone()), failed)
    }

    /// The pad of the data path `pad`, if it read.
    #[must_use]
    pub fn kit(&self, pad: &str) -> Option<&Arc<Kit>> {
        self.kits.get(pad)
    }

    /// How many pads read.
    #[must_use]
    pub fn len(&self) -> usize {
        self.kits.len()
    }

    /// Whether none did.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.kits.is_empty()
    }

    /// The data that chooses a zone's pad.
    #[must_use]
    pub fn data(&self) -> &SpawnShrines {
        &self.data
    }

    /// Where the pads' cells come from.
    #[must_use]
    pub fn source(&self) -> &Arc<dyn PieceSource> {
        &self.source
    }
}

/// A shrine standing in a starting hex.
#[derive(Debug, Clone)]
pub struct Shrine {
    /// Its hex.
    pub hex: Hex,
    /// Its pad's data path.
    pub pad: String,
    /// The pad placed: an outpost, its plug one cell above its floor.
    pub dungeon: Arc<PlacedDungeon>,
    /// The level its floor stands on ([`super::shapes::Shape::pad_level`]).
    pub(crate) level: Level,
    /// Its cells, protected.
    cells: Arc<DungeonCells>,
    /// How far its beam stands over its plug: its blueprint's highest kind-59 cell where its pad
    /// has a row of its own, else [`BEAM_RISE`].
    pub beam: i32,
    /// Where its map record stands.
    pub record: PadRecord,
}

impl Shrine {
    /// Where the world map shows it: its union box's centre for a pad whose row says so
    /// (data/kits.yaml `record: box_centre`), else its beam's cell over its plug (ours).
    #[must_use]
    pub fn record_spot(&self) -> [i32; 3] {
        if self.record == PadRecord::BoxCentre {
            return self.dungeon.box_centre();
        }
        let [x, y, z] = self.dungeon.origin;
        [x, y + self.beam, z]
    }
}

/// How far a pad's beam (`placeable/deco/tutorial_tower_beam`, kind 59) stands over its plug where
/// its blueprint holds none (FACT, the Highlands pad: local y 32 over the plug's 5).
pub const BEAM_RISE: i32 = 27;

/// The block kind of a pad's beam (FACT, `placeable/deco/tutorial_tower_beam`'s cell).
pub const BEAM_KIND: u16 = 59;

/// How far `kit`'s beam stands over its plug: its highest kind-59 cell's local y less its plug's
/// (FACT, the blueprints: the Highlands pad 32 − 5, the islands pad 30 − 5 = 25, OBSERVED the
/// Skylands' arrival at that beam, notes/sky/install.md section 6), [`BEAM_RISE`] without one.
pub(crate) fn beam_rise(kit: &Kit, source: &dyn PieceSource) -> i32 {
    let Some(shape) = kit.pieces.first().map(|piece| &piece.shape) else {
        return BEAM_RISE;
    };
    let cells = source.cells(shape).ok();
    let beams = cells.iter().flat_map(|cells| &cells.cells);
    let top = beams
        .filter(|cell| cell.kind == BEAM_KIND)
        .map(|cell| cell.pos[1])
        .max();
    top.map_or(BEAM_RISE, |top| top - shape.plug.pos[1])
}

/// The prefab folder of the creatures, whose brains run (FACT, the install's `prefabs/npc`).
const CREATURES: &str = "npc/";

/// A ground's shrines, their objects and a digest of what they are made of.
#[derive(Debug, Default)]
pub(super) struct Shrines {
    list: Vec<Shrine>,
    objects: Vec<ObjectSpec>,
    digest: u64,
    /// The pads its zones stand as outposts on the sea, as kits ([`KitList::Outposts`]): a gem
    /// world's dungeons place them in its hexes (`super::dungeons`).
    pub(super) outposts: Option<crate::dungeons::Kits>,
}

impl Shrines {
    /// The shrines whose footprints, `margin` around them included, meet the box of block
    /// columns from `low` to `high`.
    fn meeting(&self, low: [i32; 2], high: [i32; 2], margin: i32) -> impl Iterator<Item = &Shrine> {
        (self.list.iter()).filter(move |shrine| shrine.dungeon.meets(low, high, margin))
    }
}

/// A block column of the shrines: its cells (`None` a carve's air) and the block entities they
/// carry, by height.
pub(super) type ShrineColumn = (Vec<(i32, Option<Cell>)>, Vec<(i32, Vec<u8>)>);

/// How far from its hex's site a later point of interest of the hex stands, least and most, in
/// blocks (ours: the capture's mining pits stood some 20 to 50 blocks from Sebastian).
const AROUND: [i32; 2] = [20, 52];

/// The points drawn for a later point of interest before the hex holds no more of it (ours).
const AROUND_TRIES: u64 = 12;

/// A cell of a shrine: protected and with the no-item bit, but its ore (module docs).
fn protected(cell: Cell) -> Cell {
    Cell {
        data: cell.data | stamp_marks(cell.kind, NO_ITEM_CELL_BIT | PROTECTED_CELL_BIT),
        ..cell
    }
}

impl AdventureGround {
    /// The ground with a shrine of `pads` in each of its starting hexes (module docs); the Sky
    /// Realm's ground as it is.
    #[must_use]
    pub fn with_shrines(mut self, pads: &ShrinePads) -> Self {
        if self.sky.is_some() && !self.islands() {
            return self;
        }
        let tier_outpost = AdventureWorlds::builtin().outpost(self.world.tier);
        // What a zone's list stands: its world's file's row first (KitList::of).
        let uses = |list: &str| match self.list_of(list) {
            Some(KitList::Use(uses)) => Some(uses),
            _ => None,
        };
        let starts: Vec<(Hex, &str)> = (self.recipe.zones.iter())
            .filter(|zone| zone.role == ZoneRole::Start && zone.rule.placement == Placement::Fixed)
            .map(|zone| {
                let word = match uses(zone.dungeon_list) {
                    Some(ListUse::Spawn(word) | ListUse::Targets(word)) => Some(word),
                    _ => None,
                };
                let word = word.or_else(|| tier_outpost.map(str::to_owned));
                let pad = pads.data.pad_of(word.as_deref().unwrap_or_default());
                (Hex::new(zone.rule.a, zone.rule.b), pad)
            })
            .collect();
        // A biome zone's points of interest in each of its hexes near the spawn, and the hexes
        // near it whose list stands outposts, nearest first (module docs).
        let near: Vec<(Hex, ListUse)> = (1..=MAP_RINGS)
            .flat_map(|ring| self.spawn_hex.ring(ring))
            .filter_map(|hex| {
                let zone = self.layout.zone_of(hex)?;
                let zone = self.recipe.zones.get(zone)?;
                let uses = uses(zone.dungeon_list).filter(|_| zone.role != ZoneRole::Start)?;
                Some((hex, uses))
            })
            .collect();
        let targets = near.iter().flat_map(|(hex, uses)| {
            let hex = *hex;
            let word = match uses {
                ListUse::Targets(word) => word.as_str(),
                _ => "",
            };
            let each = pads.data.target_pads(word).iter();
            let each = each.flat_map(|target| (0..target.count).map(|_| target.pad.as_str()));
            each.map(move |pad| (hex, pad))
        });
        let placing: Vec<(Hex, &str)> = starts.into_iter().chain(targets).collect();
        let mut shrines = Shrines {
            digest: FNV_START,
            ..Shrines::default()
        };
        for (hex, pad) in placing {
            self.stand_pad(&mut shrines, pads, hex, pad);
        }
        for (word, count, hexes) in outpost_hexes(&near, self.spawn_hex, self.seed) {
            let pad = pads.data.pad_of(word);
            let mut stood = 0;
            for hex in hexes {
                if stood == count {
                    break;
                }
                stood += u32::from(self.stand_pad(&mut shrines, pads, hex, pad));
            }
            if stood < count && pads.kit(pad).is_some() {
                tracing::warn!(
                    pad,
                    stood,
                    count,
                    "a world stands fewer outposts than its zones name"
                );
            }
        }
        shrines.outposts = self.outpost_pads(pads);
        self.shrines = Arc::new(shrines);
        self.forget();
        self
    }

    /// The pads of `pads` that the lists of this world's zones stand as outposts on the sea
    /// ([`KitList::Outposts`]) or as trader ships ([`KitList::Ships`], the kits it names by a
    /// pad's path), and the props its file's `placement.props` or top layer's UGC rows stand for
    /// their layers, as kits
    /// placed by name ([`crate::dungeons::Kits::outposts`]); `None` where none is or none read.
    fn outpost_pads(&self, pads: &ShrinePads) -> Option<crate::dungeons::Kits> {
        let lists = (self.recipe.zones.iter()).flat_map(|zone| {
            let lists = zone.layers.iter().copied().chain([zone.dungeon_list]);
            lists.map(move |list| (zone, list))
        });
        let props = self.gem_rules().and_then(|rules| rules.props.as_ref());
        let mut kits = Vec::new();
        for (zone, list) in lists {
            let paths = match self.list_of(list) {
                Some(KitList::Outposts(word)) => vec![pads.data.pad_of(&word).to_owned()],
                Some(KitList::Ships(pool)) => pool.into_iter().map(|(name, _)| name).collect(),
                _ => match props.and_then(|props| props.layers.get(list)) {
                    Some(pool) => pool.keys().cloned().collect(),
                    None => match self.ugc_props_of(list) {
                        Some(props) => props.to_vec(),
                        None => continue,
                    },
                },
            };
            for path in paths {
                let Some(kit) = pads.kit(&path) else {
                    continue;
                };
                if !kits.iter().any(|(name, _, _)| *name == path) {
                    kits.push((path, Kit::clone(kit), zone.biome));
                }
            }
        }
        (!kits.is_empty()).then(|| crate::dungeons::Kits::outposts(kits, Arc::clone(&pads.source)))
    }

    /// Stands `pads`' pad `pad` in `hex` among `shrines` (module docs): the hex's first on its
    /// site, the others around it, clear of those before; whether it stood.
    fn stand_pad(&self, shrines: &mut Shrines, pads: &ShrinePads, hex: Hex, pad: &str) -> bool {
        let Some(kit) = pads.kit(pad) else {
            return false;
        };
        let before: Vec<&PlacedDungeon> = (shrines.list.iter())
            .filter(|shrine| shrine.hex == hex)
            .map(|shrine| shrine.dungeon.as_ref())
            .collect();
        let row = pads.data.pad_row(pad);
        let own_turn = row.and_then(|row| row.turn);
        let Some(dungeon) = self.shrine_at(hex, kit, (own_turn, pads.data.turns), &before) else {
            return false;
        };
        let record = row.map_or(PadRecord::Beam, |row| row.record);
        let dungeon = match record {
            PadRecord::BoxCentre => dungeon.with_box_record(),
            PadRecord::Beam => dungeon,
        };
        let dungeon = if self.fake_air() {
            dungeon.with_fake_air()
        } else {
            dungeon
        };
        let [x, _, z] = dungeon.origin;
        let level = if self.sky.is_some() {
            Level::Base
        } else {
            let natural = self.natural_at(x, z);
            (self.shape_of(natural.zone)).pad_level(&natural, dungeon.floor())
        };
        // Its map record marks the level, as a dungeon's does.
        let dungeon = if level == Level::Upper {
            dungeon.on_upper()
        } else {
            dungeon
        };
        let source = pads.source.as_ref();
        let Ok(cells) = dungeon.cells(source, true) else {
            tracing::warn!(
                pad,
                "a spawn pad's cells did not read; its zone holds no shrine"
            );
            return false;
        };
        let cells = protected_and_lifted(cells);
        let mut objects: Vec<ObjectSpec> = (dungeon.objects(source).unwrap_or_default())
            .into_iter()
            .filter(|o| !pads.data.leaves_out(&o.path))
            .collect();
        for n in 0..objects.len() {
            let held: Vec<BlockPos> = (objects.iter().enumerate())
                .filter(|&(m, _)| m != n)
                .map(|(_, other)| other.cell)
                .collect();
            objects[n] = settled(objects[n].clone(), &cells, &held);
        }
        shrines.objects.extend(objects);
        fnv(&mut shrines.digest, pad.as_bytes());
        for v in dungeon.origin.into_iter().chain([hex.q, hex.r]) {
            fnv(&mut shrines.digest, &v.to_le_bytes());
        }
        fnv(
            &mut shrines.digest,
            &cells_digest(&cells, &dungeon).to_le_bytes(),
        );
        shrines.list.push(Shrine {
            hex,
            pad: pad.to_owned(),
            dungeon: Arc::new(dungeon),
            level,
            cells: Arc::new(cells),
            // A pad with its own row reads its beam; the others keep the one rise (the tutorial
            // village's kind-59 cells are no beam).
            beam: if row.is_some_and(|row| row.own) {
                beam_rise(kit, source)
            } else {
                BEAM_RISE
            },
            record,
        });
        true
    }

    /// `kit` placed as the shrine of the starting hex `hex` (module docs), if it fits there: the
    /// hex's first (`before` empty) on its site, else its centre; a later one at a point drawn
    /// around the site, clear of `before`, the hex's shrines so far. Its quarter turns are its
    /// pad's own where its row gives them (`own_turn`), else the world spawn's plug faces
    /// `spawn_turns` and any other's are drawn.
    fn shrine_at(
        &self,
        hex: Hex,
        kit: &Arc<Kit>,
        (own_turn, spawn_turns): (Option<u8>, u8),
        before: &[&PlacedDungeon],
    ) -> Option<PlacedDungeon> {
        let shape = &kit.pieces.first()?.shape;
        let spawn = hex == self.spawn_hex;
        let nth = before.len() as u64;
        let draw = mix(self.seed ^ mix(0x5A_1E00 ^ mix(hex.q as u64 ^ mix(hex.r as u64 ^ nth))));
        // Two bits: the conversion is exact. The spawn's pad is turned so that its plug faces
        // `spawn_turns` (module docs).
        let turns = match own_turn {
            Some(turns) => turns & 3,
            None if spawn => spawn_turns.wrapping_sub(shape.plug.turns) & 3,
            None => (draw & 3) as u8,
        };
        let plug = turn(shape.plug.pos, turns);
        let layout = Layout {
            placed: vec![Placed {
                piece: 0,
                turns,
                offset: plug.map(|v| -v),
            }],
            queries: 0,
        };
        let at = |[x, z]: [i32; 2]| {
            PlacedDungeon::new(Arc::clone(kit), layout.clone(), [x, 0, z])
                .with_class(KitClass::Outpost)
        };
        if let Some(sky) = self.sky.as_ref() {
            // An island world's start pad on its land (module docs).
            let [x, z] = super::dungeons::gem::square_centre(self.layout.site(hex));
            let (top, _) = sky.land().natural_top(x, z)?;
            let lowest = shape.plug.pos[1] - shape.bounds.min[1];
            return Some(at([x, z]).with_floor(top + lowest));
        }
        if spawn && self.gem_rules().is_some() {
            // A gem world's start pad floats on its sea, its plug on the arrival's square's
            // centre (OBSERVED, notes/water/gap-2-10.md section 2: y 101 on 3 of 3 seeds).
            return Some(at(self.spawn_column()).on_sea(self.plateau()));
        }
        if spawn {
            let placed = at(self.spawn_column()).with_floor(self.plateau());
            return Some(placed.with_ramp(FLOOR_RAMP));
        }
        // Within a few hundred blocks of the origin: the conversions are exact.
        let site = self.layout.site(hex).map(|v| v.floor() as i32);
        let centre = hex.centre(self.layout.hex_size()).map(|v| v.floor() as i32);
        let around = |n| {
            let draw = mix(draw ^ mix(n));
            // A reach of at most 52 and a tenth of a degree: the conversions are exact.
            let reach = AROUND[0] + (draw % (AROUND[1] - AROUND[0] + 1) as u64) as i32;
            let angle = ((draw >> 16) % 3600) as f64 / 3600.0 * std::f64::consts::TAU;
            let [dx, dz] =
                [angle.cos(), angle.sin()].map(|v| (v * f64::from(reach)).round() as i32);
            [site[0] + dx, site[1] + dz]
        };
        let points: Vec<[i32; 2]> = if before.is_empty() {
            vec![site, centre]
        } else {
            (0..AROUND_TRIES).map(around).collect()
        };
        let clear = |placed: &PlacedDungeon| {
            let (low, high) = placed.extent();
            before
                .iter()
                .all(|other| !other.meets(low, high, CLEAR_MARGIN))
        };
        points.into_iter().find_map(|point| {
            let (placed, _) = self.on_ground(at(point))?;
            self.fits(hex, &placed).ok()?;
            clear(&placed).then_some(placed)
        })
    }

    /// Its shrines, in the order of the recipe's starting zones.
    #[must_use]
    pub fn shrines(&self) -> &[Shrine] {
        &self.shrines.list
    }

    /// The objects its shrines place: their NPCs and stations.
    #[must_use]
    pub fn shrine_objects(&self) -> &[ObjectSpec] {
        &self.shrines.objects
    }

    /// Whether a shrine's footprint, `margin` blocks around it included, covers the block column
    /// `(x, z)`.
    #[must_use]
    pub fn near_shrine(&self, x: i32, z: i32, margin: i32) -> bool {
        self.shrines
            .meeting([x, z], [x, z], margin)
            .next()
            .is_some()
    }

    /// Whether the box of block columns from `low` to `high` comes within [`CLEAR_MARGIN`] of a
    /// shrine.
    pub(super) fn meets_shrine(&self, low: [i32; 2], high: [i32; 2]) -> bool {
        self.shrines
            .meeting(low, high, CLEAR_MARGIN)
            .next()
            .is_some()
    }

    /// The shrines whose ramps reach the block column `(x, z)`, each as its reach, ramp, floor
    /// ([`super::dungeons::eased`]) and level.
    pub(super) fn shrine_floors(
        &self,
        x: i32,
        z: i32,
    ) -> impl Iterator<Item = (i32, i32, i32, Level)> {
        let reaching = self.shrines.meeting([x, z], [x, z], FLOOR_RAMP_MOST);
        reaching.map(move |shrine| {
            let dungeon = &shrine.dungeon;
            (
                dungeon.reach(x, z),
                dungeon.ramp(),
                dungeon.floor(),
                shrine.level,
            )
        })
    }

    /// A shrine's cell at `(x, y, z)`: `Some(Some)` a block, `Some(None)` a carve's air.
    pub(super) fn shrine_cell(&self, x: i32, y: i32, z: i32) -> Option<Option<Cell>> {
        let mut meeting = self.shrines.meeting([x, z], [x, z], 0);
        meeting.find_map(|shrine| shrine.cells.at(x, y, z))
    }

    /// The cell under the lowest of the shrine whose footprints cover the block column `(x, z)`,
    /// where one does: an island world's pad carves its ground to it (module docs).
    pub(super) fn shrine_floor(&self, x: i32, z: i32) -> Option<i32> {
        let mut meeting = self.shrines.meeting([x, z], [x, z], 0);
        meeting
            .next()
            .map(|shrine| shrine.dungeon.bounds().0[1] - 1)
    }

    /// The shrines' cells and block entities of the block column `(x, z)`, rising.
    pub(super) fn shrine_column(&self, x: i32, z: i32) -> ShrineColumn {
        let (mut cells, mut records) = (Vec::new(), Vec::new());
        for shrine in self.shrines.meeting([x, z], [x, z], 0) {
            cells.extend_from_slice(shrine.cells.column(x, z));
            records.extend_from_slice(shrine.cells.records(x, z));
        }
        (cells, records)
    }

    /// Whether any shrine stands.
    pub(super) fn has_shrines(&self) -> bool {
        !self.shrines.list.is_empty()
    }

    /// The shrines' part of the profile id: a digest of their pads, places and cells.
    pub(super) fn shrines_digest(&self) -> Option<u64> {
        self.has_shrines().then_some(self.shrines.digest)
    }
}

/// `cells` with every block protected (module docs) and each upward updraft source's air current
/// lifted over it in the air the shrine leaves ([`sky::lift`]).
fn protected_and_lifted(cells: DungeonCells) -> DungeonCells {
    cells.map_columns(|column| {
        let mut solid: Vec<(i32, Cell)> = (column.iter())
            .filter_map(|&(y, cell)| Some((y, protected(cell?))))
            .collect();
        let lifts = solid
            .iter()
            .any(|(_, cell)| cell.kind == sky::UPDRAFT_SOURCE);
        if lifts {
            sky::lift(&mut solid);
        }
        let carves = column.iter().filter(|(y, cell)| {
            cell.is_none() && solid.binary_search_by_key(y, |(at, _)| *at).is_err()
        });
        let mut out: Vec<(i32, Option<Cell>)> = carves.copied().collect();
        out.extend(solid.into_iter().map(|(y, cell)| (y, Some(cell))));
        out.sort_unstable_by_key(|(y, _)| *y);
        *column = out;
    })
}

/// Where `object` of a shrine whose cells are `cells` stands, as the official server's do, the
/// pad's other objects in `held` (a cell holds one object):
/// - a station or a sign in the cell it is born in
///   ([`libretrv_content::dungeon::PieceObject::pos`]), its anchor's;
/// - an NPC creature born there and settled: risen out of the blocks it is born in, else dropped
///   onto the first block under it, short of another object's cell.
///
/// OBSERVED (the new-account capture's spawns over its map columns): the tutorial village's 11
/// stations and signs, Sebastian and his two idle copies, and the three Highlands outposts' 33
/// stations, signs and NPCs at their anchors' heights (the how-to sign a cell over the floor), the
/// mining signs on their rocks' tops; the two village Qubesly born over their kind-76 anchors, in
/// the floor, standing on it, and the rooster on its own (a cell trvd leaves out, so here it drops
/// onto the floor); the Highlands' Qubesly on the steps over its own in one outpost and in them,
/// unsettled, in two. Sebastian's second, anchored over his first, dropped to his feet (here it
/// stays over him).
fn settled(object: ObjectSpec, cells: &DungeonCells, held: &[BlockPos]) -> ObjectSpec {
    if !object.path.starts_with(CREATURES) {
        return object;
    }
    let BlockPos { x, mut y, z } = object.cell;
    let blocked =
        |y: i32| (cells.at(x, y, z).flatten()).is_some_and(|cell| block_kinds::collides(cell.kind));
    let free = |y: i32| !blocked(y) && !held.contains(&BlockPos::new(x, y, z));
    if blocked(y) {
        while y < 255 && blocked(y) {
            y += 1;
        }
    } else if (0..y).any(blocked) {
        while free(y - 1) {
            y -= 1;
        }
    }
    ObjectSpec {
        cell: BlockPos::new(x, y, z),
        ..object
    }
}

/// The lists among `near` (the hexes near the spawn hex `spawn`, with their zones' lists) that
/// stand outposts: each one's pad word, count and hexes, nearest the spawn first, a ring's in an
/// order drawn from `seed` (ours).
fn outpost_hexes(near: &[(Hex, ListUse)], spawn: Hex, seed: u64) -> Vec<(&str, u32, Vec<Hex>)> {
    let mut lists: Vec<(&str, u32, Vec<Hex>)> = Vec::new();
    for (hex, uses) in near {
        let hex = *hex;
        let ListUse::Outposts { word, count } = uses else {
            continue;
        };
        match lists.iter_mut().find(|(of, _, _)| of == word) {
            Some((_, _, hexes)) => hexes.push(hex),
            None => lists.push((word, *count, vec![hex])),
        }
    }
    for (_, _, hexes) in &mut lists {
        let draw = |hex: &Hex| mix(seed ^ mix(0x0B_7905 ^ mix(hex.q as u64 ^ mix(hex.r as u64))));
        hexes.sort_by_cached_key(|hex| (hex.distance(spawn), draw(hex)));
    }
    lists
}

/// A digest of a shrine's cells, column by column in order.
fn cells_digest(cells: &DungeonCells, dungeon: &PlacedDungeon) -> u64 {
    let mut digest = FNV_START;
    let ([x0, z0], [x1, z1]) = dungeon.extent();
    for x in x0..=x1 {
        for z in z0..=z1 {
            for &(y, cell) in cells.column(x, z) {
                let (kind, data) = cell.map_or((0, 0), |cell| (cell.kind, cell.data));
                fnv(&mut digest, &y.to_le_bytes());
                fnv(&mut digest, &kind.to_le_bytes());
                fnv(&mut digest, &data.to_le_bytes());
            }
        }
    }
    digest
}

#[cfg(test)]
#[path = "shrines_tests.rs"]
mod tests;

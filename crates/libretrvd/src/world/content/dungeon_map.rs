//! The world map's dungeons: the world service component
//! `worldmapdungeon` (0x264) trvd builds for an adventure world from the dungeons its ground
//! places (`libretrv_world::AdventureGround::mapped_dungeons`).
//!
//! The form is the client's (FACT, docs/research/w2-zone-layout-and-map.md section 6): f0 a map
//! from a cell key `(r << 16) | (q & 0xFFFF)` to an object whose f0 holds the cell's dungeon
//! records, each its `KWorldMapDungeonType` (f0) and its block position (f1). trvd writes each
//! by its kit's class ([`map_type`]) where `PlacedDungeon::record_spot` says, f6 set where it
//! stands on its ground's upper level ([`MapRecord::upper`]), and leaves the other fields at their
//! defaults, as S1's records hold them (OBSERVED).

use std::sync::Arc;

use libretrv_entity::{Body, Delta, ObjectBuilder, Val};
use libretrv_world::AdventureGround;
use libretrv_world::dungeons::{KitClass, PlacedDungeon};
use libretrv_world::zones::Hex;

/// The component's wire id.
pub const DUNGEON_MAP: u64 = 0x264;

/// `KWorldMapDungeonType` of a large dungeon (FACT).
pub const DUNGEON_LARGE: i64 = 1;
/// `KWorldMapDungeonType` of a lair (FACT).
pub const DUNGEON_LAIR: i64 = 2;
/// `KWorldMapDungeonType` of a recipe lair (FACT, `Dungeon_RecipeLair`).
pub const DUNGEON_RECIPE: i64 = 3;
/// `KWorldMapDungeonType` of a crowd lair (FACT, `Dungeon_CrowdLair`).
pub const DUNGEON_CROWD: i64 = 5;
/// `KWorldMapDungeonType` of an outpost (FACT, `Dungeon_OutpostLair`).
pub const DUNGEON_OUTPOST: i64 = 6;
/// `KWorldMapDungeonType` of a five-star dungeon (FACT, `Dungeon_Master`; compass.swf `MEGA = 7`,
/// its icons `MegaDungeon`, `MegaDungeon_Up` and `MegaDungeon_Down`).
pub const DUNGEON_MASTER: i64 = 7;

/// The map type of a dungeon of `class` (FACT, the enum); a shrine of no known use shows as a
/// lair, and a trader ship or a prop, which the map never lists, would too (ours).
#[must_use]
pub fn map_type(class: KitClass) -> i64 {
    match class {
        KitClass::Large => DUNGEON_LARGE,
        KitClass::Lair | KitClass::Unused | KitClass::Ship | KitClass::Prop => DUNGEON_LAIR,
        KitClass::Recipe => DUNGEON_RECIPE,
        KitClass::Crowd => DUNGEON_CROWD,
        KitClass::Outpost => DUNGEON_OUTPOST,
        KitClass::FiveStar => DUNGEON_MASTER,
    }
}

/// A dungeon's record on the world map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapRecord {
    /// The hex it stands in.
    pub hex: Hex,
    /// Its class, which gives the record's type: [`KitClass::FiveStar`] for a five-star kit's,
    /// whatever its draw's.
    pub class: KitClass,
    /// Where the record stands.
    pub at: [i32; 3],
    /// The dungeon's origin, which its run and so its cleared mark go by.
    pub origin: [i32; 3],
    /// Whether it stands on its ground's upper level (`PlacedDungeon::upper`, the Sundered
    /// Uplands' plates): the record's f6, which picks the map's upper-level marker in a zone of
    /// two levels (FACT, `FUN_14052cf50`; OBSERVED, the aw capture: the 11 of the Uplands' 21
    /// records that set it stood over y 100, the other 10 under it).
    pub upper: bool,
    /// Whether its type is left out (f0), the client reading 1: a gem world's large dungeons'
    /// and dragon lairs', at their box's centre (OBSERVED, notes/sky/gap-1-1.md section 2: all 11
    /// Skylands records, f0 omitted; notes/water/plan.md D10).
    pub bare: bool,
}

impl MapRecord {
    /// The record of `dungeon`, standing in `hex`, at its record spot.
    #[must_use]
    pub fn of(hex: Hex, dungeon: &PlacedDungeon) -> Self {
        let five_star = dungeon.five_star();
        Self {
            hex,
            class: if five_star {
                KitClass::FiveStar
            } else {
                dungeon.class
            },
            at: dungeon.record_spot(),
            origin: dungeon.origin,
            upper: dungeon.upper(),
            bare: !five_star && dungeon.class == KitClass::Large && dungeon.box_record(),
        }
    }
}

/// [`map_records`] of `ground` and after them those of the dungeons `found` since the world's
/// load (`libretrv_world::Instance::found_dungeons`): every record the map holds now.
#[must_use]
pub fn map_records_found(
    ground: &AdventureGround,
    found: &[(Hex, Arc<PlacedDungeon>)],
) -> Vec<MapRecord> {
    let found = found
        .iter()
        .map(|(hex, dungeon)| MapRecord::of(*hex, dungeon));
    map_records(ground).into_iter().chain(found).collect()
}

/// The world map's records of `ground`: the Sky Realm's arrival first, as an outpost (OBSERVED,
/// its type-6 record), or the spawn shrines, outposts too (INFERRED: s1's map listed two type-6
/// records and s1 shows two shrines; each at its beam, ours; the Skylands' pads at their box's
/// centre, OBSERVED), then every mapped dungeon. The entry's body and every later update of it go
/// by this one list, so an update never drops an outpost. The Skylands stand on the sky's ground
/// with no arrival island.
#[must_use]
pub fn map_records(ground: &AdventureGround) -> Vec<MapRecord> {
    let realm = ground.recipe().realm;
    let sky = ground
        .sky()
        .filter(|_| realm == libretrv_world::worlds::Realm::Sky);
    let arrival = sky.map(|sky| MapRecord {
        hex: Hex::ORIGIN,
        class: KitClass::Outpost,
        at: sky.arrival_record(),
        origin: libretrv_world::adventure::sky::ARRIVAL_ORIGIN,
        upper: false,
        bare: false,
    });
    let shrines = ground.shrines().iter().map(|shrine| MapRecord {
        hex: shrine.hex,
        class: KitClass::Outpost,
        at: shrine.record_spot(),
        origin: shrine.dungeon.origin,
        upper: shrine.dungeon.upper(),
        bare: false,
    });
    arrival
        .into_iter()
        .chain(shrines)
        .chain((ground.mapped_dungeons().iter()).map(|(hex, dungeon)| MapRecord::of(*hex, dungeon)))
        .collect()
}

/// The map key of `hex` (FACT, `FUN_140952c30`).
#[must_use]
pub fn cell_key(hex: Hex) -> u64 {
    // The bits of the two halves, as the client packs them into an int.
    let key = (hex.r.cast_unsigned() << 16) | (hex.q.cast_unsigned() & 0xFFFF);
    u64::from(key)
}

/// The component's body: `dungeons`' records by cell, in the order given within a cell, the cells
/// in the order they first come.
///
/// # Panics
///
/// Never: every class and field is the schema's (the tests build it).
#[must_use]
pub fn dungeon_map_body(dungeons: &[MapRecord]) -> Vec<u8> {
    dungeon_map_body_with(dungeons, &[])
}

/// [`dungeon_map_body`] with the dungeons whose origins are `cleared` marked cleared: their
/// record's f2 true (INFERRED: S1's map took f2 true on the record of the lair the player
/// cleared, in an update of the service, OBSERVED; the map's legend has a "Cleared" marker,
/// OBSERVED on rig 2).
///
/// # Panics
///
/// Never: every class and field is the schema's (the tests build it).
#[must_use]
pub fn dungeon_map_body_with(dungeons: &[MapRecord], cleared: &[[i32; 3]]) -> Vec<u8> {
    let mut body = Body::new(DUNGEON_MAP).expect("in the schema");
    body.set(0, Val::Map(map_cells(dungeons, cleared)))
        .expect("the map");
    body.encode()
}

/// The change of the component that puts the cells of `hexes` again, each whole with its records
/// among `dungeons` ([`dungeon_map_body_with`]'s, `cleared` marked): an insert of each (op 1), the
/// map's count its size after it. OBSERVED, the official server's updates as its players walked:
/// a new cell an insert with its records, a record more in a cell a patch of its list (aw and
/// na: 759 records in inserts, 467 in patches); an insert of the whole cell leaves the client the same list
/// (ours).
///
/// # Panics
///
/// Never: every class and field is the schema's (the tests build it).
#[must_use]
pub fn dungeon_map_cells(dungeons: &[MapRecord], cleared: &[[i32; 3]], hexes: &[Hex]) -> Delta {
    let cells = map_cells(dungeons, cleared);
    let mut delta = Delta::new(DUNGEON_MAP).expect("in the schema");
    let keys: Vec<u64> = hexes.iter().map(|&hex| cell_key(hex)).collect();
    for (key, cell) in cells.iter().filter(|(key, _)| keys.contains(key)) {
        delta.insert_entry(0, *key, cell.clone()).expect("the cell");
    }
    let size = u64::try_from(cells.len()).unwrap_or(u64::MAX);
    delta.map_count(0, size).expect("the map's count");
    delta
}

/// The map's cells of `dungeons`, `cleared` marked: each cell's records in the order given, the
/// cells in the order they first come.
fn map_cells(dungeons: &[MapRecord], cleared: &[[i32; 3]]) -> Vec<(u64, Val)> {
    let mut cells: Vec<(u64, Vec<Val>)> = Vec::new();
    for dungeon in dungeons {
        let at = dungeon.at.iter().map(|&v| i64::from(v)).collect();
        let mut record = ObjectBuilder::new("class_1407cc0c0").expect("in the schema");
        if !dungeon.bare {
            record
                .set(0, Val::Int(map_type(dungeon.class)))
                .expect("the record's f0");
        }
        record.set(1, Val::Ints(at)).expect("the record's f1");
        if cleared.contains(&dungeon.origin) {
            record.set(2, Val::Bool(true)).expect("the record's f2");
        }
        if dungeon.upper {
            record.set(6, Val::Bool(true)).expect("the record's f6");
        }
        let key = cell_key(dungeon.hex);
        match cells.iter_mut().find(|(k, _)| *k == key) {
            Some((_, records)) => records.push(record.into_val()),
            None => cells.push((key, vec![record.into_val()])),
        }
    }
    cells
        .into_iter()
        .map(|(key, records)| {
            let mut cell = ObjectBuilder::new("class_1407cc4e0").expect("in the schema");
            cell.set(0, Val::List(records)).expect("the cell's records");
            (key, cell.into_val())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use libretrv_entity::ComponentView;

    fn records(cell: &Val) -> Vec<(i64, Vec<i64>)> {
        let Val::Obj(cell) = cell else {
            panic!("{cell:?}")
        };
        let Some(Val::List(records)) = cell.get(0, 0) else {
            panic!("{cell:?}")
        };
        records
            .iter()
            .map(|record| {
                let Val::Obj(record) = record else {
                    panic!("{record:?}")
                };
                let kind = match record.get(0, 0) {
                    Some(Val::Int(kind)) => *kind,
                    other => panic!("{other:?}"),
                };
                let at = match record.get(0, 1) {
                    Some(Val::Ints(at)) => at.clone(),
                    other => panic!("{other:?}"),
                };
                (kind, at)
            })
            .collect()
    }

    /// A record of `class` in `hex` at `at`, the dungeon's origin beside it.
    fn record(hex: Hex, class: KitClass, at: [i32; 3]) -> MapRecord {
        let origin = [at[0] + 1, at[1], at[2]];
        MapRecord {
            hex,
            class,
            at,
            origin,
            upper: false,
            bare: false,
        }
    }

    /// Each record's f6, in the first cell of `body`'s map.
    fn upper_flags(body: &[u8]) -> Vec<Option<Val>> {
        let view = ComponentView::parse(DUNGEON_MAP, body).unwrap();
        let Some(Val::Map(map)) = view.field(0) else {
            panic!("{:?}", view.field(0))
        };
        let Val::Obj(cell) = &map[0].1 else { panic!() };
        let Some(Val::List(records)) = cell.get(0, 0) else {
            panic!()
        };
        let flag = |record: &Val| match record {
            Val::Obj(record) => record.get(0, 6).cloned(),
            _ => None,
        };
        records.iter().map(flag).collect()
    }

    /// D10 test 5: a gem world's large dungeon's record leaves its type out (the client reads 1),
    /// a lair's keeps it.
    #[test]
    fn a_gem_worlds_large_record_leaves_its_type_out() {
        let large = MapRecord {
            bare: true,
            ..record(Hex::new(-3, -1), KitClass::Large, [-960, 107, -192])
        };
        let lair = record(Hex::new(-3, -1), KitClass::Lair, [-900, 90, -150]);
        let body = dungeon_map_body(&[large, lair]);
        let view = ComponentView::parse(DUNGEON_MAP, &body).unwrap();
        let Some(Val::Map(map)) = view.field(0) else {
            panic!("{:?}", view.field(0))
        };
        let Val::Obj(cell) = &map[0].1 else { panic!() };
        let Some(Val::List(records)) = cell.get(0, 0) else {
            panic!()
        };
        let types: Vec<Option<Val>> = (records.iter())
            .map(|record| match record {
                Val::Obj(record) => record.get(0, 0).cloned(),
                _ => None,
            })
            .collect();
        assert_eq!(types, [None, Some(Val::Int(DUNGEON_LAIR))]);
    }

    #[test]
    fn a_dungeon_on_the_upper_level_sets_its_records_f6() {
        let on_plate = MapRecord {
            upper: true,
            ..record(Hex::new(1, 0), KitClass::Lair, [10, 131, -5])
        };
        let body = dungeon_map_body(&[
            on_plate,
            record(Hex::new(1, 0), KitClass::Outpost, [30, 61, 5]),
        ]);
        assert_eq!(upper_flags(&body), [Some(Val::Bool(true)), None]);
    }

    #[test]
    fn the_map_holds_each_dungeon_under_its_cell() {
        assert_eq!(cell_key(Hex::new(3, 2)), 0x0002_0003);
        assert_eq!(cell_key(Hex::new(-1, -2)), 0xFFFE_FFFF);
        let body = dungeon_map_body(&[
            record(Hex::new(1, 0), KitClass::Lair, [10, 70, -5]),
            record(Hex::new(-2, 3), KitClass::Large, [-300, 90, 400]),
            record(Hex::new(1, 0), KitClass::Recipe, [30, 71, 5]),
            record(Hex::new(-2, 3), KitClass::FiveStar, [-260, 95, 380]),
        ]);
        let view = ComponentView::parse(DUNGEON_MAP, &body).unwrap();
        assert!(view.notes().is_empty(), "{:?}", view.notes());
        let Some(Val::Map(map)) = view.field(0) else {
            panic!("{:?}", view.field(0))
        };
        assert_eq!(map.len(), 2);
        assert_eq!(map[0].0, cell_key(Hex::new(1, 0)));
        assert_eq!(
            records(&map[0].1),
            [
                (DUNGEON_LAIR, vec![10, 70, -5]),
                (DUNGEON_RECIPE, vec![30, 71, 5])
            ]
        );
        assert_eq!(map[1].0, cell_key(Hex::new(-2, 3)));
        assert_eq!(
            records(&map[1].1),
            [
                (DUNGEON_LARGE, vec![-300, 90, 400]),
                (DUNGEON_MASTER, vec![-260, 95, 380])
            ]
        );
        // A cleared dungeon's record holds f2 true, by its origin; the others leave it out.
        let marked = dungeon_map_body_with(
            &[
                record(Hex::new(1, 0), KitClass::Lair, [10, 70, -5]),
                record(Hex::new(1, 0), KitClass::Large, [30, 71, 5]),
            ],
            &[[31, 71, 5], [10, 70, -5]],
        );
        let view = ComponentView::parse(DUNGEON_MAP, &marked).unwrap();
        let Some(Val::Map(map)) = view.field(0) else {
            panic!("{:?}", view.field(0))
        };
        let Val::Obj(cell) = &map[0].1 else { panic!() };
        let Some(Val::List(records)) = cell.get(0, 0) else {
            panic!()
        };
        let flags: Vec<Option<Val>> = records
            .iter()
            .map(|record| match record {
                Val::Obj(record) => record.get(0, 2).cloned(),
                _ => None,
            })
            .collect();
        assert_eq!(flags, [None, Some(Val::Bool(true))]);
        // No dungeon: an empty map, as the hub's.
        let empty = dungeon_map_body(&[]);
        let view = ComponentView::parse(DUNGEON_MAP, &empty).unwrap();
        assert_eq!(view.field(0), Some(Val::Map(Vec::new())));
    }
}

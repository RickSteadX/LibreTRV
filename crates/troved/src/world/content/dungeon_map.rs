//! The world map's dungeons (docs/worlds-plan.md step W11): the world service component
//! `worldmapdungeon` (0x264) troved builds for an adventure world from the dungeons its ground
//! places (`trove_world::AdventureGround::mapped_dungeons`).
//!
//! The form is the client's (FACT, docs/research/w2-zone-layout-and-map.md section 6): f0 a map
//! from a cell key `(r << 16) | (q & 0xFFFF)` to an object whose f0 holds the cell's dungeon
//! records, each its `KWorldMapDungeonType` (f0) and its block position (f1). troved writes a
//! lair as `Dungeon_Lair` (2) and a dungeon as `Dungeon_Large` (1), at the root's plug, and leaves
//! the other fields at their defaults, as S1's records hold them (OBSERVED).

use trove_content::dungeon::KitKind;
use trove_entity::{Body, ObjectBuilder, Val};
use trove_world::zones::Hex;

/// The component's wire id.
pub const DUNGEON_MAP: u64 = 0x264;

/// `KWorldMapDungeonType` of a large dungeon (FACT).
pub const DUNGEON_LARGE: i64 = 1;
/// `KWorldMapDungeonType` of a lair (FACT).
pub const DUNGEON_LAIR: i64 = 2;

/// The map type of a kit's dungeons.
#[must_use]
pub fn map_type(kind: KitKind) -> i64 {
    match kind {
        KitKind::Lair => DUNGEON_LAIR,
        KitKind::Dungeon => DUNGEON_LARGE,
    }
}

/// The map key of `hex` (FACT, `FUN_140952c30`).
#[must_use]
pub fn cell_key(hex: Hex) -> u64 {
    // The bits of the two halves, as the client packs them into an int.
    let key = (hex.r.cast_unsigned() << 16) | (hex.q.cast_unsigned() & 0xFFFF);
    u64::from(key)
}

/// The component's body: `dungeons` (each its hex, its kind and its position) by cell, in the
/// order given within a cell, the cells in the order they first come.
///
/// # Panics
///
/// Never: every class and field is the schema's (the tests build it).
#[must_use]
pub fn dungeon_map_body(dungeons: &[(Hex, KitKind, [i32; 3])]) -> Vec<u8> {
    dungeon_map_body_with(dungeons, &[])
}

/// [`dungeon_map_body`] with the dungeons at `cleared` marked cleared: their record's f2 true
/// (INFERRED: S1's map took f2 true on the record of the lair the player cleared, in an update of
/// the service, OBSERVED; the map's legend has a "Cleared" marker, OBSERVED on rig 2).
///
/// # Panics
///
/// Never: every class and field is the schema's (the tests build it).
#[must_use]
pub fn dungeon_map_body_with(
    dungeons: &[(Hex, KitKind, [i32; 3])],
    cleared: &[[i32; 3]],
) -> Vec<u8> {
    let mut cells: Vec<(u64, Vec<Val>)> = Vec::new();
    for &(hex, kind, at) in dungeons {
        let mut record = ObjectBuilder::new("class_1407cc0c0").expect("in the schema");
        record
            .set(0, Val::Int(map_type(kind)))
            .and_then(|r| r.set(1, Val::Ints(at.iter().map(|&v| i64::from(v)).collect())))
            .expect("the record's fields");
        if cleared.contains(&at) {
            record.set(2, Val::Bool(true)).expect("the record's f2");
        }
        let key = cell_key(hex);
        match cells.iter_mut().find(|(k, _)| *k == key) {
            Some((_, records)) => records.push(record.into_val()),
            None => cells.push((key, vec![record.into_val()])),
        }
    }
    let entries = cells
        .into_iter()
        .map(|(key, records)| {
            let mut cell = ObjectBuilder::new("class_1407cc4e0").expect("in the schema");
            cell.set(0, Val::List(records)).expect("the cell's records");
            (key, cell.into_val())
        })
        .collect();
    let mut body = Body::new(DUNGEON_MAP).expect("in the schema");
    body.set(0, Val::Map(entries)).expect("the map");
    body.encode()
}

#[cfg(test)]
mod tests {
    use super::*;
    use trove_entity::ComponentView;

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

    #[test]
    fn the_map_holds_each_dungeon_under_its_cell() {
        assert_eq!(cell_key(Hex::new(3, 2)), 0x0002_0003);
        assert_eq!(cell_key(Hex::new(-1, -2)), 0xFFFE_FFFF);
        let body = dungeon_map_body(&[
            (Hex::new(1, 0), KitKind::Lair, [10, 70, -5]),
            (Hex::new(-2, 3), KitKind::Dungeon, [-300, 90, 400]),
            (Hex::new(1, 0), KitKind::Dungeon, [30, 71, 5]),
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
                (DUNGEON_LARGE, vec![30, 71, 5])
            ]
        );
        assert_eq!(map[1].0, cell_key(Hex::new(-2, 3)));
        assert_eq!(records(&map[1].1), [(DUNGEON_LARGE, vec![-300, 90, 400])]);
        // A cleared dungeon's record holds f2 true; the others leave it out.
        let marked = dungeon_map_body_with(
            &[
                (Hex::new(1, 0), KitKind::Lair, [10, 70, -5]),
                (Hex::new(1, 0), KitKind::Dungeon, [30, 71, 5]),
            ],
            &[[30, 71, 5]],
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

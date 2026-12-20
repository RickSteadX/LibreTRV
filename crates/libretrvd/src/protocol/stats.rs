//! A player's stats component 0x0E: what its own entity carries and
//! how a change goes out, from libretrv-world's sheet (`libretrv_world::stats`).

use libretrv_codec::RawMessage;
use libretrv_content::tables::Modifier;
use libretrv_entity::{Body, BuildError, Delta, Obj, UpdateBuilder, Val};
use libretrv_world::stats::{StatChange, StatSheet};

use super::entities::entity_update;

/// The stats component.
pub const STATS_WIRE: u64 = 0x0e;

/// The source entity of a modifier that has none, `ModData` f4 -1: the class
/// progression's and the `npcmovement` slow's.
pub const NO_SOURCE: i64 = -1;

/// A modifier as the client's `ModData` holds it, field 4 left out.
#[must_use]
pub fn modifier_obj(modifier: &Modifier) -> Obj {
    Obj::new()
        .with(0, Val::Int(modifier.stat))
        .with(1, Val::Int(modifier.op))
        .with(2, Val::F32(modifier.amount))
        .with(3, Val::Str(modifier.label.clone()))
        .with(5, Val::Int(modifier.flags))
        .with(6, Val::F32(modifier.depth_factor))
        .with(7, Val::Int(modifier.depth_mode))
        .with(8, Val::F32(modifier.added))
}

/// A modifier as an entry of the stats' map, with no source entity.
#[must_use]
pub fn map_entry(modifier: &Modifier) -> Val {
    Val::Obj(modifier_obj(modifier).with(4, Val::I64(NO_SOURCE)))
}

/// The stats component of a player whose sheet is `sheet`.
pub fn stats_body(sheet: &StatSheet) -> Result<Body, BuildError> {
    let mut body = Body::new(STATS_WIRE)?;
    body.set(
        0,
        Val::List(sheet.base().iter().map(|v| Val::F32(*v)).collect()),
    )?;
    body.set(
        1,
        Val::Map(
            sheet
                .modifiers()
                .iter()
                .map(|(key, modifier)| (*key, map_entry(modifier)))
                .collect(),
        ),
    )?;
    body.set(5, Val::Int(sheet.context()))?;
    Ok(body)
}

/// The delta of the stats component that `change` makes; `None` for a change of
/// nothing.
pub fn stats_delta(change: &StatChange) -> Result<Option<Delta>, BuildError> {
    stats_delta_sourced(change, |_| None)
}

/// [`stats_delta`] with the modifiers whose key `source` names written in the effect form of
/// [`super::modifier_entry`], `source` giving a key's source entity (iceward's four mods
/// and the icicledrop cast slow).
pub fn stats_delta_sourced(
    change: &StatChange,
    source: impl Fn(u64) -> Option<u64>,
) -> Result<Option<Delta>, BuildError> {
    if change.is_empty() {
        return Ok(None);
    }
    let mut delta = Delta::new(STATS_WIRE)?;
    for key in &change.removed {
        delta.remove_entry(1, *key)?;
    }
    for (key, modifier) in &change.added {
        let entry = match source(*key) {
            Some(source) => super::modifier_entry(&super::ModifierEntry {
                key: *key,
                stat: modifier.stat,
                op: modifier.op,
                amount: modifier.amount,
                label: &modifier.label,
                // The id's eight bytes as they are.
                source: source as i64,
                flags: modifier.flags,
            }),
            None => map_entry(modifier),
        };
        delta.insert_entry(1, *key, entry)?;
    }
    if !change.removed.is_empty() || !change.added.is_empty() {
        delta.map_count(1, u64::try_from(change.size).unwrap_or(u64::MAX))?;
    }
    if let Some(context) = change.context {
        delta.set(5, Val::Int(context))?;
    }
    Ok(Some(delta))
}

/// The `WORLD_ENTITY_UPDATE` of the player `entity` that `change` makes with the sources
/// `source` names ([`stats_delta_sourced`]); `None` for a change of nothing.
pub fn stats_update_sourced(
    entity: u64,
    change: &StatChange,
    source: impl Fn(u64) -> Option<u64>,
) -> Result<Option<RawMessage>, BuildError> {
    let Some(delta) = stats_delta_sourced(change, source)? else {
        return Ok(None);
    };
    let mut run = UpdateBuilder::new();
    run.push_delta(&delta);
    Ok(Some(entity_update(entity, &[run.bytes()])))
}

#[cfg(test)]
mod tests {
    use libretrv_entity::{Change, ComponentView};
    use libretrv_world::stats::{
        CLASS_LABEL, STAT_COUNT, Source, context, op, power_rank_modifier,
    };

    use super::*;

    fn health(amount: f32) -> Modifier {
        Modifier {
            stat: 2,
            op: op::MULTIPLY_SUM,
            amount,
            label: CLASS_LABEL.into(),
            flags: 3,
            depth_factor: 0.0,
            depth_mode: 0,
            added: 0.0,
        }
    }

    fn sheet() -> StatSheet {
        let mut base = [0.0; STAT_COUNT];
        base[2] = 1000.0;
        let mut sheet = StatSheet::new(base);
        sheet.set(
            Source::Class,
            vec![power_rank_modifier(15, CLASS_LABEL), health(0.3)],
        );
        sheet.set(
            Source::Bonuses,
            vec![power_rank_modifier(30, "zq_dragon_powerrank")],
        );
        sheet.set_context(context(true));
        sheet
    }

    #[test]
    fn body_round_trips_sheet() {
        let sheet = sheet();
        let bytes = stats_body(&sheet).unwrap().encode();
        let view = ComponentView::parse(STATS_WIRE, &bytes).unwrap();
        assert!(view.notes().is_empty(), "{:?}", view.notes());
        let Some(Val::List(base)) = view.get(0, 0) else {
            panic!("no base");
        };
        assert_eq!(base.len(), STAT_COUNT);
        assert_eq!(base[2], Val::F32(1000.0));
        let Some(Val::Map(entries)) = view.get(0, 1) else {
            panic!("no map");
        };
        assert_eq!(
            entries.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
            [0, 1, 2]
        );
        let Val::Obj(first) = &entries[0].1 else {
            panic!("not a modifier");
        };
        assert_eq!(first.get(0, 0), Some(&Val::Int(25)));
        assert_eq!(first.get(0, 1), Some(&Val::Int(op::ADD)));
        assert_eq!(first.get(0, 2), Some(&Val::F32(15.0)));
        assert_eq!(first.get(0, 3), Some(&Val::Str(CLASS_LABEL.into())));
        assert_eq!(first.get(0, 4), Some(&Val::I64(-1)));
        assert_eq!(first.get(0, 5), Some(&Val::Int(0x33)));
        assert_eq!(view.get(0, 5), Some(Val::Int(9)));
    }

    #[test]
    fn change_keys_by_map_size() {
        let mut sheet = sheet();
        // A level up: the class's two modifiers go and two come under new keys.
        let change = sheet.set(
            Source::Class,
            vec![power_rank_modifier(30, CLASS_LABEL), health(0.3)],
        );
        let delta = stats_delta(&change).unwrap().unwrap().encode();
        let view = ComponentView::parse_delta(STATS_WIRE, &delta).unwrap();
        assert!(view.notes().is_empty(), "{:?}", view.notes());
        let patch = view.patch(0, 1).unwrap();
        assert_eq!(patch.count, 3);
        assert_eq!(patch.removed, [0, 1]);
        assert_eq!(
            patch
                .entries
                .iter()
                .map(|(key, _)| *key)
                .collect::<Vec<_>>(),
            [3, 4]
        );
        assert!(matches!(&patch.entries[0].1, Change::Replace(Val::Obj(_))));
        assert_eq!(view.get(0, 5), None, "the context stayed");
        // A context change alone, and a change of nothing.
        let change = sheet.set_context(context(false));
        let delta = stats_delta(&change).unwrap().unwrap().encode();
        let view = ComponentView::parse_delta(STATS_WIRE, &delta).unwrap();
        assert_eq!(view.get(0, 5), Some(Val::Int(1)));
        assert!(view.patch(0, 1).is_none());
        assert!(
            stats_delta(&sheet.set_context(context(false)))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn effect_mods_carry_source() {
        let mut sheet = sheet();
        // A made-up ward's two mods under the sheet's next keys, the effect 0x0002_0006 their
        // source, and in the same change a new class modifier, which is no effect's.
        let ward = |stat, amount| Modifier {
            stat,
            op: op::ADD,
            amount,
            label: "zq_ward".into(),
            flags: 3,
            depth_factor: 0.0,
            depth_mode: 0,
            added: 0.0,
        };
        let class = sheet.set(Source::Class, vec![power_rank_modifier(30, CLASS_LABEL)]);
        let effect = sheet.set(Source::Bonuses, vec![ward(11, -0.25), ward(8, 20.0)]);
        let warded: Vec<u64> = effect.added.iter().map(|(key, _)| *key).collect();
        let mut added = class.added;
        added.extend(effect.added.iter().cloned());
        added.sort_by_key(|(key, _)| *key);
        let mut removed = class.removed;
        removed.extend(&effect.removed);
        removed.sort_unstable();
        let both = StatChange {
            removed,
            added,
            context: None,
            size: effect.size,
        };
        let source = 0x0002_0006;
        let delta = stats_delta_sourced(&both, |key| warded.contains(&key).then_some(source))
            .unwrap()
            .unwrap()
            .encode();
        let view = ComponentView::parse_delta(STATS_WIRE, &delta).unwrap();
        assert!(view.notes().is_empty(), "{:?}", view.notes());
        let patch = view.patch(0, 1).unwrap();
        // One delta, one count: the map's size after both.
        assert_eq!(patch.count, sheet.modifiers().len() as u64);
        assert_eq!(patch.removed, both.removed);
        assert_eq!(patch.entries.len(), 3);
        for (key, change) in &patch.entries {
            let Change::Replace(Val::Obj(entry)) = change else {
                panic!("not a fresh entry");
            };
            let fields: Vec<u64> = (0..9).filter(|num| entry.get(0, *num).is_some()).collect();
            if warded.contains(key) {
                // The effect form: f5 at its default 3 left out, f4 the effect.
                assert_eq!(fields, [0, 1, 2, 3, 4], "{key}");
                assert_eq!(entry.get(0, 4), Some(&Val::I64(source as i64)));
            } else {
                // The equipping form: every field, f4 -1, f5 the flags.
                assert_eq!(fields, [0, 1, 2, 3, 4, 5, 6, 7, 8], "{key}");
                assert_eq!(entry.get(0, 4), Some(&Val::I64(NO_SOURCE)));
                assert_eq!(entry.get(0, 3), Some(&Val::Str(CLASS_LABEL.into())));
            }
        }
        // Without a source the ward's mods keep the equipping form too.
        let plain = stats_delta(&effect).unwrap().unwrap().encode();
        let view = ComponentView::parse_delta(STATS_WIRE, &plain).unwrap();
        let patch = view.patch(0, 1).unwrap();
        let Change::Replace(Val::Obj(entry)) = &patch.entries[0].1 else {
            panic!("not a fresh entry");
        };
        assert_eq!(entry.get(0, 4), Some(&Val::I64(NO_SOURCE)));
        assert_eq!(entry.get(0, 5), Some(&Val::Int(3)));
    }
}

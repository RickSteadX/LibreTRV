//! The install's flasks (trove_world::flask): their uses load as consuming self-casts with their
//! charges and worn lists, each drinkable, the random emblem effects' vials whole, and a data row
//! sets a use cooldown; and the census of every ownable vial and emblem, the floating eyes' shots
//! read.

use std::collections::{BTreeMap, BTreeSet};

use trove_content::tables::{AbilityUses, CreatureShots, Readiness, SelfCast, ShotTimes, UseKind};

use crate::common::install_root;

#[test]
fn the_flasks_load_with_their_charges_and_each_is_drinkable() {
    let Some(root) = install_root() else {
        return;
    };
    let install = trove_content::Install::open(&root).unwrap();
    let (mut uses, _) = AbilityUses::load(&install, &Default::default(), Vec::new()).unwrap();
    let cast = |uses: &AbilityUses, path: &str| match uses.get(path).map(|use_| &use_.kind) {
        Some(UseKind::SelfCast(cast)) => Some(cast.clone()),
        _ => None,
    };
    let flasks: Vec<&str> = (uses.iter())
        .filter(|use_| use_.path.starts_with("collections/flask/"))
        .filter(|use_| matches!(use_.kind, UseKind::SelfCast(_)))
        .map(|use_| use_.path.as_str())
        .collect();
    assert_eq!(flasks.len(), 23, "{flasks:?}");
    // The Chaos and Vanguard Vials run whole, their random emblem effects with them (flask step
    // FE3).
    for vial in ["vial_chaos", "vial_battlestart"].map(|key| format!("collections/flask/{key}")) {
        assert!(uses.engine_ready(&vial), "{vial}");
    }
    let undrinkable: Vec<&&str> = flasks.iter().filter(|path| !uses.drinkable(path)).collect();
    assert!(undrinkable.is_empty(), "not drinkable: {undrinkable:?}");
    for path in &flasks {
        let flask = uses.get(path).unwrap();
        assert!(
            cast(&uses, path).is_some_and(|cast: SelfCast| cast.consumes),
            "{path}"
        );
        let charges = flask.charges.as_ref().expect(path);
        assert_eq!((charges.fuel, charges.capacity_stat), (3, 16), "{path}");
        // The 15 vials of the collection wear the 5 s equip cooldown; of the 8 retired flasks
        // only `basic` does (FACT, the install).
        let worn = flask.worn_effects().expect(path);
        let five = "abilities/equipment/equip_flask_cooldown_5".to_owned();
        let vial = path.starts_with("collections/flask/vial_");
        assert!(!vial || worn.effects.contains(&five), "{path}");
    }
    // The Death-Defying Vial's own cooldown is the file's 0; a row sets it, and one naming no
    // self-cast is refused.
    let vial = "collections/flask/vial_auto";
    assert_eq!(cast(&uses, vial).unwrap().cooldown, 0.0);
    let rows = BTreeMap::from([(vial.to_owned(), 60.0)]);
    trove_world::flask::use_cooldowns(&mut uses, &rows).unwrap();
    assert_eq!(cast(&uses, vial).unwrap().cooldown, 60.0);
    let stray = BTreeMap::from([("collections/flask/effect_crit".to_owned(), 60.0)]);
    assert!(trove_world::flask::use_cooldowns(&mut uses, &stray).is_err());
}

/// What the census allows not to run whole, each with its reason (flask steps FE4 and FE6): the
/// ownable items whose worn chain stops at a kind not run yet, and the random emblem effects'
/// entries.
const NOT_YET: [(&str, &str); 1] = [(
    "collections/flask/effect_projectilereflect",
    "the Reflect Emblem: its 0x80 projectile reflect is not run (backlog `reflect-emblem`)",
)];

/// The random emblem effects' entry that names no prefab, the install's typo of
/// `use_flask_berserk`: drawn, it gives nothing (FACT `FUN_140797620`).
const TYPO: &str = "abilities/equipment/use_flask_beserk";

#[test]
fn every_ownable_vial_and_emblem_runs_whole() {
    let Some(root) = install_root() else {
        return;
    };
    let install = trove_content::Install::open(&root).unwrap();
    let (uses, prefabs) = AbilityUses::load(&install, &Default::default(), Vec::new()).unwrap();
    // What players can own: every flask (slot type 7) and emblem (30) the collections offer, the
    // all-collections switch and an admin grant own them all.
    let owned: Vec<_> = (uses.iter())
        .filter(|item| item.path.starts_with("collections/flask/"))
        .filter(|item| matches!(item.slot_type, Some(7 | 30)))
        .collect();
    let flasks = owned
        .iter()
        .filter(|item| item.slot_type == Some(7))
        .count();
    assert_eq!((flasks, owned.len() - flasks), (23, 26));
    let allowed = |path: &str| NOT_YET.iter().any(|(listed, _)| *listed == path);
    let why = |path: &str| {
        let ready = Readiness::of_chain(path, &prefabs);
        let kinds: Vec<String> = ready.unknown().map(|kind| format!("{kind:#x}")).collect();
        format!(
            "{path}: kinds {kinds:?}, missing {:?}, unread {:?}, classes {:?}, unreadable {:?}, \
             shapeless {:?}",
            ready.missing, ready.unread, ready.unknown_classes, ready.unreadable, ready.shapeless
        )
    };
    let whole = |path: &str| Readiness::of_chain(path, &prefabs).chain_ready();
    let (mut failed, mut stopped, mut drawn) = (Vec::new(), Vec::new(), BTreeSet::new());
    for item in &owned {
        if item.slot_type == Some(7) && !uses.drinkable(&item.path) {
            failed.push(format!("{} is not drinkable", item.path));
        }
        let worn = item
            .worn_effects()
            .map_or(&[][..], |worn| &worn.effects[..]);
        let unrun: Vec<String> = (worn.iter())
            .filter(|e| !whole(e))
            .map(|e| why(e))
            .collect();
        match (unrun.is_empty(), allowed(&item.path)) {
            (true, true) => failed.push(format!("{} runs whole: off the list", item.path)),
            (false, false) => failed.push(format!("{} wears {unrun:?}", item.path)),
            (false, true) => stopped.push(item.path.clone()),
            (true, false) => {}
        }
        // Each random emblem effect's entries, judged apart at its draw; the typo is skipped.
        for effect in worn {
            let reach = prefabs.reach([effect.as_str()]);
            let entries = (reach.prefabs.iter()).flat_map(|prefab| prefab.drawn_apart());
            for (entry, _) in entries {
                drawn.insert(entry.clone());
                if prefabs.get(entry).is_none() {
                    assert_eq!(entry, TYPO, "{} draws a missing {entry}", item.path);
                    let skipped = Readiness::of_chain(effect, &prefabs).skipped;
                    assert!(skipped.contains(entry), "{effect}: {skipped:?}");
                } else if whole(entry) == allowed(entry) {
                    let listed = allowed(entry);
                    failed.push(format!(
                        "{}'s entry {}, listed {listed}",
                        item.path,
                        why(entry)
                    ));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
    let (mut items, entries): (Vec<&str>, Vec<&str>) =
        (NOT_YET.iter().map(|(path, _)| *path)).partition(|path| path.starts_with("collections/"));
    items.sort_unstable();
    assert_eq!(stopped, items, "the listed items stopped");
    let unseen: Vec<&&str> = (entries.iter().chain([&TYPO]))
        .filter(|e| !drawn.contains(**e))
        .collect();
    assert!(unseen.is_empty(), "listed entries never drawn: {unseen:?}");
    // The floating eyes shoot at their animation's shot events (flask step FE6).
    let shots = CreatureShots::load(&install, &prefabs);
    for eye in ["physical", "magic"] {
        let minion = format!("abilities/equipment/use_flask_minionspawn_floateye_{eye}_minion");
        let shoot = format!("abilities/equipment/use_flask_minionspawn_floateye_shoot_{eye}");
        let times = shots.get(&minion, &shoot);
        assert!(times.is_some_and(ShotTimes::whole), "{minion}: {times:?}");
    }
}

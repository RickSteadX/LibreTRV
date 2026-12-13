//! Every class is available and switchable; switches replicate and persist.

use std::sync::Arc;

use libretrv_content::Install;
use libretrv_content::fingerprint::{MANIFEST_FILE_NAME, read_manifest_version};
use libretrv_content::tables::SPROUT_KIND;
use libretrv_store::{ProfileMeta, Store};
use libretrv_world::{BlockKey, ClassId, SessionId, WorldContent, WorldError, WorldEvent, voxels};
use serde_json::json;

use crate::common::{CLASS_STEMS, Harness, install_root, joined_entity, to};

/// Switches session 1 through every class of the registry's catalog with session 2 watching;
/// each switch resets the fuel types `fuels`, at 0.
fn switch_through_every_class(t: &mut Harness, fuels: &[u32]) {
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    let alice_entity = joined_entity(&t.join(1, alice), 1);
    t.join(2, bob);
    let classes: Vec<ClassId> = t
        .registry
        .content()
        .classes
        .iter()
        .map(|class| class.id)
        .collect();
    assert!(!classes.is_empty());
    let first = t.hub().player(SessionId(1)).unwrap().class;
    for &class in classes
        .iter()
        .filter(|&&class| class != first)
        .chain([&first])
    {
        let events = t
            .registry
            .switch_class(&mut t.store, SessionId(1), class)
            .unwrap();
        // Every player gets the switcher's new stats when the classes' records differ (the
        // install's do) and its fuel resets; the others get the switch itself first.
        let restated = |event: &WorldEvent| match event {
            WorldEvent::StatsChanged { player, .. } => *player == alice_entity,
            WorldEvent::FuelChanged { entity, .. } => *entity == alice_entity,
            _ => false,
        };
        let resets: Vec<(u32, f32, f32)> = to(&events, 2)
            .iter()
            .filter_map(|event| match *event {
                WorldEvent::FuelChanged { kind, old, new, .. } => Some((kind, old, new)),
                _ => None,
            })
            .collect();
        let at_zero: Vec<(u32, f32, f32)> = fuels.iter().map(|&kind| (kind, 0.0, 0.0)).collect();
        assert_eq!(resets, at_zero, "class {class}");
        let seen: Vec<WorldEvent> = to(&events, 2)
            .into_iter()
            .filter(|event| !restated(event))
            .collect();
        assert_eq!(
            seen,
            [WorldEvent::ClassChanged {
                entity: alice_entity,
                class
            }],
            "class {class}"
        );
        assert!(
            to(&events, 1).iter().all(
                |event| restated(event) || matches!(event, WorldEvent::PowerRankChanged { .. })
            ),
            "the switcher learns of the switch from the return value"
        );
        assert_eq!(t.hub().player(SessionId(1)).unwrap().class, class);
        let stored = t.store.profile().load(alice).unwrap().meta.unwrap();
        assert_eq!(stored.value.active_class_id, Some(class.0));
        assert!(stored.modified_locally);
    }
    // Switching to the current class changes nothing and tells no one.
    assert!(
        t.registry
            .switch_class(&mut t.store, SessionId(1), first)
            .unwrap()
            .is_empty()
    );
    // A class outside the table is refused and nothing changes.
    let beyond = ClassId(classes.iter().map(|class| class.0).max().unwrap() + 1);
    assert!(matches!(
        t.registry.switch_class(&mut t.store, SessionId(1), beyond),
        Err(WorldError::UnknownClass(class)) if class == beyond
    ));
    assert_eq!(t.hub().player(SessionId(1)).unwrap().class, first);
}

#[test]
fn every_class_of_the_fixture_table_is_switchable() {
    let mut t = Harness::new();
    assert_eq!(t.registry.content().classes.len(), CLASS_STEMS.len());
    switch_through_every_class(&mut t, &[]);
}

#[test]
fn every_class_of_the_install_is_switchable() {
    let Some(root) = install_root() else {
        return;
    };
    let install = Install::open(&root).unwrap();
    let content = Arc::new(WorldContent::from_install(&install, "en").unwrap());
    // Every aura data/forge.yaml lists has its files in the install.
    let auras = &libretrv_world::forge::ForgeData::builtin().auras;
    let listed = (auras.weapon.len(), auras.hat.len());
    assert_eq!(content.auras.counts(), listed);
    // The club chests' kinds, as their 0xD8 gives them.
    use libretrv_world::chests::{CLUB_CHESTS, ChestKind};
    let kinds = CLUB_CHESTS.map(|path| content.chest_kind(path));
    assert_eq!(kinds, [Some(ChestKind::Club), Some(ChestKind::Officer)]);
    let version = read_manifest_version(&root.join(MANIFEST_FILE_NAME)).unwrap();
    if version == "STABLE-103-455-A-339046" {
        // docs/research/s6-content-census.md §4 and §5.1.
        assert_eq!(content.classes.len(), 20);
        assert_eq!(content.blocks.palette_len(), 329);
        // The block items beyond the palette (docs/research/s9-map-columns.md section 12), the
        // seeds, the resource plants, small plants and decorations they grow into, the garden
        // plants with a period, then the fishing pools.
        assert_eq!(content.blocks.len(), 329 + 159 + 158 + 131 + 72 + 33);
        // The items that place objects, and what from (s9-map-columns.md section 14).
        assert_eq!(content.objects.len(), 5_114);
        let spawn = |item: &str| content.objects.item(item).map(|item| item.spawn.as_str());
        assert_eq!(
            spawn("placeable/armorforge"),
            Some("placeable/armorforge_interactive")
        );
        let stems: Vec<&str> = content
            .classes
            .iter()
            .map(|class| class.key.as_str())
            .collect();
        assert_eq!(stems, CLASS_STEMS);
        assert_eq!(
            content
                .classes
                .by_key("gunslinger")
                .unwrap()
                .display_name
                .as_deref(),
            Some("Gunslinger")
        );
    } else {
        eprintln!("install is {version}, not 103-455: skipping build-pinned counts");
    }
    assert_eq!(
        content
            .classes
            .iter()
            .filter(|class| class.is_variant)
            .count(),
        content
            .classes
            .iter()
            .filter(|class| class.key.ends_with("_ultimate"))
            .count()
    );

    // Every palette entry survives the voxel format by its key.
    let all = content
        .blocks
        .iter()
        .map(|entry| (entry.id.0, libretrv_world::Block::Palette(entry.id)))
        .collect();
    let blob = voxels::encode([32, 32, 32], &all, &content.blocks).unwrap();
    let decoded = voxels::decode(&blob, &content.blocks).unwrap();
    assert_eq!(decoded.voxels, all);
    assert_eq!(decoded.unresolved, 0);
    for entry in content.blocks.iter() {
        assert_eq!(
            content.blocks.find(&entry.key),
            Some(entry.id),
            "{}",
            entry.key.path
        );
    }
    assert!(
        content
            .blocks
            .find(&BlockKey::path("placeable/block/not/a/block"))
            .is_none()
    );
    // Every block names a material, and the held items name their blocks: a palette path its
    // own entry (or, for a path the palette has twice, the one with the item's material), a block
    // item beyond the palette its new entry, a seed its sprout, a fishing pool its cell; a block a
    // sprout grows into, which carries a body, none; objects and other placeables none; a cave
    // converter's anchor-kind block (the qubrik's anti-gravity) its bodied entry.
    for entry in content.blocks.iter() {
        assert!(
            content.blocks.material(entry.id).is_some(),
            "{}",
            entry.key.path
        );
    }
    let items = libretrv_content::tables::load_placeable_items(&install).unwrap();
    let converted =
        libretrv_world::geode::behaviours::converted_blocks(&install, &content.prefabs, &items);
    let converted: Vec<&str> = converted.iter().map(|(path, _)| path.as_str()).collect();
    for entry in content.blocks.iter().skip(content.blocks.palette_len()) {
        let own = content.blocks.item_block(&entry.key.path);
        let material = content.blocks.material(entry.id);
        let items = [
            SPROUT_KIND,
            i64::from(libretrv_world::fishing::FISHING_POOL),
        ];
        let item = material.is_some_and(|material| items.contains(&material.block_type))
            || converted.contains(&entry.key.path.as_str());
        let grown = !item && content.blocks.body(entry.id).is_some();
        assert_eq!(own == Some(entry.id), !grown, "{}", entry.key.path);
    }
    let blue = content
        .blocks
        .item_block("placeable/block/color/blue_01")
        .unwrap();
    assert!(blue.0 < 329);
    for object in [
        "placeable/crafting/forge_basic",
        "ability_delete_block",
        "placeable/block/not/a/block",
    ] {
        assert_eq!(content.blocks.item_block(object), None, "{object}");
    }

    // The default worlds pick their blocks from the real palette.
    let flat = crate::common::flat_worlds(&content.blocks);
    let ground = content.blocks.get(flat.hub.terrain.ground).unwrap();
    assert!(
        ground.key.path.starts_with("placeable/block/textured/"),
        "{}",
        ground.key.path
    );
    let mut t = Harness::with_factory(Store::open_in_memory().unwrap(), content, Box::new(flat));
    // The types whose fuel definition holds 1 (FACT; the goldens' switch frames hold exactly
    // these, OBSERVED).
    switch_through_every_class(&mut t, &[1, 2, 6, 8, 10, 14, 15]);
}

#[test]
fn the_class_is_restored_on_the_next_join() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let default = t.registry.content().classes.default_class().unwrap();
    assert_eq!(t.hub().player(SessionId(1)).unwrap().class, default);
    assert_eq!(default, ClassId(0), "adventurer is the first full class");
    t.registry
        .switch_class(&mut t.store, SessionId(1), ClassId(19))
        .unwrap();
    t.registry.leave(&mut t.store, SessionId(1)).unwrap();
    let events = t.join(3, alice);
    assert!(matches!(
        &to(&events, 3)[0],
        WorldEvent::Joined {
            class: ClassId(19),
            ..
        }
    ));
}

#[test]
fn switching_keeps_the_other_profile_fields() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    let extra = json!({ "flux": 120, "title": "Explorer" });
    t.store
        .profile()
        .upsert_profile_meta_local(
            alice,
            &ProfileMeta {
                active_class_id: Some(7),
                extra: Some(extra.clone()),
            },
        )
        .unwrap();
    t.join(1, alice);
    assert_eq!(t.hub().player(SessionId(1)).unwrap().class, ClassId(7));
    t.registry
        .switch_class(&mut t.store, SessionId(1), ClassId(10))
        .unwrap();
    let meta = t.store.profile().load(alice).unwrap().meta.unwrap().value;
    assert_eq!(meta.active_class_id, Some(10));
    assert_eq!(meta.extra, Some(extra));
}

#[test]
fn a_stored_class_missing_from_the_table_falls_back_to_the_default() {
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.store
        .profile()
        .upsert_profile_meta_local(
            alice,
            &ProfileMeta {
                active_class_id: Some(4000),
                extra: None,
            },
        )
        .unwrap();
    let events = t.join(1, alice);
    let default = t.registry.content().classes.default_class().unwrap();
    assert!(matches!(
        &to(&events, 1)[0],
        WorldEvent::Joined { class, .. } if *class == default
    ));
}

#[test]
fn a_failed_store_write_leaves_the_class_unchanged() {
    // An account the store does not know cannot be persisted: the switch is refused before the
    // class changes. The registry is driven through a second store that lacks the account.
    let mut t = Harness::new();
    let alice = t.account("Alice");
    t.join(1, alice);
    let mut other = Store::open_in_memory().unwrap();
    assert!(matches!(
        t.registry
            .switch_class(&mut other, SessionId(1), ClassId(2)),
        Err(WorldError::Store(_))
    ));
    let current = t.hub().player(SessionId(1)).unwrap().class;
    assert_ne!(current, ClassId(2));
}

#[test]
fn with_a_starter_class_players_own_it_and_try_the_others_until_granted() {
    let content = crate::common::content();
    let factory = crate::common::flat_worlds(&content.blocks);
    let classes: Vec<ClassId> = content.classes.iter().map(|class| class.id).collect();
    let (starter, other) = (classes[1], classes[2]);
    let key = |class: ClassId| content.classes.get(class).unwrap().key.clone();
    let (starter_key, other_key) = (key(starter), key(other));
    let mut t = Harness::with_options(
        Store::open_in_memory().unwrap(),
        Arc::clone(&content),
        Box::new(factory),
        libretrv_world::RegistryOptions {
            starter_class: Some(starter),
            ..crate::common::options()
        },
    );
    let alice = t.account("Alice");
    t.join(1, alice);
    // The first join owns the starter, and plays it.
    assert_eq!(t.hub().player(SessionId(1)).unwrap().class, starter);
    assert_eq!(
        t.store.profile().owned_classes(alice).unwrap(),
        std::slice::from_ref(&starter_key)
    );
    // Another class is a trial until it is granted; a grant counts once and ends the trial.
    t.registry
        .switch_class(&mut t.store, SessionId(1), other)
        .unwrap();
    assert_eq!(t.hub().player(SessionId(1)).unwrap().class, other);
    assert!(t.registry.on_trial(SessionId(1)));
    assert!(
        t.registry
            .grant_class(&mut t.store, SessionId(1), other, &[])
            .unwrap()
            .is_some()
    );
    assert!(!t.registry.on_trial(SessionId(1)));
    assert!(
        t.registry
            .grant_class(&mut t.store, SessionId(1), other, &[])
            .unwrap()
            .is_none()
    );
    t.registry
        .switch_class(&mut t.store, SessionId(1), starter)
        .unwrap();
    t.registry
        .switch_class(&mut t.store, SessionId(1), other)
        .unwrap();
    assert!(!t.registry.on_trial(SessionId(1)));
    let mut owned = vec![starter_key, other_key];
    owned.sort();
    assert_eq!(t.store.profile().owned_classes(alice).unwrap(), owned);
}

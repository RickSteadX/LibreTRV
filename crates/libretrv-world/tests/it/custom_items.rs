//! LibreTRV's own items over the install's prefabs (data/custom_items.yaml).

use libretrv_content::Install;
use libretrv_content::tables::{
    EffectDetail, GemTiers, ItemCatalog, MOUNT_DATA_COMPONENT, MeleeShape, NO_RIDE_COMPONENT,
    UseKind, lockbox_rule,
};
use libretrv_world::WorldContent;
use libretrv_world::custom_items::CustomItems;
use libretrv_world::lootbox::{LOCKBOX_KARMA_BAR, LootboxBook, LootboxData};

/// The Libre Crate over the install: an old Sunfest boss box no player can get, opening with the
/// Chaos Chest's tables, its Karma bar full after 10 free opens, and no loot table of trvd's
/// still dropping its prefab.
#[test]
fn the_libre_crate_opens_with_the_chaos_chests_tables() {
    let Some(root) = crate::common::install_root() else {
        return;
    };
    let install = Install::open(&root).unwrap();
    let custom = CustomItems::builtin();
    let items = custom.apply(ItemCatalog::load(&install).unwrap());
    let libre = custom
        .get("item/lootbox/holiday/sunfest_boss_2019")
        .unwrap();
    let def = items.get(&libre.prefab).unwrap();
    // Its prefab's own keys (no other item's) get its texts; it trades.
    assert_eq!(
        def.name_key,
        "$prefabs_item_lootbox_holiday_sunfest_boss_2019_name"
    );
    let own =
        |(_, key, _): &(&str, &str, &str)| *key == def.name_key || *key == def.description_key;
    assert_eq!(custom.notices(&items).filter(own).count(), 16);
    assert!(libretrv_world::trade::trade_flag(def));
    let lockbox = def.lockbox.as_ref().unwrap();
    let chest = items.get("item/lootbox/chaoschest").unwrap();
    assert_eq!(lockbox.tiers, chest.lockbox.as_ref().unwrap().tiers);
    let karma = lockbox
        .rules
        .iter()
        .find(|rule| rule.kind == lockbox_rule::KARMA)
        .unwrap();
    assert_eq!(karma.step * 10, LOCKBOX_KARMA_BAR);
    let book = LootboxBook::load(
        &items,
        &GemTiers::load(&install).unwrap(),
        LootboxData::builtin(),
    );
    assert!(lockbox.rules.iter().all(|rule| book.serves(lockbox, rule)));
    // Nothing of trvd's hands the old box out (it is the crate now).
    let data = [
        include_str!("../../../../data/loot_tags.yaml"),
        include_str!("../../../../data/lootboxes.yaml"),
        include_str!("../../../../data/loot.yaml"),
        include_str!("../../../../data/rewards.yaml"),
        include_str!("../../../../data/store.yaml"),
    ];
    assert!(data.iter().all(|text| !text.contains("sunfest_boss_2019")));
}

/// The Dreadnought Mk IV over the install: the retired alien mecha, a mount whose keys are its own,
/// rides as the Dreadnought (its polymorph the titan's rig and parts, the Dino Tamer's no-ride),
/// with the Worldender launcher at the row's numbers, its blast the titan's own.
#[test]
fn the_dreadnought_mk4_rides_as_the_dreadnought_with_the_worldender() {
    let Some(root) = crate::common::install_root() else {
        return;
    };
    let install = Install::open(&root).unwrap();
    let content = WorldContent::from_install(&install, "en").unwrap();
    let custom = CustomItems::builtin();
    let row = content
        .forms
        .of_mount("collections/mount/mechquad_alien")
        .unwrap();
    let def = content.items.get(&row.mount).unwrap();
    assert!(def.has(MOUNT_DATA_COMPONENT));
    let own =
        |(_, key, _): &(&str, &str, &str)| *key == def.name_key || *key == def.description_key;
    assert_eq!(custom.notices(&content.items).filter(own).count(), 16);
    let polymorph = content.prefabs.get(&row.form.polymorph).unwrap();
    let Some(EffectDetail::Polymorph(form)) = polymorph.effect.as_ref().map(|e| &e.detail) else {
        panic!("no polymorph at {}", row.form.polymorph);
    };
    assert_eq!(form.look_of, "npc/shadowtitan/dreadnought");
    assert_eq!(form.skeleton, "boss_dreadnought.skeleton.gr2");
    assert!(
        form.parts.len() > 30 && form.weapon_hidden,
        "{} parts",
        form.parts.len()
    );
    let no_ride = content.prefabs.get(&row.form.no_ride).unwrap();
    assert!(no_ride.components.contains(&NO_RIDE_COMPONENT));
    assert!(content.abilities.engine_ready(&row.launcher.prefab));
    let Some(UseKind::Launcher(shot)) =
        content.abilities.get(&row.launcher.prefab).map(|u| &u.kind)
    else {
        panic!("no launcher at {}", row.launcher.prefab);
    };
    let numbers = (
        shot.speed,
        shot.gravity,
        shot.lift,
        shot.cooldown,
        &shot.bone,
    );
    assert_eq!(numbers, (29.0, -20.0, 1.73, 60.0, &"VFX_silo".to_owned()));
    assert!(shot.life.is_some_and(|life| life >= 4.0));
    let bullet = content.prefabs.get(&shot.bullet).unwrap();
    let blast = (bullet.spawner.as_deref())
        .and_then(|impact| content.prefabs.get(&impact.prefab)?.explosion.as_deref())
        .unwrap();
    assert_eq!(blast.shape, Some(MeleeShape::Sphere { radius: 29.0 }));
    let hit = &blast.hit.hit;
    assert_eq!(
        (hit.damage_type, hit.factor, hit.knockback_factor),
        (0, 999.0, 4.0)
    );
}

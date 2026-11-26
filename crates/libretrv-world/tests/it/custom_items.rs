//! LibreTRV's own items over the install's prefabs (data/custom_items.yaml).

use libretrv_content::Install;
use libretrv_content::tables::{GemTiers, ItemCatalog, lockbox_rule};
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
    assert_eq!(custom.notices(&items).count(), 16);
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

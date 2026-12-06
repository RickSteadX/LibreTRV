//! The Chaos Chest's featured table: while the registry names the week's item for it, a box's
//! `table:` row to it gives that item; without, the file's row. Made-up prefabs and tables.

use std::sync::Arc;

use libretrv_content::tables::{ItemCatalog, ItemDef, Lockbox, UnlockRule, lockbox_rule};
use libretrv_store::Store;
use libretrv_world::lootbox::{Karma, LootboxBook, LootboxData};
use libretrv_world::{ItemStack, SessionId, WorldEvent};

use crate::common::{Harness, content, flat_worlds};

const BOX: &str = "item/lootbox/zq_chaos";
const FILED: &str = "item/zq_megacore";
const WEEKS: &str = "item/zq_goldfish";

/// A box whose every tier draws the featured table, which gives [`FILED`].
const DATA: &str = "
split: {common: 100, uncommon: 0, rare: 0}
amounts: {src: ours, material: {common: [1, 1], uncommon: [1, 1], rare: [1, 1]}, other: [1, 1]}
tables:
  zq_chaos: {src: ours, rows: [{p: 1, table: chaos_featured_current}]}
  chaos_featured_current: {src: ours, rows: [{p: 1, item: item/zq_megacore}]}
";

/// What one open of a box held by a player gives, with `featured` named.
fn opened(featured: Option<(&str, &str)>) -> Vec<String> {
    let free = UnlockRule {
        kind: lockbox_rule::FREE,
        tiers: (0, 0),
        costs: Vec::new(),
        step: 0,
        patron: 0,
    };
    let chaos = ItemDef {
        category: "Items".into(),
        lockbox: Some(Lockbox {
            rules: vec![free],
            tiers: ["zq_chaos"; 3].map(str::to_owned),
        }),
        ..ItemDef::new(BOX)
    };
    let item = |path: &str| ItemDef {
        category: "Items".into(),
        ..ItemDef::new(path)
    };
    let items = ItemCatalog::from_items(vec![chaos, item(FILED), item(WEEKS)]);
    let base = content();
    let data = LootboxData::parse(DATA).unwrap();
    let book = LootboxBook::load(&items, &base.gem_tiers, &data);
    let content = Arc::new(
        Arc::unwrap_or_clone(base)
            .with_items(items)
            .with_lootboxes(book),
    );
    let factory = flat_worlds(&content.blocks);
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let featured = featured.map(|(table, item)| (table.to_owned(), item.to_owned()));
    t.registry.set_featured(featured);
    let account = t.account("Opener");
    t.join(1, account);
    (t.registry)
        .grant_items(&mut t.store, account, &[ItemStack::new(BOX, 1)], &[])
        .unwrap();
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    let (bag, _, slot) = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == BOX)
        .unwrap();
    let item = i64::try_from(slot.item.id.0).unwrap();
    let karma = &mut Karma::new();
    let events = t
        .registry
        .open_box(
            SessionId(1),
            item,
            bag.index(),
            lockbox_rule::FREE,
            (karma, false),
            7,
        )
        .unwrap();
    let rewards = events.into_iter().filter_map(|out| match out.event {
        WorldEvent::LockboxOpened { reward, .. } => Some(reward.prefab),
        _ => None,
    });
    rewards.collect()
}

/// The week's item replaces the featured table; another table's name, or none, leaves the file's.
#[test]
fn the_chaos_chests_featured_table_gives_the_weeks_item() {
    assert_eq!(opened(None), [FILED]);
    assert_eq!(opened(Some(("chaos_featured_current", WEEKS))), [WEEKS]);
    assert_eq!(opened(Some(("chaos_featured_previous", WEEKS))), [FILED]);
}

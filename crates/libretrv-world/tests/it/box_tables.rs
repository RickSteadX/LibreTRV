//! The box and cache tables of data/lootboxes.yaml on the install's own boxes, and the Lustrous
//! Gem Box's Gem Day drop of data/loot_tags.yaml.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use libretrv_content::tables::lockbox_rule;
use libretrv_store::Store;
use libretrv_world::loot_tags::{LootTags, RollAt};
use libretrv_world::lootbox::{Karma, Table};
use libretrv_world::{ItemStack, SessionId, WorldContent, WorldEvent};

use crate::common::{Harness, content, flat_worlds, install_root};

/// Boxes a player comes by here, from a delve's chest, a battle, a bench or a shop.
const REACHED: [&str; 14] = [
    "item/lootbox/trophy",
    "item/lootbox/delve_cache",
    "item/lootbox/mysticism",
    "item/lootbox/mysticism_gold",
    "item/lootbox/pvp/bannerbox_001",
    "item/lootbox/pvp/daily_complete",
    "item/lootbox/pvp/daily_win",
    "item/lootbox/pvp/standard",
    "item/lootbox/pet_cat_01",
    "item/lootbox/pet_raptor_01",
    "item/lootbox/pet_punchbot_01",
    "item/lootbox/prestige_deco",
    "item/lootbox/depths_harvests",
    "item/lootbox/adventure/vday_2016",
];

/// What the table `name` may give, through the tables it draws from: its items and pieces, and the
/// start of the paths of what it makes.
fn gives(tables: &BTreeMap<String, Table>, name: &str, into: &mut BTreeSet<String>) {
    for row in tables.get(name).map_or(&[][..], |table| &table.rows[..]) {
        into.extend(row.item.clone());
        into.extend(row.gear.as_ref().and_then(|gear| gear.item.clone()));
        // A made gem, a vault's piece or a class's item, by the start of its path.
        if row.gem.is_some() {
            into.insert("item/gem/".to_owned());
        }
        if row.gear.as_ref().is_some_and(|gear| gear.vault) {
            into.insert("equipment/".to_owned());
        }
        let of_class = row.class_item.as_ref();
        into.extend(of_class.and_then(|path| Some(path.split_once('{')?.0.to_owned())));
        if let Some(table) = &row.table {
            gives(tables, table, into);
        }
    }
}

/// The container and id of `session`'s player's first stack of `prefab`.
fn held(t: &Harness, session: u64, prefab: &str) -> Option<(u32, i64)> {
    let inventory = t.registry.inventory(SessionId(session)).unwrap();
    let slot = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == prefab);
    slot.map(|(bag, _, slot)| (bag.index(), i64::try_from(slot.item.id.0).unwrap()))
}

/// Every box with its tables opens, by its key where its rule takes one, to an item of its drawn
/// tier's own table, and the key is taken; [`REACHED`] are among them.
#[test]
fn box_opens_from_own_table() {
    let Some(root) = install_root() else {
        return;
    };
    let install = libretrv_content::Install::open(root).expect("the install opens");
    let content = Arc::new(WorldContent::from_install(&install, "en").expect("its content"));
    let factory = flat_worlds(&content.blocks);
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let book = &content.lootboxes;
    let mut open = Vec::new();
    for def in &content.items.items {
        if def.lockbox.as_ref().is_some_and(|own| book.opens(own)) {
            open.push(def.path.as_str());
        }
    }
    let closed: Vec<_> = REACHED.iter().filter(|path| !open.contains(path)).collect();
    assert!(closed.is_empty(), "{closed:?} do not open");
    for (session, path) in (1..).zip(open) {
        let def = content.items.get(path).expect("the box");
        let lockbox = def.lockbox.as_ref().expect("a lockbox");
        // A served rule, one that takes a key first.
        let rules = lockbox
            .rules
            .iter()
            .filter(|rule| rule.kind != lockbox_rule::KARMA);
        let rule = rules.filter(|rule| book.serves(lockbox, rule));
        let rule = rule.max_by_key(|rule| !rule.costs.is_empty());
        let rule = rule.unwrap_or_else(|| panic!("{path}: no rule served"));
        let account = t.account(&format!("Opener{session}"));
        t.join(session, account);
        let costs = rule.costs.iter().map(|cost| {
            let count = u32::try_from(cost.count).unwrap();
            ItemStack::new(cost.prefab.clone(), count)
        });
        let granted: Vec<ItemStack> = [ItemStack::new(path, 1)].into_iter().chain(costs).collect();
        (t.registry)
            .grant_items(&mut t.store, account, &granted, &[])
            .unwrap();
        let (bag, item) = held(&t, session, path).unwrap();
        let karma = &mut Karma::new();
        let events = (t.registry)
            .open_box(
                SessionId(session),
                item,
                bag,
                rule.kind,
                (karma, false),
                session,
            )
            .unwrap();
        let rewards: Vec<_> = (events.into_iter())
            .filter_map(|out| match out.event {
                WorldEvent::LockboxOpened { reward, .. } => Some(reward),
                _ => None,
            })
            .collect();
        let [reward] = &rewards[..] else {
            panic!("{path}: not one reward: {rewards:?}");
        };
        let tag = &lockbox.tiers[usize::try_from(reward.tier).unwrap()];
        let mut own = BTreeSet::new();
        gives(book.tables(), tag, &mut own);
        let starts =
            |path: &&String| path.ends_with(['/', '_']) && reward.prefab.starts_with(*path);
        let of_own = own.contains(&reward.prefab) || own.iter().any(|path| starts(&path));
        assert!(of_own, "{path}: {} is not of {tag}", reward.prefab);
        for cost in &rule.costs {
            let kept = held(&t, session, &cost.prefab);
            assert_eq!(kept, None, "{path}: its {} is kept", cost.prefab);
        }
    }
}

/// The Lustrous Gem Box falls from a chest on Wednesday alone (or every day of a Bonus Week),
/// up to three a game day, six for a Patron, and only where the finder's day is counted.
#[test]
fn lustrous_gem_box_daily_cap() {
    const BOX: &str = "item/lootbox/gems/foci";
    const WEDNESDAY: u8 = 1 << 2;
    let content = content();
    let tags = [String::from("foci_gem_box_timer")];
    let boxes = |days: u8, found: Option<(u32, bool)>| {
        let counted = found.map(|(n, _)| BTreeMap::from([(BOX.to_owned(), n)]));
        let finds = counted
            .as_ref()
            .zip(found)
            .map(|(map, (_, patron))| (map, patron));
        let mut at = RollAt::new(0, 8);
        (at.days, at.finds) = (days, finds);
        (0..400)
            .map(|seed| LootTags::builtin().roll(&tags, at, seed, &content))
            .filter(|drawn| drawn.items.iter().any(|stack| stack.prefab == BOX))
            .inspect(|drawn| assert_eq!(drawn.daily, [BOX], "a find counts"))
            .count()
    };
    let wednesday = boxes(WEDNESDAY, Some((0, false)));
    assert!((40..=120).contains(&wednesday), "{wednesday} of 400");
    assert_eq!(boxes(1 << 1, Some((0, false))), 0, "not on Tuesday");
    assert!(
        boxes(0x7F, Some((0, false))) > 0,
        "a Bonus Week's every day"
    );
    assert_eq!(boxes(WEDNESDAY, Some((3, false))), 0, "three a day");
    assert!(boxes(WEDNESDAY, Some((3, true))) > 0, "six for a Patron");
    assert_eq!(boxes(WEDNESDAY, Some((6, true))), 0);
    assert_eq!(boxes(WEDNESDAY, None), 0, "a day not counted");
}

/// A roll of `one` gives one of its items alone, each now and then; one of a single item is a fault.
#[test]
fn one_gives_a_single_item() {
    let text = "t: [{one: true, items: {item/a: [1, 1], item/b: [1, 1], item/c: [2, 2]}}]";
    let tables = LootTags::parse(text).unwrap();
    let content = content();
    let mut seen = std::collections::BTreeSet::new();
    for seed in 0..200 {
        let drawn = tables.roll(&["t".to_owned()], RollAt::new(0, 0), seed, &content);
        assert_eq!(drawn.items.len(), 1, "seed {seed}");
        seen.insert(drawn.items[0].prefab.clone());
    }
    assert_eq!(seen.len(), 3);
    assert!(LootTags::parse("t: [{one: true, items: {item/a: [1, 1]}}]").is_err());
}

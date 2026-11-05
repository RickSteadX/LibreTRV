//! Equipping in the registry (docs/gear-plan.md step 8): the equip requests by the authority's
//! rules, what they move, bind and add to the stats, and what they refuse. Every value is made up.

use std::collections::BTreeMap;
use std::sync::Arc;

use trove_content::tables::{
    ClassGear, Equip, Gear, ItemCatalog, ItemDef, PowerRankTable, StatRoll, item_rarity, item_type,
    slot_type,
};
use trove_store::Store;
use trove_world::gear::roll;
use trove_world::inventory::{class_slot, global_slot};
use trove_world::{
    ClassId, ContainerKind, EquipRefusal, InventoryRefusal, ItemData, ItemStack, PlayerSeed,
    SessionId, WorldEvent,
};

use crate::common::{Harness, content, flat_worlds, joined_entity, mob, recipients, to, tuning};

const HAT: &str = "equipment/zq_hat";
const SHADOW_HAT: &str = "equipment/zq_shadow_hat";
const SWORD: &str = "equipment/zq_sword";
const BOW: &str = "equipment/zq_bow";
const POTION: &str = "item/zq_potion";
const AXE: &str = "equipment/zq_axe";

fn gear_def(path: &str, rarity: i64, kind: i64, slot: i64) -> ItemDef {
    ItemDef {
        category: "Equipment".into(),
        rarity,
        item_type: kind,
        equip: Some(Equip {
            slot_type: slot,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: vec![StatRoll {
                stat: 2,
                op: 1,
                boosts: 0,
                value: 0.0,
                top: 0.0,
            }],
            effects: String::new(),
        }),
        ..ItemDef::new(path)
    }
}

/// The default class, a new player's.
fn first_class() -> ClassId {
    content().classes.default_class().unwrap()
}

/// A harness whose content has a common hat, a Shadow hat, a sword the first class wields, a bow
/// it does not, a potion, and the common and Shadow1 power ranks; the first class's armor follows
/// the square root of its health.
fn harness() -> Harness {
    let base = content();
    let key = base.classes.get(first_class()).unwrap().key.clone();
    let items = ItemCatalog::from_items(vec![
        gear_def(HAT, item_rarity::COMMON, item_type::HAT, slot_type::HAT),
        gear_def(
            SHADOW_HAT,
            item_rarity::SHADOW1,
            item_type::HAT,
            slot_type::HAT,
        ),
        gear_def(
            SWORD,
            item_rarity::COMMON,
            item_type::WEAPON_MELEE,
            slot_type::WEAPON,
        ),
        gear_def(
            BOW,
            item_rarity::COMMON,
            item_type::WEAPON_BOW,
            slot_type::WEAPON,
        ),
        ItemDef {
            category: "Items".into(),
            stackable: true,
            ..ItemDef::new(POTION)
        },
        {
            // A melee weapon whose roll is physical damage (stat 0).
            let mut axe = gear_def(
                AXE,
                item_rarity::COMMON,
                item_type::WEAPON_MELEE,
                slot_type::WEAPON,
            );
            if let Some(gear) = axe.gear.as_mut() {
                gear.rolls[0].stat = 0;
            }
            axe
        },
    ]);
    let class = ClassGear {
        item_types: vec![item_type::WEAPON_MELEE],
        armor: vec![trove_content::tables::ArmorStat {
            kind: "EquippedStats".into(),
            profession: String::new(),
            stat: 2,
            mode: 1,
            factor: 0.125,
            weapon_types: Vec::new(),
        }],
        ..ClassGear::default()
    };
    let content = Arc::new(
        Arc::unwrap_or_clone(base)
            .with_items(items)
            .with_class_gear(BTreeMap::from([(key, class)]))
            .with_power_ranks(PowerRankTable {
                rows: BTreeMap::from([(1, 1), (8, 55)]),
            }),
    );
    let factory = flat_worlds(&content.blocks);
    Harness::with_factory(Store::open_in_memory().unwrap(), content, Box::new(factory))
}

/// The global slot of the first class's slot of `slot_type`.
fn worn(slot_type: i64) -> i64 {
    let at = class_slot(first_class().0 as usize, slot_type).unwrap();
    global_slot(ContainerKind::Class, at).unwrap()
}

/// The global slot of bag slot `at`.
fn bag(at: usize) -> i64 {
    global_slot(ContainerKind::Adventure, at).unwrap()
}

/// Alice in the hub at 1,600 base health with a rolled common hat in her bag's first slot, and
/// Bob beside her: her entity and account.
fn alice_and_bob(t: &mut Harness) -> (trove_world::EntityId, trove_store::AccountId) {
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    let entity = joined_entity(
        &t.registry
            .join_hub(
                &mut t.store,
                SessionId(1),
                PlayerSeed::new(alice).with_max_health(1600.0),
            )
            .unwrap(),
        1,
    );
    t.join(2, bob);
    let def = t.registry.content().items.get(HAT).unwrap().clone();
    let hat = roll(&def, item_rarity::COMMON, 0, 5, &tuning().gear).unwrap();
    t.registry
        .grant_items(
            &mut t.store,
            alice,
            &[ItemStack::new(HAT, 1).with_data(ItemData::Gear(hat))],
            &[],
        )
        .unwrap();
    (entity, alice)
}

#[test]
fn an_equip_moves_binds_and_adds_its_stats_for_every_player() {
    let mut t = harness();
    let (alice, _) = alice_and_bob(&mut t);
    // The armor follows the square root of 1,600 health: 5.
    let stats = t.registry.stats(SessionId(1)).unwrap();
    assert_eq!(stats.value(44), 5.0);
    let before = t.registry.inventory(SessionId(1)).unwrap().clone();
    let id_in_bag = before.at_global(bag(0)).unwrap().item.id;

    let events = t.registry.equip(SessionId(1), bag(0)).unwrap();
    assert_eq!(recipients(&events), [1, 2].into());
    let own = to(&events, 1);
    let WorldEvent::EquipmentChanged {
        player,
        update,
        bindings,
        stats,
    } = &own[0]
    else {
        panic!("no equipment change: {own:?}");
    };
    assert_eq!(*player, alice);
    assert_eq!(bindings, &[(slot_type::HAT, worn(slot_type::HAT))]);
    // The bag slot emptied and the hat slot filled, under a new id.
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    assert!(inventory.at_global(bag(0)).is_none());
    let hat = inventory.at_global(worn(slot_type::HAT)).unwrap();
    assert_eq!(hat.item.prefab, HAT);
    assert_ne!(hat.item.id, id_in_bag);
    let containers: Vec<ContainerKind> = update.changes.iter().map(|c| c.container).collect();
    assert_eq!(containers, [ContainerKind::Adventure, ContainerKind::Class]);
    // Its health roll and its power rank under `Hat`, and the armor again; Bob sees the same.
    let labels: Vec<&str> = stats.added.iter().map(|(_, m)| m.label.as_str()).collect();
    assert!(labels.contains(&"Hat") && labels.contains(&"ArmorMods"));
    assert_eq!(
        own.last(),
        Some(&WorldEvent::PowerRankChanged {
            player: alice,
            power_rank: 16
        })
    );
    let seen = to(&events, 2);
    assert!(
        matches!(&seen[..], [WorldEvent::EquipmentChanged { bindings: b, .. }] if b == bindings)
    );
    let sheet = t.registry.stats(SessionId(1)).unwrap();
    assert!(sheet.value(2) > 1600.0);
    assert!(sheet.value(44) > 5.0);
}

#[test]
fn a_second_piece_swaps_with_the_first_and_both_get_new_ids() {
    let mut t = harness();
    let (_, alice) = alice_and_bob(&mut t);
    t.registry.equip(SessionId(1), bag(0)).unwrap();
    let first = t
        .registry
        .inventory(SessionId(1))
        .unwrap()
        .at_global(worn(slot_type::HAT))
        .unwrap()
        .item
        .id;
    t.registry
        .grant_items(&mut t.store, alice, &[ItemStack::new(HAT, 1)], &[])
        .unwrap();
    t.registry.equip(SessionId(1), bag(0)).unwrap();
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    let back = inventory.at_global(bag(0)).unwrap();
    let worn_now = inventory.at_global(worn(slot_type::HAT)).unwrap();
    assert_eq!(back.item.prefab, HAT);
    assert!(
        matches!(back.item.data, ItemData::Gear(_)),
        "the first, rolled hat came back"
    );
    assert_eq!(worn_now.item.data, ItemData::Plain);
    assert_ne!(back.item.id, first);
    // The rolled hat's health goes; the plain one's power rank, the same 1, stays: 15 and 1.
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(16));
    assert_eq!(t.registry.stats(SessionId(1)).unwrap().value(2), 1600.0);
}

#[test]
fn the_rules_refuse_and_nothing_changes() {
    let mut t = harness();
    let (_, alice) = alice_and_bob(&mut t);
    t.registry
        .grant_items(
            &mut t.store,
            alice,
            &[
                ItemStack::new(SHADOW_HAT, 1),
                ItemStack::new(BOW, 1),
                ItemStack::new(POTION, 3),
                ItemStack::new(SWORD, 1),
            ],
            &[],
        )
        .unwrap();
    let before = t.registry.inventory(SessionId(1)).unwrap().clone();
    // A Shadow hat at level 1, a bow the class does not wield, a potion, an empty slot.
    assert_eq!(
        t.registry.equip(SessionId(1), bag(1)),
        Err(EquipRefusal::Level { needs: 10 })
    );
    assert_eq!(
        t.registry.equip(SessionId(1), bag(2)),
        Err(EquipRefusal::WrongType)
    );
    assert_eq!(
        t.registry.equip(SessionId(1), bag(3)),
        Err(EquipRefusal::NoPlace)
    );
    assert_eq!(
        t.registry.equip(SessionId(1), bag(40)),
        Err(EquipRefusal::NoItem)
    );
    assert_eq!(t.registry.inventory(SessionId(1)), Some(&before));
    // The sword is the class's: it equips.
    assert!(t.registry.equip(SessionId(1), bag(4)).is_ok());
    // An unequip of a piece not bound, and of one in no class slot.
    assert_eq!(
        t.registry.unequip(SessionId(1), bag(0)),
        Err(EquipRefusal::NotBound)
    );
    assert_eq!(
        t.registry.unequip_and_remove(SessionId(1), bag(0)),
        Err(EquipRefusal::NoPlace)
    );
}

#[test]
fn an_unequip_unbinds_in_place_and_a_remove_returns_the_piece_to_the_bag() {
    let mut t = harness();
    let (alice, _) = alice_and_bob(&mut t);
    t.registry.equip(SessionId(1), bag(0)).unwrap();
    let hat_slot = worn(slot_type::HAT);
    let id = t
        .registry
        .inventory(SessionId(1))
        .unwrap()
        .at_global(hat_slot)
        .unwrap()
        .item
        .id;
    // Unbound: it stays, with its id; its binding and stats go.
    let events = t.registry.unequip(SessionId(1), hat_slot).unwrap();
    let own = to(&events, 1);
    assert!(matches!(
        &own[0],
        WorldEvent::EquipmentChanged { update, bindings, stats, .. }
            if update.is_empty() && bindings == &[(slot_type::HAT, -1)] && !stats.removed.is_empty()
    ));
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(15));
    assert_eq!(
        t.registry
            .inventory(SessionId(1))
            .unwrap()
            .at_global(hat_slot)
            .unwrap()
            .item
            .id,
        id
    );
    assert!(
        t.registry
            .unbound_gear(SessionId(1))
            .unwrap()
            .contains(&slot_type::HAT)
    );
    // Equipped again where it is: bound, no move.
    let events = t.registry.equip(SessionId(1), hat_slot).unwrap();
    assert!(matches!(
        &to(&events, 1)[0],
        WorldEvent::EquipmentChanged { update, bindings, .. }
            if update.is_empty() && bindings == &[(slot_type::HAT, hat_slot)]
    ));
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(16));
    // Removed: back in the bag under a new id, the slot empty and unbound.
    let events = t
        .registry
        .unequip_and_remove(SessionId(1), hat_slot)
        .unwrap();
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    assert!(inventory.at_global(hat_slot).is_none());
    let back = inventory.at_global(bag(0)).unwrap();
    assert_eq!(back.item.prefab, HAT);
    assert_ne!(back.item.id, id);
    assert!(matches!(
        &to(&events, 1)[0],
        WorldEvent::EquipmentChanged { player, bindings, .. }
            if *player == alice && bindings == &[(slot_type::HAT, -1)]
    ));
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(15));
}

#[test]
fn a_full_bag_keeps_the_piece_worn() {
    let mut t = harness();
    let (_, alice) = alice_and_bob(&mut t);
    t.registry.equip(SessionId(1), bag(0)).unwrap();
    let size = t
        .registry
        .inventory(SessionId(1))
        .unwrap()
        .container(ContainerKind::Adventure)
        .unwrap()
        .len();
    let fill: Vec<ItemStack> = (0..size).map(|_| ItemStack::new(HAT, 1)).collect();
    t.registry
        .grant_items(&mut t.store, alice, &fill, &[])
        .unwrap();
    assert_eq!(
        t.registry
            .unequip_and_remove(SessionId(1), worn(slot_type::HAT)),
        Err(EquipRefusal::Inventory(InventoryRefusal::NoRoom))
    );
    assert!(
        t.registry
            .inventory(SessionId(1))
            .unwrap()
            .at_global(worn(slot_type::HAT))
            .is_some()
    );
}

/// A player with better gear deals more (docs/gear-plan.md step 12): the knight's basic attack on
/// a mob, before and after an axe that rolls physical damage, by the client's formula.
#[test]
fn better_gear_deals_more_damage() {
    use trove_content::tables::DamageInfo;
    use trove_world::Strike;
    use trove_world::combat::{PHYSICAL_DAMAGE, damage_dealt, damage_taken};

    let mut t = harness();
    let (_, alice) = alice_and_bob(&mut t);
    let knight = DamageInfo {
        flat: 150,
        damage_type: 0,
        factor: 4.55,
        critical: 1.0,
        ..DamageInfo::DEFAULT
    };
    let now = std::time::Instant::now();
    let dealt = |t: &mut Harness| -> f64 {
        t.registry
            .spawn_mobs(SessionId(1), mob("fae", 100_000.0), 1, now)
            .unwrap();
        let outcome = t
            .registry
            .strike(SessionId(1), Strike::Ability, Some(&knight), now, &|_| true)
            .unwrap();
        outcome
            .events
            .iter()
            .filter(|o| o.to == SessionId(1))
            .find_map(|o| match o.event {
                WorldEvent::MobHit { amount, .. } => Some(amount),
                _ => None,
            })
            .expect("a hit")
    };
    // No physical damage, no critical chance: the flat 150.
    assert_eq!(dealt(&mut t), 150.0);
    let def = t.registry.content().items.get(AXE).unwrap().clone();
    let axe = roll(&def, item_rarity::COMMON, 0, 5, &tuning().gear).unwrap();
    t.registry
        .grant_items(
            &mut t.store,
            alice,
            &[ItemStack::new(AXE, 1).with_data(ItemData::Gear(axe))],
            &[],
        )
        .unwrap();
    t.registry.equip(SessionId(1), bag(1)).unwrap();
    let sheet = t.registry.stats(SessionId(1)).unwrap();
    let physical = sheet.value(PHYSICAL_DAMAGE);
    assert!(physical > 0.0, "the axe adds physical damage");
    let stats = trove_world::combat::CombatStats::of(sheet);
    let expected = damage_taken(
        &damage_dealt(Some(&stats), &knight, 100_000, &mut || 0.99),
        Some(&stats),
        None,
    );
    let after = dealt(&mut t);
    #[allow(clippy::cast_precision_loss)]
    let expected = expected as f64;
    assert_eq!(after, expected);
    assert!(after > 150.0);
}

/// On 103-457, as the forges' install figures are: the Loot Collector gives what the official
/// server gave for each captured item, a mold first for a 3-star Uncommon bow with troved's tag,
/// and the item facts its design rests on hold (lc/design-lc-final.md sections 4 and 5).
#[test]
fn the_loot_collector_gives_what_the_install_says() {
    use item_rarity::{COMMON, LEGENDARY, UNCOMMON};
    use item_type::{FACE, HAT, WEAPON_BOW, WEAPON_MELEE, WEAPON_STAFF};
    use trove_content::fingerprint::{MANIFEST_FILE_NAME, read_manifest_version};
    use trove_content::tables::{DeconstructBook, upgrade_station};
    use trove_content::{Install, binfab};
    use trove_world::inventory::{GearData, GemData};

    let Some(root) = crate::common::install_root() else {
        return;
    };
    let version = read_manifest_version(&root.join(MANIFEST_FILE_NAME)).unwrap();
    if version != "STABLE-103-457-A-339204" {
        return;
    }
    let install = Install::open(&root).unwrap();
    let items = ItemCatalog::load(&install).unwrap();
    let book = DeconstructBook::load(&install).unwrap();
    let piece = |kind, rarity, level| {
        let def = items
            .items
            .iter()
            .find(|d| d.item_type == kind && d.gear.is_some());
        let gear = GearData {
            rarity,
            level,
            ..GearData::default()
        };
        (def.unwrap(), ItemData::Gear(gear))
    };
    let gem = |path| {
        let def = items.get(path).unwrap();
        let tier = def.gem.as_ref().unwrap().tier;
        let level = 1;
        (
            def,
            ItemData::Gem(GemData {
                tier,
                level,
                ..GemData::default()
            }),
        )
    };
    let plain = |path| (items.get(path).unwrap(), ItemData::Plain);
    let flux = "item/crafting/flux";
    let block = "item/crafting/gearcrafting/block_element";
    let mold = "item/crafting/gearcrafting/mold_weapon_bow";
    let banner = "item/crafting/delvebanner/banner_flag_fae_wings_001";
    for ((def, data), given) in [
        (piece(WEAPON_MELEE, COMMON, 0), vec![(flux, 1)]),
        (piece(FACE, UNCOMMON, 0), vec![(block, 1), (flux, 5)]),
        (
            piece(WEAPON_STAFF, LEGENDARY, 0),
            vec![(block, 4), (flux, 40)],
        ),
        (piece(HAT, LEGENDARY, 2), vec![(block, 4), (flux, 60)]),
        (
            gem("item/gem/small/red_t2"),
            vec![("item/crafting/gemdust_red", 2)],
        ),
        (
            gem("item/gem/small/yellow_t8"),
            vec![("item/crafting/gemdust_yellow", 35)],
        ),
        (plain("item/fluxrock_01"), vec![(flux, 100)]),
        (plain(banner), vec![("item/food/delve/tier_01", 10)]),
        (
            piece(WEAPON_BOW, UNCOMMON, 3),
            vec![(mold, 1), (block, 1), (flux, 8)],
        ),
    ] {
        let item = trove_world::deconstruct::subject(def, &data);
        let got = book.yields(&item, upgrade_station::DECONSTRUCTOR);
        let got: Vec<_> = got.iter().map(|m| (m.prefab.as_str(), m.count)).collect();
        assert_eq!(got, given, "{}", def.path);
    }
    // The facts: a blacklisted unlocker, every gem equippable, the captured yellow gem's rarity
    // and type, and no gear prefab with tags of its own in 0xD4 field 1, which troved's tag
    // replaces.
    assert!(book.blacklisted("item/unlocker/mastery_arsenal"));
    assert!(
        items
            .items
            .iter()
            .filter(|d| d.gem.is_some())
            .all(|d| d.has(0x82))
    );
    let yellow = items.get("item/gem/small/yellow_t8").unwrap();
    assert_eq!(
        (yellow.rarity, yellow.item_type),
        (item_rarity::SHADOW1, item_type::GEM)
    );
    for def in items
        .items
        .iter()
        .filter(|d| d.gear.is_some() && d.has(0xd4))
    {
        let prefab = install
            .read(&format!("prefabs/{}.binfab", def.path))
            .unwrap();
        let entity = binfab::parse_entity(&prefab).unwrap();
        let tags = binfab::parse_sections(entity.component(0xd4).unwrap());
        let added = tags
            .root()
            .and_then(|root| root.items(1))
            .unwrap_or_default();
        assert!(added.is_empty(), "{}", def.path);
    }
}

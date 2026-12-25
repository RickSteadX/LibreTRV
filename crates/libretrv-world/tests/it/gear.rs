//! Equipping in the registry: the equip requests by the authority's rules, what they move, bind
//! and add to the stats, and what they refuse. Every value is made up.

use std::collections::BTreeMap;
use std::sync::Arc;

use libretrv_content::tables::{
    ClassGear, Equip, Gear, ItemCatalog, ItemDef, PowerRankTable, StatRoll, item_rarity, item_type,
    slot_type,
};
use libretrv_store::Store;
use libretrv_world::gear::roll;
use libretrv_world::inventory::{class_slot, gem_slot, global_slot};
use libretrv_world::{
    ClassId, ContainerKind, EquipRefusal, InventoryError, InventoryRefusal, InventoryRequest,
    ItemData, ItemStack, PlayerSeed, SessionId, WorldEvent,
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
            bound: true,
        }),
        ..ItemDef::new(path)
    }
}

/// The default class, a new player's.
fn first_class() -> ClassId {
    content().classes.default_class().unwrap()
}

/// A harness whose content has a common hat, a Shadow hat, a sword the first class wields, a bow
/// it does not and a potion. It also has the common and Shadow1 power ranks. The first class's
/// armor follows the square root of its health.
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
        armor: vec![libretrv_content::tables::ArmorStat {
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
fn alice_and_bob(t: &mut Harness) -> (libretrv_world::EntityId, libretrv_store::AccountId) {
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
fn equip_binds_and_adds_stats() {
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
fn second_piece_swaps_with_first() {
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

/// The plain moves put nothing into the class gear or the gems, as the client's crafted requests
/// would. A Shadow hat refused at level 1 is trashed and given from the Deleted list to the hat
/// slot. A potion is given from a personal chest to a gem slot. There is a swap within the class
/// gear and a sort of the gems. Each is refused, and the inventory and the stats stay as they were.
#[test]
fn plain_moves_skip_class_gear() {
    let mut t = harness();
    let (_, alice) = alice_and_bob(&mut t);
    let more = [ItemStack::new(SHADOW_HAT, 1), ItemStack::new(POTION, 3)];
    t.registry
        .grant_items(&mut t.store, alice, &more, &[])
        .unwrap();
    assert_eq!(
        t.registry.equip(SessionId(1), bag(1)),
        Err(EquipRefusal::Level { needs: 10 })
    );
    let request = |t: &mut Harness, request: InventoryRequest| {
        let now = std::time::Instant::now();
        t.registry
            .inventory_request(SessionId(1), request, now, 5_000)
    };
    let bag = ContainerKind::Adventure;
    let chest = ContainerKind::PersonalChest1;
    let trash = InventoryRequest::Trash {
        container: bag,
        at: 1,
        count: 1,
    };
    request(&mut t, trash).unwrap();
    let potions = InventoryRequest::Give {
        from: bag,
        at: 2,
        count: 3,
        to: chest,
        target: Some(0),
    };
    request(&mut t, potions).unwrap();
    let held = t.registry.inventory(SessionId(1)).unwrap().clone();
    let deleted = held.container(ContainerKind::Deleted).unwrap();
    assert_eq!(deleted.get(0).unwrap().item.prefab, SHADOW_HAT);
    let (power_rank, health) = (
        t.registry.power_rank(SessionId(1)),
        t.registry.stats(SessionId(1)).unwrap().value(2),
    );

    let block = first_class().0 as usize;
    let hat = class_slot(block, slot_type::HAT).unwrap();
    let refused = Err(InventoryError::Refused(InventoryRefusal::CannotHold));
    for crafted in [
        InventoryRequest::Give {
            from: ContainerKind::Deleted,
            at: 0,
            count: 1,
            to: ContainerKind::Class,
            target: Some(hat),
        },
        InventoryRequest::Give {
            from: chest,
            at: 0,
            count: 1,
            to: ContainerKind::Gems,
            target: gem_slot(block, 0),
        },
        InventoryRequest::Swap {
            container: ContainerKind::Class,
            from: hat + 1,
            to: hat,
            count: 1,
        },
        InventoryRequest::Sort {
            container: ContainerKind::Gems,
            first: 0,
            end: 12,
            order: Vec::new(),
        },
    ] {
        assert_eq!(request(&mut t, crafted.clone()), refused, "{crafted:?}");
    }
    assert_eq!(t.registry.inventory(SessionId(1)), Some(&held));
    assert_eq!(t.registry.power_rank(SessionId(1)), power_rank);
    assert_eq!(t.registry.stats(SessionId(1)).unwrap().value(2), health);
}

#[test]
fn unequip_unbinds_in_place() {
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
fn full_bag_keeps_piece_worn() {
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

/// A player with better gear deals more: the knight's basic attack on a mob, before and after an
/// axe that rolls physical damage, by the client's formula.
#[test]
fn better_gear_deals_more_damage() {
    use libretrv_content::tables::DamageInfo;
    use libretrv_world::Strike;
    use libretrv_world::combat::{PHYSICAL_DAMAGE, damage_dealt, damage_taken};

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
    let stats = libretrv_world::combat::CombatStats::of(sheet);
    let expected = damage_taken(
        &damage_dealt(Some(&stats), &knight, 100_000, &mut || 0.99),
        Some(&stats),
        None,
    );
    let after = dealt(&mut t);
    let expected = expected as f64;
    assert_eq!(after, expected);
    assert!(after > 150.0);
}

/// The Loot Collector gives what the official server gave for each captured item on 103-457.
#[test]
fn loot_collector_follows_install() {
    use item_rarity::{COMMON, LEGENDARY, UNCOMMON};
    use item_type::{FACE, HAT, WEAPON_BOW, WEAPON_MELEE, WEAPON_STAFF};
    use libretrv_content::fingerprint::{MANIFEST_FILE_NAME, read_manifest_version};
    use libretrv_content::tables::{DeconstructBook, upgrade_station};
    use libretrv_content::{Install, binfab};
    use libretrv_world::inventory::{GearData, GemData};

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
        (
            plain("item/crafting/decon_megachaoschest"),
            vec![("item/lootbox/chaoschest_notrade", 1500)],
        ),
        (plain(banner), vec![("item/food/delve/tier_01", 10)]),
        (
            piece(WEAPON_BOW, UNCOMMON, 3),
            vec![(mold, 1), (block, 1), (flux, 8)],
        ),
    ] {
        let item = libretrv_world::deconstruct::subject(def, &data);
        let got = book.yields(&item, upgrade_station::DECONSTRUCTOR);
        let got: Vec<_> = got.iter().map(|m| (m.prefab.as_str(), m.count)).collect();
        assert_eq!(got, given, "{}", def.path);
    }
    // The facts: a blacklisted unlocker, every gem equippable, the captured yellow gem's rarity
    // and type, and no gear prefab with tags of its own in 0xD4 field 1, which trvd's tag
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

/// What `opens` Free opens of a box at `path` give, each of its own seed. The box is as the
/// install's starter boxes are: a Free rule over the three tiers and its own three `tags`. Every
/// item the tags' tables name is a material, and the boxes are granted to a new player in the
/// hub.
fn starter_box_opens(
    path: &str,
    tags: [String; 3],
    opens: u64,
) -> Vec<libretrv_world::lootbox::Reward> {
    use libretrv_content::tables::{Lockbox, UnlockRule, lockbox_rule};
    use libretrv_world::lootbox::{Karma, LootboxBook, LootboxData};
    let base = content();
    let free = UnlockRule {
        kind: lockbox_rule::FREE,
        tiers: (0, 2),
        costs: Vec::new(),
        step: 0,
        patron: 0,
    };
    let cache = ItemDef {
        category: "Items".into(),
        stackable: true,
        lockbox: Some(Box::new(Lockbox {
            rules: vec![free],
            tiers: tags.clone(),
        })),
        ..ItemDef::new(path)
    };
    let data = LootboxData::builtin();
    let named = pool_of(data, &tags);
    let material = |path: &str| ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let others = named.iter().filter(|name| *name != path);
    let items = others.map(|path| material(path)).chain([cache]);
    let items = ItemCatalog::from_items(items.collect());
    let book = LootboxBook::load(&items, &base.gem_tiers, data);
    let lockbox = items.get(path).and_then(|def| def.lockbox.as_ref());
    assert!(book.opens(lockbox.unwrap()));
    let content = Arc::unwrap_or_clone(base)
        .with_items(items)
        .with_lootboxes(book);
    let content = Arc::new(content);
    let factory = flat_worlds(&content.blocks);
    let store = Store::open_in_memory().unwrap();
    let mut t = Harness::with_factory(store, Arc::clone(&content), Box::new(factory));
    let (account, at) = (t.account("Newcomer"), SessionId(1));
    t.registry
        .join_hub(&mut t.store, at, PlayerSeed::new(account))
        .unwrap();
    let gift = [ItemStack::new(path, u32::try_from(opens).unwrap())];
    t.registry
        .grant_items(&mut t.store, account, &gift, &[])
        .unwrap();
    let karma = &mut Karma::new();
    let mut rewards = Vec::new();
    for seed in 0..opens {
        let inventory = t.registry.inventory(at).unwrap();
        let (bag, _, slot) = inventory
            .items()
            .find(|(.., slot)| slot.item.prefab == path)
            .unwrap();
        let item = i64::try_from(slot.item.id.0).unwrap();
        let (bag, kind) = (bag.index(), lockbox_rule::FREE);
        let opened = t
            .registry
            .open_box(at, item, bag, kind, (karma, false), seed);
        let reward = opened.unwrap().into_iter().find_map(|out| match out.event {
            WorldEvent::LockboxOpened { reward, .. } => Some(reward),
            _ => None,
        });
        rewards.push(reward.unwrap_or_else(|| panic!("open {seed} refused")));
    }
    // What is left are the boxes a box gave.
    let again = rewards.iter().filter(|reward| reward.prefab == path);
    let again: u64 = again.map(|reward| u64::from(reward.count)).sum();
    assert_eq!(t.registry.inventory(at).unwrap().count_of(path), again);
    rewards
}

/// Every item the tables of data/lootboxes.yaml named `tables` can give, through `table:` rows.
fn pool_of(data: &libretrv_world::lootbox::LootboxData, tables: &[String]) -> Vec<String> {
    let (mut named, mut tables) = (Vec::new(), tables.to_vec());
    while let Some(table) = tables.pop() {
        for row in &data.tables[&table].rows {
            named.extend(row.item.clone());
            tables.extend(row.table.clone());
        }
    }
    named.sort();
    named.dedup();
    named
}

/// The New Player day-4 gift, the Starter Greater Dragon Cache: each tier of its own three tags
/// draws the Greater Dragon Cache's table, so its OPEN gives Dragon Coins, where
/// before it opened nothing.
#[test]
fn day_4_dragon_cache_opens() {
    const CACHE: &str = "item/lootbox/dragon/generic_greater_starter_notrade";
    const COIN: &str = "item/crafting/dragoncoin";
    let tags = ["common", "uncommon", "rare"]
        .map(|tier| format!("lockbox_generic_dragon_greater_starter_{tier}"));
    let rewards = starter_box_opens(CACHE, tags, 1);
    assert_eq!(rewards[0].prefab, COIN);
    assert!(rewards[0].count >= 10);
}

/// The Starter Chaos Chest opens on its own commons (Trovesaurus') and the Chaos Chest's higher
/// tiers, its commons even.
#[test]
fn starter_chaos_chest_draws_pool() {
    use libretrv_world::lootbox::LootboxData;
    const STARTER: &str = "item/lootbox/chaoschest_starter_notrade";
    let data = LootboxData::builtin();
    let commons = pool_of(data, &["chaoschest_commonitems_starter".to_owned()]);
    let higher = pool_of(
        data,
        &["uncommon", "rare"].map(|tier| format!("chaoschest_{tier}items")),
    );
    let tags = ["common", "uncommon", "rare"].map(|tier| format!("chaoschest_{tier}items_starter"));
    let rewards = starter_box_opens(STARTER, tags, 400);
    for reward in &rewards {
        let known = commons.contains(&reward.prefab) || higher.contains(&reward.prefab);
        assert!(known, "{reward:?}");
    }
    let given = |item: &&String| rewards.iter().any(|reward| reward.prefab == **item);
    let seen = commons.iter().filter(given).count();
    assert!(seen + 3 > commons.len(), "{seen} of {}", commons.len());
}

/// Every row of data/lootboxes.yaml resolves on 103-457, and the listed boxes open.
#[test]
fn builtin_lootboxes_resolve() {
    use libretrv_content::fingerprint::{MANIFEST_FILE_NAME, read_manifest_version};
    use libretrv_world::lootbox::{LootboxBook, LootboxData};

    let Some(root) = crate::common::install_root() else {
        return;
    };
    let version = read_manifest_version(&root.join(MANIFEST_FILE_NAME)).unwrap();
    if version != "STABLE-103-457-A-339204" {
        return;
    }
    let install = libretrv_content::Install::open(&root).unwrap();
    let items = ItemCatalog::load(&install).unwrap();
    let records = libretrv_content::tables::GemTiers::load(&install).unwrap();
    let data = LootboxData::builtin();
    let book = LootboxBook::load(&items, &records, data);
    for (name, table) in &data.tables {
        assert_eq!(
            book.tables().get(name),
            Some(table),
            "a row of {name} left out"
        );
    }
    // A gem tier tag's gems, dust and sparks each of its colour's elements.
    let rows = |tag: &str| book.tables().get(tag).map(|table| table.rows.len());
    assert_eq!(rows("lockbox_gems_generic_tier10_11_Mix"), Some(6 + 3 + 3));
    assert_eq!(rows("lockbox_gems_opal_tier53"), Some(3));
    let opens = |def: &&ItemDef| def.lockbox.as_ref().is_some_and(|l| book.opens(l));
    let mut open: Vec<_> = items.items.iter().filter(opens).map(|d| &d.path).collect();
    open.sort();
    let boxes = [
        "chaos_megacore",
        "chaoschest",
        "chaoschest_gold",
        "chaoschest_gold_notrade",
        "chaoschest_notrade",
        "chaoschest_starter_notrade",
        "battleroyale/bomber_greater",
        "battleroyale/bomber_greater_gold",
        "dragon/dragondiamondpouch",
        "dragon/generic_greater",
        "dragon/generic_greater_notrade",
        "dragon/generic_greater_starter_notrade",
        "gems/booster",
        "gems/foci",
        "geode/crystal_greater",
        "geode/crystal_greater_gold",
        "geode/crystal_greater_starter",
        "geode/geodevug_greater",
        "geode/geodevug_greater_gold",
        "giantlands",
        "giantlands_gold",
        "prestige_prime",
        "tower/forge_big",
        "tower/forge_big_notrade",
    ];
    let empowered = [
        "",
        "_stellar",
        "_crystal",
        "_mystic",
        "_club",
        "_red",
        "_red_crystal",
        "_red_mystic",
        "_blue",
        "_blue_crystal",
        "_blue_mystic",
        "_yellow",
        "_yellow_crystal",
        "_yellow_mystic",
        "_cosmic",
        "_cosmic_crystal",
        "_opal_mystic",
    ];
    let titans = [
        "spider_spikewalker",
        "caterpillar_tentacle",
        "pwny_vengeance",
        "caterpillar_hydrasnek",
        "caterpillar_hydrakken",
        "log_worldender",
        "mechquad_dreadnought",
    ];
    let colours = ["red", "blue", "yellow"];
    let tiers = (2..=12).flat_map(|tier| {
        let colours = colours.into_iter().chain(["generic"]);
        colours.map(move |colour| format!("gems/tier{tier}_{colour}"))
    });
    let dusts = ["dust", "amber"].into_iter().flat_map(|kind| {
        let colours = colours.into_iter().chain(["opal"]);
        colours.map(move |colour| format!("gems/{kind}_{colour}"))
    });
    let mut boxes: Vec<String> = boxes.map(|b| format!("item/lootbox/{b}")).to_vec();
    // The locked and cosmic gem boxes, then the boxes the captures opened.
    let others = [
        "gems/tier9_blue_key",
        "gems/tier11_opal",
        "gems/tier12_opal",
        "geode/crystal_lesser",
        "gearcrafting",
        "mining",
    ];
    let gem_boxes = tiers.chain(dusts).chain(others.map(str::to_owned));
    boxes.extend(gem_boxes.map(|b| format!("item/lootbox/{b}")));
    boxes.extend(empowered.map(|suffix| format!("item/lootbox/gems/empowered{suffix}")));
    boxes.extend(titans.map(|titan| format!("item/lootbox/tower/{titan}")));
    boxes.push("item/crafting/prism".to_owned());
    let world = "adventure/cookiephant adventure/candy adventure/isles adventure/dragonkami \
        adventure/earthdragon adventure/eggster adventure/iguana adventure/manta adventure/panda \
        adventure/phoenix adventure/spider adventure/spires_01 adventure/sushi adventure/budgie \
        adventure/shadowseve_2015 adventure/icegiant pet_qubesly_01 radiant shadow chaosvault_light \
        chaosvault_dark dailychest deal/wood deal/bronze dragon/generic_lesser dragon/generic_lesser2 \
        giantlands_lesser giantlands_resource_ashen giantlands_resource_irradiant holiday/snowfest \
        shadowseve shadowseve2017 holiday/bunfest2024 holiday/snowfest2022_rare holiday/snowfest2023_rare \
        event/july2021_random_pet event/july2022_carys_100_ucc event/july2022_chuckp_100_ucc \
        event/july2022_panatea_100_ucc event/july2022_tysorion_100_ucc";
    let carpets = (1..=6).map(|n| format!("delve_carpet_00{n}"));
    let heaps = (1..=3).map(|n| format!("gardening_packed_compost_0{n}"));
    let world = world.split_whitespace().map(str::to_owned).chain(carpets);
    let world = world.chain(heaps);
    boxes.extend(world.map(|b| format!("item/lootbox/{b}")));
    boxes.sort();
    assert_eq!(open, boxes.iter().collect::<Vec<_>>());
    // The New Player days' items: each opens, is thrown as a piñata, conveys a store product or is
    // a material.
    let schedule = libretrv_content::tables::LoginSchedule::load(&install);
    let schedule = schedule.unwrap().unwrap();
    let claims = libretrv_content::tables::Claims::load(&install).unwrap();
    let pinatas = data.pinatas.tags.values();
    let thrown: Vec<&String> = pinatas.flat_map(|rolls| &rolls.items).collect();
    let material = |def: &ItemDef| ["Crafting", "Currency"].contains(&def.category.as_str());
    let does = |path: &&String| {
        let def = items.get(path);
        let useful = def.is_some_and(|def| def.store_item.is_some() || material(def));
        open.contains(path) || thrown.contains(path) || useful
    };
    let keys = schedule.days.iter().chain(&schedule.patron);
    let given = keys.flat_map(|key| &claims.get(key).unwrap().items);
    let duds: Vec<_> = given
        .map(|(path, _)| path)
        .filter(|path| !does(path))
        .collect();
    assert!(duds.is_empty(), "{duds:?}");
}

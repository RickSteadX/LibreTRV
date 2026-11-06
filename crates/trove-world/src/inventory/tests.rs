//! The inventory's rules, one test each (docs/research/gear-inventory.md sections 2 and 3), on
//! made-up items.

use std::time::{Duration, Instant};

use trove_content::tables::{Equip, ItemCatalog, ItemDef, item_rarity, item_type, slot_type};

use super::*;

/// A crafting material that stacks.
const ORE: &str = "item/zq_ore";
/// A consumable that stacks.
const POTION: &str = "item/zq_potion";
/// Another consumable that stacks.
const SCROLL: &str = "item/zq_scroll";
/// A Shadow hat, which does not stack.
const HAT: &str = "equipment/zq_hat";
/// An epic ring.
const RING: &str = "equipment/zq_ring";
/// A block.
const BLOCK: &str = "placeable/zq_block";
/// A geode companion of no rarity.
const COMPANION: &str = "item/zq_companion";
/// An ability, which belongs on the bar.
const ABILITY: &str = "abilities/zq_ability";

fn def(path: &str, category: &str, stackable: bool) -> ItemDef {
    ItemDef {
        category: category.into(),
        stackable,
        ..ItemDef::new(path)
    }
}

fn equip(slot: i64) -> Option<Equip> {
    Some(Equip {
        slot_type: slot,
        modifiers: Vec::new(),
        power_rank_key: 0,
        class: -1,
    })
}

fn catalog() -> ItemCatalog {
    ItemCatalog::from_items(vec![
        def(ORE, "Crafting", true),
        def(POTION, "Items", true),
        def(SCROLL, "Items", true),
        ItemDef {
            rarity: item_rarity::SHADOW1,
            item_type: item_type::HAT,
            equip: equip(slot_type::HAT),
            ..def(HAT, "Equipment", false)
        },
        ItemDef {
            rarity: item_rarity::EPIC,
            item_type: item_type::RING_MAX_HEALTH,
            equip: equip(slot_type::RING),
            ..def(RING, "Equipment", false)
        },
        def(BLOCK, "Blocks", true),
        ItemDef {
            item_type: item_type::GEODE_COMPANION,
            equip: equip(slot_type::NONE),
            ..def(COMPANION, "Items", false)
        },
        def(ABILITY, "Abilities", false),
    ])
}

fn ids() -> EntityIds {
    EntityIds::new(100)
}

/// A small bag, build bag, currency bag, first chest and Deleted list.
fn small() -> Inventory {
    Inventory::empty()
        .with(Container::new(ContainerKind::Adventure, 6))
        .with(Container::new(ContainerKind::Build, 4))
        .with(Container::new(ContainerKind::Currency, 4))
        .with(Container::new(ContainerKind::PersonalChest1, 4))
        .with(Container::new(ContainerKind::Deleted, 3))
}

/// Puts `count` of `prefab` at `at` of `kind` under a fresh id, and returns the id.
fn put(
    inventory: &mut Inventory,
    kind: ContainerKind,
    at: usize,
    prefab: &str,
    count: u32,
    ids: &EntityIds,
) -> EntityId {
    let id = ids.next();
    inventory.container_mut(kind).unwrap().put(
        at,
        Some(Slot {
            item: Item {
                id,
                prefab: prefab.into(),
                data: ItemData::Plain,
                locked: None,
                decay: Vec::new(),
            },
            count,
        }),
    );
    id
}

/// The id and count at `at` of `kind`.
fn at(inventory: &Inventory, kind: ContainerKind, at: usize) -> Option<(EntityId, u32)> {
    inventory
        .container(kind)
        .unwrap()
        .get(at)
        .map(|slot| (slot.item.id, slot.count))
}

/// The slots `change` names for `kind`.
fn named(update: &InventoryUpdate, kind: ContainerKind) -> Vec<usize> {
    update
        .changes
        .iter()
        .filter(|change| change.container == kind)
        .flat_map(|change| change.slots.iter().map(|(at, _)| *at))
        .collect()
}

const BAG: ContainerKind = ContainerKind::Adventure;
const CHEST: ContainerKind = ContainerKind::PersonalChest1;

#[test]
fn the_standard_layout_has_every_container_but_the_bar() {
    let inventory = Inventory::new();
    let sizes: Vec<(ContainerKind, usize)> = inventory
        .containers()
        .map(|container| (container.kind(), container.len()))
        .collect();
    assert_eq!(sizes.len(), ContainerKind::ALL.len() - 1);
    assert!(inventory.container(ContainerKind::Bar).is_none());
    assert_eq!(inventory.container(BAG).unwrap().len(), 150);
    assert_eq!(
        inventory.container(ContainerKind::Geode).unwrap().len(),
        150
    );
    assert_eq!(
        inventory.container(ContainerKind::Class).unwrap().len(),
        108
    );
    assert_eq!(inventory.container(ContainerKind::Gems).unwrap().len(), 216);
    assert_eq!(
        inventory.container(ContainerKind::Deleted).unwrap().len(),
        100
    );
    for chest in ContainerKind::PERSONAL_CHESTS {
        let chest = inventory.container(chest).unwrap();
        assert_eq!(chest.len(), 50);
        assert!(chest.is_open(), "every personal chest open (decision 1)");
    }
    assert_eq!(
        inventory.quick_slots().of(QuickSlotMode::Adventure),
        [-1, -1]
    );
    assert_eq!(inventory.quick_slots().of(QuickSlotMode::Build).len(), 8);
    assert!(inventory.quick_slots().of(QuickSlotMode::Pvp).is_empty());
    assert_eq!(
        inventory.quick_slots().of(QuickSlotMode::Discovery).len(),
        3
    );
}

#[test]
fn global_slots_class_slots_and_gem_slots() {
    for (kind, first) in [
        (BAG, 0),
        (ContainerKind::Build, 200),
        (ContainerKind::Bar, 400),
        (ContainerKind::Class, 700),
        (ContainerKind::Currency, 1000),
        (ContainerKind::Geode, 1600),
        (ContainerKind::Discovery, 1900),
        (ContainerKind::Modules, 2100),
    ] {
        assert_eq!(global_slot(kind, 0), Some(first));
        assert_eq!(resolve_global(first + 5), Some((kind, 5)));
    }
    assert_eq!(global_slot(BAG, 200), None, "past the bag's range");
    assert_eq!(global_slot(CHEST, 0), None, "chests have no global slots");
    assert_eq!(resolve_global(2200), None);
    assert_eq!(resolve_global(-1), None);
    // The adventurer (class 9): hat, face, ring and weapon at 754 to 757, as the stub unequips them.
    let adventurer = 9;
    let globals: Vec<i64> = [
        slot_type::HAT,
        slot_type::FACE,
        slot_type::RING,
        slot_type::WEAPON,
    ]
    .into_iter()
    .map(|t| global_slot(ContainerKind::Class, class_slot(adventurer, t).unwrap()).unwrap())
    .collect();
    assert_eq!(globals, [754, 755, 756, 757]);
    assert_eq!(class_slot(0, slot_type::PVP_BANNER), Some(4));
    assert_eq!(class_slot(0, slot_type::EDIBLE), Some(5));
    assert_eq!(class_slot(0, slot_type::MOUNT), None);
    assert_eq!(class_slot(CLASS_COUNT, slot_type::HAT), None);
    assert_eq!(gem_slot(2, 11), Some(35));
    assert_eq!(gem_slot(2, 12), None);
    assert_eq!(gem_slot_id(2, 5), Some(0x2_0005));
    assert_eq!(ContainerKind::from_index(203), Some(BAG));
    assert_eq!(
        ContainerKind::from_index(1047),
        Some(ContainerKind::PersonalChest6)
    );
    assert_eq!(ContainerKind::from_index(8), None);
}

#[test]
fn a_whole_stack_moved_to_an_empty_slot_keeps_its_entity_and_its_quick_slot() {
    // S1's and the hub's moves: the destination is given the entity, the source emptied, and a
    // quick slot naming the source follows it.
    let (items, ids) = (catalog(), ids());
    let mut inventory = small();
    let potion = put(&mut inventory, BAG, 0, POTION, 5, &ids);
    inventory
        .set_quick_slot(QuickSlotMode::Adventure, 1, 0)
        .unwrap();
    let update = inventory.swap_within(BAG, 0, 3, 5, &items, &ids).unwrap();
    assert_eq!(at(&inventory, BAG, 3), Some((potion, 5)));
    assert_eq!(at(&inventory, BAG, 0), None);
    assert_eq!(named(&update, BAG), [0, 3]);
    assert_eq!(
        update.quick_slots,
        [QuickSlotChange {
            mode: QuickSlotMode::Adventure,
            index: 1,
            global: 3
        }]
    );
    assert_eq!(
        inventory.quick_slots().of(QuickSlotMode::Adventure),
        [-1, 3]
    );
}

#[test]
fn part_of_a_stack_splits_into_a_new_entity() {
    let (items, ids) = (catalog(), ids());
    let mut inventory = small();
    let potion = put(&mut inventory, BAG, 0, POTION, 5, &ids);
    inventory.swap_within(BAG, 0, 2, 2, &items, &ids).unwrap();
    assert_eq!(at(&inventory, BAG, 0), Some((potion, 3)));
    let (clone, count) = at(&inventory, BAG, 2).unwrap();
    assert_eq!(count, 2);
    assert!(clone > potion, "a clone under a new id");
}

#[test]
fn a_stack_onto_the_same_item_merges_into_the_targets_entity() {
    let (items, ids) = (catalog(), ids());
    let mut inventory = small();
    let first = put(&mut inventory, BAG, 0, POTION, 5, &ids);
    let second = put(&mut inventory, BAG, 1, POTION, 4, &ids);
    // Part of it, then the rest: the whole of a stack onto a filled slot merges too.
    inventory.swap_within(BAG, 0, 1, 2, &items, &ids).unwrap();
    assert_eq!(at(&inventory, BAG, 1), Some((second, 6)));
    assert_eq!(at(&inventory, BAG, 0), Some((first, 3)));
    let update = inventory.swap_within(BAG, 0, 1, 3, &items, &ids).unwrap();
    assert_eq!(at(&inventory, BAG, 1), Some((second, 9)));
    assert_eq!(at(&inventory, BAG, 0), None);
    assert!(update.quick_slots.is_empty());
}

#[test]
fn anything_else_swaps_the_two_slots() {
    let (items, ids) = (catalog(), ids());
    // Another item: both keep their entities, and their quick slots trade places.
    let mut inventory = small();
    let potion = put(&mut inventory, BAG, 0, POTION, 5, &ids);
    let scroll = put(&mut inventory, BAG, 1, SCROLL, 2, &ids);
    inventory
        .set_quick_slot(QuickSlotMode::Adventure, 0, 0)
        .unwrap();
    inventory
        .set_quick_slot(QuickSlotMode::Adventure, 1, 1)
        .unwrap();
    let update = inventory.swap_within(BAG, 0, 1, 1, &items, &ids).unwrap();
    assert_eq!(at(&inventory, BAG, 0), Some((scroll, 2)));
    assert_eq!(at(&inventory, BAG, 1), Some((potion, 5)));
    assert_eq!(inventory.quick_slots().of(QuickSlotMode::Adventure), [1, 0]);
    assert_eq!(update.quick_slots.len(), 2);
    // The same item without room: a swap.
    let mut inventory = small();
    let full = put(&mut inventory, BAG, 0, POTION, 9_999, &ids);
    let some = put(&mut inventory, BAG, 1, POTION, 3, &ids);
    inventory.swap_within(BAG, 1, 0, 2, &items, &ids).unwrap();
    assert_eq!(at(&inventory, BAG, 0), Some((some, 3)));
    assert_eq!(at(&inventory, BAG, 1), Some((full, 9_999)));
    // The same item that does not stack: a swap.
    let mut inventory = small();
    let hat = put(&mut inventory, BAG, 0, HAT, 1, &ids);
    let other = put(&mut inventory, BAG, 1, HAT, 1, &ids);
    inventory.swap_within(BAG, 0, 1, 1, &items, &ids).unwrap();
    assert_eq!(at(&inventory, BAG, 0), Some((other, 1)));
    assert_eq!(at(&inventory, BAG, 1), Some((hat, 1)));
    // More than the stack: a swap, the whole stack moving.
    let mut inventory = small();
    let potion = put(&mut inventory, BAG, 0, POTION, 2, &ids);
    inventory.swap_within(BAG, 0, 4, 7, &items, &ids).unwrap();
    assert_eq!(at(&inventory, BAG, 4), Some((potion, 2)));
    // An empty source: the destination's item comes over.
    inventory.swap_within(BAG, 0, 4, 1, &items, &ids).unwrap();
    assert_eq!(at(&inventory, BAG, 0), Some((potion, 2)));
}

#[test]
fn swaps_need_a_count_valid_slots_and_access() {
    let (items, ids) = (catalog(), ids());
    let mut inventory = small();
    put(&mut inventory, BAG, 0, POTION, 5, &ids);
    let before = inventory.clone();
    assert_eq!(
        inventory.swap_within(BAG, 0, 1, 0, &items, &ids),
        Err(InventoryRefusal::BadCount)
    );
    assert_eq!(
        inventory.swap_within(BAG, 0, 6, 1, &items, &ids),
        Err(InventoryRefusal::InvalidSlot)
    );
    assert_eq!(
        inventory.swap_within(ContainerKind::Geode, 0, 1, 1, &items, &ids),
        Err(InventoryRefusal::NoContainer)
    );
    inventory.container_mut(BAG).unwrap().set_open(false);
    assert_eq!(
        inventory.swap_within(BAG, 0, 1, 1, &items, &ids),
        Err(InventoryRefusal::NoAccess)
    );
    inventory.container_mut(BAG).unwrap().set_open(true);
    assert_eq!(inventory, before);
}

#[test]
fn giving_from_a_chest_to_the_bag_makes_a_new_entity_where_it_goes() {
    // S1: GiveTo from the first personal chest to the bag with target slot −1 emptied the chest
    // slot and filled the first free bag slot with a new entity of the item.
    let (items, ids) = (catalog(), ids());
    let mut inventory = small();
    put(&mut inventory, BAG, 0, SCROLL, 1, &ids);
    let hat = put(&mut inventory, CHEST, 2, HAT, 1, &ids);
    let update = inventory
        .give_to(CHEST, 2, 1, BAG, None, &items, &ids)
        .unwrap();
    assert_eq!(at(&inventory, CHEST, 2), None);
    let (clone, count) = at(&inventory, BAG, 1).unwrap();
    assert_eq!(count, 1);
    assert_ne!(clone, hat);
    assert_eq!(named(&update, CHEST), [2]);
    assert_eq!(named(&update, BAG), [1]);
}

#[test]
fn giving_stacks_onto_the_same_item_first() {
    let (items, ids) = (catalog(), ids());
    let mut inventory = small();
    put(&mut inventory, CHEST, 0, POTION, 10, &ids);
    put(&mut inventory, BAG, 0, SCROLL, 1, &ids);
    let stack = put(&mut inventory, BAG, 3, POTION, 4, &ids);
    let update = inventory
        .give_to(CHEST, 0, 6, BAG, None, &items, &ids)
        .unwrap();
    assert_eq!(at(&inventory, BAG, 3), Some((stack, 10)));
    assert_eq!(
        at(&inventory, CHEST, 0).map(|(_, n)| n),
        Some(4),
        "the rest stays"
    );
    assert_eq!(named(&update, BAG), [3]);
    // To a named slot: onto the same item it merges, onto another it is refused.
    inventory
        .give_to(CHEST, 0, 1, BAG, Some(3), &items, &ids)
        .unwrap();
    assert_eq!(at(&inventory, BAG, 3), Some((stack, 11)));
    assert_eq!(
        inventory.give_to(CHEST, 0, 1, BAG, Some(0), &items, &ids),
        Err(InventoryRefusal::BadCount)
    );
    let before = at(&inventory, CHEST, 0);
    inventory
        .give_to(CHEST, 0, 1, BAG, Some(5), &items, &ids)
        .unwrap();
    assert_eq!(at(&inventory, BAG, 5).map(|(_, n)| n), Some(1));
    assert_eq!(
        at(&inventory, CHEST, 0).map(|(_, n)| n),
        before.map(|(_, n)| n - 1)
    );
}

#[test]
fn giving_follows_the_containers_rules() {
    let (items, ids) = (catalog(), ids());
    let mut inventory = small();
    put(&mut inventory, BAG, 0, POTION, 3, &ids);
    put(&mut inventory, BAG, 1, ORE, 3, &ids);
    put(&mut inventory, CHEST, 0, BLOCK, 3, &ids);
    let before = inventory.clone();
    // The source must hold the count.
    assert_eq!(
        inventory.give_to(BAG, 2, 1, CHEST, None, &items, &ids),
        Err(InventoryRefusal::NoItem)
    );
    assert_eq!(
        inventory.give_to(BAG, 0, 4, CHEST, None, &items, &ids),
        Err(InventoryRefusal::BadCount)
    );
    assert_eq!(
        inventory.give_to(BAG, 0, 0, CHEST, None, &items, &ids),
        Err(InventoryRefusal::BadCount)
    );
    // A block belongs in the build bag, not the bag; a potion is not a crafting material.
    assert_eq!(
        inventory.give_to(CHEST, 0, 1, BAG, None, &items, &ids),
        Err(InventoryRefusal::CannotHold)
    );
    assert_eq!(
        inventory.give_to(BAG, 0, 1, ContainerKind::Currency, None, &items, &ids),
        Err(InventoryRefusal::CannotHold)
    );
    // Between bags only crafting materials go, from the bag to the currency bag.
    assert_eq!(
        inventory.give_to(BAG, 0, 1, ContainerKind::Build, None, &items, &ids),
        Err(InventoryRefusal::CannotHold)
    );
    assert_eq!(
        inventory.give_to(BAG, 0, 1, BAG, None, &items, &ids),
        Err(InventoryRefusal::CannotHold)
    );
    inventory.container_mut(CHEST).unwrap().set_open(false);
    assert_eq!(
        inventory.give_to(BAG, 0, 1, CHEST, None, &items, &ids),
        Err(InventoryRefusal::NoAccess)
    );
    inventory.container_mut(CHEST).unwrap().set_open(true);
    assert_eq!(inventory, before);
    inventory
        .give_to(BAG, 1, 2, ContainerKind::Currency, None, &items, &ids)
        .unwrap();
    assert_eq!(inventory.count_of(ORE), 3);
    assert_eq!(
        at(&inventory, ContainerKind::Currency, 0).map(|(_, n)| n),
        Some(2)
    );
    inventory
        .give_to(CHEST, 0, 3, ContainerKind::Build, None, &items, &ids)
        .unwrap();
    assert_eq!(at(&inventory, CHEST, 0), None);
    // No room in a full chest.
    for slot in 0..4 {
        put(&mut inventory, CHEST, slot, SCROLL, 1, &ids);
    }
    assert_eq!(
        inventory.give_to(BAG, 0, 1, CHEST, None, &items, &ids),
        Err(InventoryRefusal::NoRoom)
    );
}

#[test]
fn adding_puts_an_item_where_its_category_says_stacking_first() {
    let (items, ids) = (catalog(), ids());
    let mut inventory = small();
    put(&mut inventory, BAG, 0, SCROLL, 1, &ids);
    let stack = put(&mut inventory, BAG, 2, POTION, 9_000, &ids);
    // 500 joins the stack with room.
    let update = inventory
        .add(&ItemStack::new(POTION, 500), &items, &ids, 0)
        .unwrap();
    assert_eq!(at(&inventory, BAG, 2), Some((stack, 9_500)));
    assert_eq!(named(&update, BAG), [2]);
    // 800 does not fit there whole, so it takes the first empty slot as a new entity.
    inventory
        .add(&ItemStack::new(POTION, 800), &items, &ids, 0)
        .unwrap();
    assert_eq!(at(&inventory, BAG, 1).map(|(_, n)| n), Some(800));
    assert_eq!(at(&inventory, BAG, 2), Some((stack, 9_500)));
    // Two stacks and a part: the part onto a stack with room, each whole stack a slot.
    let update = inventory
        .add(&ItemStack::new(POTION, 2 * 9_999 + 100), &items, &ids, 0)
        .unwrap();
    assert_eq!(at(&inventory, BAG, 1).map(|(_, n)| n), Some(900));
    assert_eq!(at(&inventory, BAG, 3).map(|(_, n)| n), Some(9_999));
    assert_eq!(at(&inventory, BAG, 4).map(|(_, n)| n), Some(9_999));
    assert_ne!(
        at(&inventory, BAG, 3).unwrap().0,
        at(&inventory, BAG, 4).unwrap().0
    );
    assert_eq!(named(&update, BAG), [1, 3, 4]);
    // Blocks to the build bag, materials to the currency bag.
    inventory
        .add(&ItemStack::new(BLOCK, 7), &items, &ids, 0)
        .unwrap();
    assert_eq!(
        at(&inventory, ContainerKind::Build, 0).map(|(_, n)| n),
        Some(7)
    );
    inventory
        .add(&ItemStack::new(ORE, 7), &items, &ids, 0)
        .unwrap();
    assert_eq!(
        at(&inventory, ContainerKind::Currency, 0).map(|(_, n)| n),
        Some(7)
    );
}

#[test]
fn adding_is_all_or_nothing() {
    let (items, ids) = (catalog(), ids());
    let mut inventory = small();
    for slot in 0..5 {
        put(&mut inventory, BAG, slot, SCROLL, 1, &ids);
    }
    let before = inventory.clone();
    assert_eq!(
        inventory.add(&ItemStack::new(POTION, 2 * 9_999), &items, &ids, 0),
        Err(InventoryRefusal::NoRoom)
    );
    assert_eq!(
        inventory.add(&ItemStack::new("item/zq_unknown", 1), &items, &ids, 0),
        Err(InventoryRefusal::UnknownItem)
    );
    assert_eq!(
        inventory.add(&ItemStack::new(ABILITY, 1), &items, &ids, 0),
        Err(InventoryRefusal::NoContainer),
        "an ability belongs on the bar"
    );
    assert_eq!(
        inventory.add(&ItemStack::new(POTION, 0), &items, &ids, 0),
        Err(InventoryRefusal::BadCount)
    );
    assert_eq!(inventory, before);
    inventory
        .add(&ItemStack::new(POTION, 9_999), &items, &ids, 0)
        .unwrap();
    assert_eq!(at(&inventory, BAG, 5).map(|(_, n)| n), Some(9_999));
}

#[test]
fn trashing_keeps_valuable_gear_in_the_deleted_list() {
    let (items, ids) = (catalog(), ids());
    let deleted = ContainerKind::Deleted;
    let mut inventory = small();
    put(&mut inventory, BAG, 0, POTION, 5, &ids);
    let hat = put(&mut inventory, BAG, 1, HAT, 1, &ids);
    put(&mut inventory, BAG, 2, RING, 1, &ids);
    put(&mut inventory, BAG, 3, COMPANION, 1, &ids);
    // A potion goes for good, part of it or all.
    let update = inventory.trash(BAG, 0, 2, &items, &ids, 1_000).unwrap();
    assert_eq!(at(&inventory, BAG, 0).map(|(_, n)| n), Some(3));
    assert_eq!(named(&update, deleted), Vec::<usize>::new());
    // A Shadow hat waits there as a new entity, with when and why.
    let update = inventory.trash(BAG, 1, 1, &items, &ids, 2_000).unwrap();
    assert_eq!(at(&inventory, BAG, 1), None);
    let (kept, count) = at(&inventory, deleted, 0).unwrap();
    assert!(kept != hat && count == 1);
    assert_eq!(
        inventory.container(deleted).unwrap().trashed(0),
        Some(Trashed {
            at: 2_000,
            reason: TRASH_REASON
        })
    );
    assert_eq!(named(&update, deleted), [0]);
    assert_eq!(named(&update, BAG), [1]);
    // The change carries the note, which the delta and the store take.
    let change = update
        .changes
        .iter()
        .find(|change| change.container == deleted)
        .unwrap();
    assert_eq!(
        change.trashed,
        [(
            0,
            Trashed {
                at: 2_000,
                reason: TRASH_REASON
            }
        )]
    );
    // An epic ring is not kept; a geode companion is, whatever its rarity.
    inventory.trash(BAG, 2, 1, &items, &ids, 3_000).unwrap();
    assert_eq!(at(&inventory, deleted, 1), None);
    inventory.trash(BAG, 3, 1, &items, &ids, 3_000).unwrap();
    assert!(at(&inventory, deleted, 1).is_some());
    // From the Deleted list itself nothing is kept.
    inventory.trash(deleted, 0, 1, &items, &ids, 4_000).unwrap();
    assert_eq!(at(&inventory, deleted, 0), None);
    assert_eq!(inventory.container(deleted).unwrap().trashed(0), None);
    assert_eq!(
        inventory.trash(BAG, 1, 1, &items, &ids, 4_000),
        Err(InventoryRefusal::NoItem)
    );
    assert_eq!(
        inventory.trash(BAG, 0, 4, &items, &ids, 4_000),
        Err(InventoryRefusal::BadCount)
    );
}

#[test]
fn a_full_deleted_list_gives_up_its_lowest_rarity_or_an_old_item() {
    let (items, ids) = (catalog(), ids());
    let deleted = ContainerKind::Deleted;
    let rolled = |rarity| {
        ItemData::Gear(GearData {
            rarity,
            level: 0,
            secondaries: 0,
            rolls: Vec::new(),
            stats: Vec::new(),
            look: None,
            ..GearData::default()
        })
    };
    let trash = |inventory: &mut Inventory, rarity, now| {
        let id = ids.next();
        inventory.container_mut(BAG).unwrap().put(
            0,
            Some(Slot {
                item: Item {
                    id,
                    prefab: HAT.into(),
                    data: rolled(rarity),
                    locked: None,
                    decay: Vec::new(),
                },
                count: 1,
            }),
        );
        inventory.trash(BAG, 0, 1, &items, &ids, now).unwrap();
    };
    let rarities = |inventory: &Inventory| -> Vec<i64> {
        inventory
            .container(deleted)
            .unwrap()
            .slots()
            .iter()
            .map(|slot| match slot.as_ref().map(|slot| &slot.item.data) {
                Some(ItemData::Gear(gear)) => gear.rarity,
                _ => -1,
            })
            .collect()
    };
    let day = 24 * 3600;
    let mut inventory = small();
    trash(&mut inventory, item_rarity::SHADOW3, 0);
    trash(&mut inventory, item_rarity::SHADOW1, day);
    trash(&mut inventory, item_rarity::SHADOW1, 2 * day);
    // Full: within a week the oldest of the lowest rarity goes, here the second.
    trash(&mut inventory, item_rarity::RADIANT1, 3 * day);
    assert_eq!(
        rarities(&inventory),
        [
            item_rarity::SHADOW3,
            item_rarity::RADIANT1,
            item_rarity::SHADOW1
        ]
    );
    // Past a week since the oldest came, the oldest goes whatever its rarity.
    trash(&mut inventory, item_rarity::STELLAR1, 8 * day);
    assert_eq!(
        rarities(&inventory),
        [
            item_rarity::STELLAR1,
            item_rarity::RADIANT1,
            item_rarity::SHADOW1
        ]
    );
}

#[test]
fn sorting_orders_merges_and_closes_up() {
    let (items, ids) = (catalog(), ids());
    let start = Instant::now();
    let mut inventory = small();
    let a = put(&mut inventory, BAG, 1, POTION, 3, &ids);
    let hat = put(&mut inventory, BAG, 2, HAT, 1, &ids);
    let b = put(&mut inventory, BAG, 4, POTION, 9_998, &ids);
    let scroll = put(&mut inventory, BAG, 5, SCROLL, 2, &ids);
    inventory
        .set_quick_slot(QuickSlotMode::Adventure, 0, 5)
        .unwrap();
    // The client wants the scroll first and the hat second: the order's swaps take the scroll to
    // 0 and the hat to 1 (the first potion to 2); the merge fills the first potion stack from the
    // second (3 + 9,996), and the close-up takes what is left of it from 4 to 3.
    let update = inventory
        .sort(BAG, 0, 6, &[(0, scroll), (1, hat)], &items, start)
        .unwrap();
    let slots = |inventory: &Inventory| -> Vec<Option<(EntityId, u32)>> {
        (0..6).map(|slot| at(inventory, BAG, slot)).collect()
    };
    assert_eq!(
        slots(&inventory),
        [
            Some((scroll, 2)),
            Some((hat, 1)),
            Some((a, 9_999)),
            Some((b, 2)),
            None,
            None,
        ]
    );
    // The quick slot followed the scroll.
    assert_eq!(inventory.quick_slots().of(QuickSlotMode::Adventure)[0], 0);
    assert_eq!(named(&update, BAG), [0, 1, 2, 3, 4, 5]);
    // Within a second, nothing.
    assert_eq!(
        inventory.sort(
            BAG,
            0,
            6,
            &[(5, hat)],
            &items,
            start + Duration::from_millis(900)
        ),
        Err(InventoryRefusal::TooSoon)
    );
    // After it, an order that leaves a gap is closed up again.
    let later = start + Duration::from_millis(1_100);
    inventory
        .sort(BAG, 0, 6, &[(5, hat)], &items, later)
        .unwrap();
    assert_eq!(
        slots(&inventory),
        [
            Some((scroll, 2)),
            Some((a, 9_999)),
            Some((b, 2)),
            Some((hat, 1)),
            None,
            None,
        ]
    );
    // The range must lie inside the container and hold a slot.
    let much_later = later + Duration::from_secs(5);
    for (first, end) in [(3, 3), (4, 2), (0, 7)] {
        assert_eq!(
            inventory.sort(BAG, first, end, &[], &items, much_later),
            Err(InventoryRefusal::InvalidRange)
        );
    }
}

#[test]
fn quick_slots_name_one_index_each() {
    let (items, ids) = (catalog(), ids());
    let _ = items;
    let mut inventory = small();
    put(&mut inventory, BAG, 0, POTION, 1, &ids);
    put(&mut inventory, ContainerKind::Build, 0, BLOCK, 1, &ids);
    inventory
        .set_quick_slot(QuickSlotMode::Build, 2, 200)
        .unwrap();
    let update = inventory
        .set_quick_slot(QuickSlotMode::Build, 5, 200)
        .unwrap();
    // The same global slot leaves index 2.
    assert_eq!(inventory.quick_slots().of(QuickSlotMode::Build)[2], -1);
    assert_eq!(inventory.quick_slots().of(QuickSlotMode::Build)[5], 200);
    assert_eq!(update.quick_slots.len(), 2);
    // Other modes keep theirs.
    inventory
        .set_quick_slot(QuickSlotMode::Adventure, 0, 200)
        .unwrap();
    assert_eq!(inventory.quick_slots().of(QuickSlotMode::Build)[5], 200);
    // −1 clears; an index past the mode's or an empty slot is refused.
    inventory
        .set_quick_slot(QuickSlotMode::Build, 5, -1)
        .unwrap();
    assert_eq!(inventory.quick_slots().of(QuickSlotMode::Build)[5], -1);
    assert_eq!(
        inventory.set_quick_slot(QuickSlotMode::Adventure, 2, 0),
        Err(InventoryRefusal::InvalidSlot)
    );
    assert_eq!(
        inventory.set_quick_slot(QuickSlotMode::Pvp, 0, 0),
        Err(InventoryRefusal::InvalidSlot)
    );
    assert_eq!(
        inventory.set_quick_slot(QuickSlotMode::Adventure, 0, 3),
        Err(InventoryRefusal::NoItem)
    );
}

#[test]
fn a_change_says_which_slots_kept_their_entity() {
    let (items, ids) = (catalog(), ids());
    let mut inventory = small();
    let potion = put(&mut inventory, BAG, 0, POTION, 5, &ids);
    // A split: the source keeps its entity, the part is a new one.
    let update = inventory.swap_within(BAG, 0, 1, 2, &items, &ids).unwrap();
    let change = &update.changes[0];
    assert_eq!((change.container, change.size), (BAG, 6));
    assert_eq!(change.kept, [0]);
    // A merge: the target keeps its entity; the emptied source holds none.
    let update = inventory.swap_within(BAG, 1, 0, 2, &items, &ids).unwrap();
    assert_eq!(update.changes[0].kept, [0]);
    assert_eq!(at(&inventory, BAG, 0), Some((potion, 5)));
    // A swap: each slot holds another entity than before.
    put(&mut inventory, BAG, 3, SCROLL, 1, &ids);
    let update = inventory.swap_within(BAG, 0, 3, 5, &items, &ids).unwrap();
    assert!(update.changes[0].kept.is_empty());
    // Adding onto a stack keeps it; two adds merged: a slot the first filled is new.
    let mut first = inventory
        .add(&ItemStack::new(POTION, 1), &items, &ids, 0)
        .unwrap();
    assert_eq!(first.changes[0].kept, [3]);
    let second = inventory
        .add(&ItemStack::new(BLOCK, 1), &items, &ids, 0)
        .unwrap();
    assert!(second.changes[0].kept.is_empty());
    let third = inventory
        .add(&ItemStack::new(BLOCK, 1), &items, &ids, 0)
        .unwrap();
    assert_eq!(third.changes[0].kept, [0]);
    first.merge(second);
    first.merge(third);
    let build = first
        .changes
        .iter()
        .find(|change| change.container == ContainerKind::Build)
        .unwrap();
    assert!(
        build.kept.is_empty(),
        "new since the first of the merged changes"
    );
    assert_eq!(first.changes[0].kept, [3]);
}

#[test]
fn the_server_puts_an_item_into_an_empty_slot() {
    let ids = ids();
    let mut inventory = Inventory::new();
    let class = ContainerKind::Class;
    let weapon = class_slot(9, slot_type::WEAPON).unwrap();
    let update = inventory
        .put_new(class, weapon, &ItemStack::new("equipment/zq_bow", 1), &ids)
        .unwrap();
    assert_eq!(named(&update, class), [weapon]);
    assert!(update.changes[0].kept.is_empty());
    assert_eq!(
        inventory.put_new(class, weapon, &ItemStack::new("equipment/zq_bow", 1), &ids),
        Err(InventoryRefusal::NoRoom)
    );
    assert_eq!(
        inventory.put_new(class, 108, &ItemStack::new("equipment/zq_bow", 1), &ids),
        Err(InventoryRefusal::InvalidSlot)
    );
    assert_eq!(
        inventory.put_new(
            ContainerKind::Bar,
            0,
            &ItemStack::new("abilities/zq", 1),
            &ids
        ),
        Err(InventoryRefusal::NoContainer)
    );
}

#[test]
fn others_are_shown_the_public_containers_alone() {
    let (items, ids) = (catalog(), ids());
    let mut inventory = small();
    let mut update = inventory
        .add(&ItemStack::new(POTION, 1), &items, &ids, 0)
        .unwrap();
    update.merge(
        inventory
            .add(&ItemStack::new(BLOCK, 1), &items, &ids, 0)
            .unwrap(),
    );
    assert_eq!(named(&update, BAG), [0]);
    assert_eq!(named(&update, ContainerKind::Build), [0]);
    let others = update.for_others();
    assert_eq!(named(&others, BAG), [0]);
    assert!(named(&others, ContainerKind::Build).is_empty());
    assert_eq!(InventoryRefusal::CannotHold.code(), Some(0xD));
    assert_eq!(InventoryRefusal::TooSoon.code(), None);
}

mod properties {
    use std::collections::{BTreeMap, BTreeSet};

    use proptest::prelude::*;

    use super::*;

    /// One operation of the tests below.
    #[derive(Clone, Debug)]
    enum Op {
        Swap {
            from: usize,
            to: usize,
            count: u32,
        },
        Give {
            chest_to_bag: bool,
            at: usize,
            count: u32,
            target: Option<usize>,
        },
        Sort {
            first: usize,
            end: usize,
        },
    }

    fn op() -> impl Strategy<Value = Op> {
        prop_oneof![
            (0..6usize, 0..6usize, 0..12u32).prop_map(|(from, to, count)| Op::Swap {
                from,
                to,
                count
            }),
            (
                any::<bool>(),
                0..6usize,
                0..12u32,
                proptest::option::of(0..6usize)
            )
                .prop_map(|(chest_to_bag, at, count, target)| Op::Give {
                    chest_to_bag,
                    at,
                    count,
                    target
                }),
            (0..6usize, 0..7usize).prop_map(|(first, end)| Op::Sort { first, end }),
        ]
    }

    /// A bag and a chest, each slot holding nothing or a few of a potion, a scroll or a hat.
    fn filled() -> impl Strategy<Value = Vec<Option<(usize, u32)>>> {
        proptest::collection::vec(proptest::option::of((0..3usize, 1..9u32)), 10)
    }

    fn ids_and_counts(inventory: &Inventory) -> (BTreeMap<EntityId, u32>, BTreeMap<String, u64>) {
        let mut ids = BTreeMap::new();
        let mut counts = BTreeMap::new();
        for (_, _, slot) in inventory.items() {
            assert!(
                ids.insert(slot.item.id, slot.count).is_none(),
                "ids are unique"
            );
            *counts.entry(slot.item.prefab.clone()).or_default() += u64::from(slot.count);
        }
        (ids, counts)
    }

    proptest! {
        /// No operation creates or loses items, every id stays unique, and an item keeps its id
        /// unless the operation emptied its stack: a new id is always one the counter just drew.
        #[test]
        fn moves_keep_counts_and_ids(filled in filled(), ops in proptest::collection::vec(op(), 1..12)) {
            let (items, ids) = (catalog(), ids());
            let prefabs = [POTION, SCROLL, HAT];
            let mut inventory = Inventory::empty()
                .with(Container::new(BAG, 6))
                .with(Container::new(CHEST, 4));
            for (at, slot) in filled.into_iter().enumerate() {
                let Some((which, count)) = slot else { continue };
                let (kind, at) = if at < 6 { (BAG, at) } else { (CHEST, at - 6) };
                let count = if prefabs[which] == HAT { 1 } else { count };
                put(&mut inventory, kind, at, prefabs[which], count, &ids);
            }
            let mut now = Instant::now();
            for op in ops {
                let (before_ids, before_counts) = ids_and_counts(&inventory);
                let highest = before_ids.keys().max().copied().unwrap_or(EntityId(0));
                let result = match op {
                    Op::Swap { from, to, count } => {
                        inventory.swap_within(BAG, from, to, count, &items, &ids).map(|_| ())
                    }
                    Op::Give { chest_to_bag, at, count, target } => {
                        let (from, to) = if chest_to_bag { (CHEST, BAG) } else { (BAG, CHEST) };
                        inventory.give_to(from, at, count, to, target, &items, &ids).map(|_| ())
                    }
                    Op::Sort { first, end } => {
                        now += Duration::from_secs(2);
                        inventory.sort(BAG, first, end, &[], &items, now).map(|_| ())
                    }
                };
                let (after_ids, after_counts) = ids_and_counts(&inventory);
                prop_assert_eq!(&after_counts, &before_counts);
                if result.is_err() {
                    prop_assert_eq!(&after_ids, &before_ids);
                }
                let gone: BTreeSet<_> = before_ids.keys().filter(|id| !after_ids.contains_key(id)).collect();
                for id in gone {
                    // Its stack went whole onto another's: a merge.
                    prop_assert!(result.is_ok(), "{id} left without an operation");
                }
                for id in after_ids.keys().filter(|id| !before_ids.contains_key(id)) {
                    prop_assert!(*id > highest, "{id} is a new id from the counter");
                }
            }
        }
    }
}

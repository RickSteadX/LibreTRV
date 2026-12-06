//! Socketing gems in the registry: the client's checks redone, the move into the active class's
//! gem slot and back to the bag, the `GEM_USER_STATS` modifiers and the gem power rank told to
//! every player. Every value is made up.

use std::collections::BTreeMap;
use std::sync::Arc;

use libretrv_content::tables::{
    Gem, GemSlot, GemSlots, GemTier, GemTiers, ItemCatalog, ItemDef, Modifier, PowerRankTable,
    item_type,
};
use libretrv_store::Store;
use libretrv_world::inventory::gem_slot;
use libretrv_world::inventory::{GemData, GemRoll};
use libretrv_world::sockets::SocketRefusal;
use libretrv_world::stats::GEM_LABEL;
use libretrv_world::{
    ContainerKind, InventoryRequest, ItemData, ItemStack, PlayerSeed, SessionId, WorldEvent,
};

use crate::common::{Harness, content, flat_worlds, joined_entity, recipients, to};

const BLUE: &str = "item/gem/small/zq_blue_t3";
const RED: &str = "item/gem/small/zq_red_t3";
const SWAP: &str = "item/gem/large/zq_blue_swap_t110";
const AUGMENT: &str = "abilities/gems/zq_swap";

/// The bag's registry index (0x196, FACT).
const BAG: i64 = 203;

fn gem_def(path: &str, tier: i64, colour: i64, augments: &[&str]) -> ItemDef {
    ItemDef {
        category: "Gems".into(),
        item_type: item_type::GEM,
        gem: Some(Gem {
            tier,
            colours: vec![colour],
            class: -1,
            level: -1,
            pool: Vec::new(),
            more: Vec::new(),
            augments: augments.iter().map(|a| (*a).to_owned()).collect(),
        }),
        ..ItemDef::new(path)
    }
}

fn harness() -> Harness {
    let slot = |min_tier, max_tier, unlock_level| GemSlot {
        min_tier,
        max_tier,
        unlock_level,
        needs_unlock: false,
        colour: 1,
    };
    let tier = |keys: [i64; 5]| GemTier {
        highest_level: 10,
        stat_count: 1,
        ranges: Vec::new(),
        power_rank_keys: keys,
        ..GemTier::default()
    };
    let content = Arc::new(
        Arc::unwrap_or_clone(content())
            .with_items(ItemCatalog::from_items(vec![
                gem_def(BLUE, 3, 1, &[]),
                gem_def(RED, 3, 0, &[]),
                gem_def(SWAP, 110, 1, &[AUGMENT]),
            ]))
            .with_gem_slots(GemSlots {
                groups: vec![vec![slot(0, 99, 1), slot(0, 99, 20), slot(100, 999, 1)]],
            })
            .with_gem_tiers(GemTiers {
                tiers: BTreeMap::from([
                    (3, tier([600, 601, 602, 603, 604])),
                    (110, tier([700, 701, 702, 703, 700])),
                ]),
            })
            .with_power_ranks(PowerRankTable {
                rows: BTreeMap::from([(600, 4), (601, 1), (602, 3), (603, 9), (700, 100)]),
            }),
    );
    let factory = flat_worlds(&content.blocks);
    Harness::with_factory(Store::open_in_memory().unwrap(), content, Box::new(factory))
}

/// A gem of `tier` with one roll of 50 maximum health, its fraction 0.5 and two level steps.
fn rolled(tier: i64) -> ItemData {
    let ups = vec![0.5, -1.0, -1.0];
    let (low, high) = (40.0, 60.0);
    ItemData::Gem(GemData {
        tier,
        level: 3,
        stats: vec![Modifier {
            stat: 2,
            op: 1,
            amount: 50.0,
            label: String::new(),
            flags: Modifier::DEFAULT_FLAGS,
            depth_factor: 0.0,
            depth_mode: 0,
            added: 0.0,
        }],
        rolls: vec![GemRoll {
            stat: 2,
            op: 1,
            ups,
            low,
            high,
        }],
        steps: Vec::new(),
        karma: None,
        rarity: None,
        gain: 0.0,
    })
}

/// Alice with a blue, a red and an empowered gem in her bag's first three slots, Bob beside her;
/// her entity and her class's gem block.
fn alice_and_bob(t: &mut Harness) -> (libretrv_world::EntityId, usize) {
    let (alice, bob) = (t.account("Alice"), t.account("Bob"));
    let entity = joined_entity(
        &t.registry
            .join_hub(&mut t.store, SessionId(1), PlayerSeed::new(alice))
            .unwrap(),
        1,
    );
    t.join(2, bob);
    t.registry
        .grant_items(
            &mut t.store,
            alice,
            &[
                ItemStack::new(BLUE, 1).with_data(rolled(3)),
                ItemStack::new(RED, 1).with_data(rolled(3)),
                ItemStack::new(SWAP, 1).with_data(rolled(110)),
            ],
            &[],
        )
        .unwrap();
    let class = t
        .registry
        .instance(t.hub)
        .unwrap()
        .player(SessionId(1))
        .unwrap()
        .class;
    (entity, class.0 as usize)
}

#[test]
fn a_socketed_gem_moves_adds_its_stats_and_power_rank_and_comes_back() {
    let mut t = harness();
    let (alice, block) = alice_and_bob(&mut t);
    let before = t.registry.power_rank(SessionId(1)).unwrap();
    let health = t.registry.stats(SessionId(1)).unwrap().value(2);
    // Every player has the gems' power rank modifier, 0 without gems.
    let gem_rank = |t: &Harness| {
        t.registry
            .stats(SessionId(1))
            .unwrap()
            .modifiers()
            .values()
            .find(|m| m.label == GEM_LABEL && m.stat == 25)
            .map(|m| m.amount)
    };
    assert_eq!(gem_rank(&t), Some(0.0));

    let events = t.registry.socket_gem(SessionId(1), 0, 0, BAG).unwrap();
    assert_eq!(recipients(&events), [1, 2].into());
    let own = to(&events, 1);
    let WorldEvent::EquipmentChanged {
        player,
        update,
        bindings,
        stats,
    } = &own[0]
    else {
        panic!("no change: {own:?}");
    };
    assert_eq!((*player, bindings.is_empty()), (alice, true));
    let containers: Vec<ContainerKind> = update.changes.iter().map(|c| c.container).collect();
    assert_eq!(containers, [ContainerKind::Adventure, ContainerKind::Gems]);
    assert!(stats.added.iter().all(|(_, m)| m.label == GEM_LABEL));
    // 4 for its roll, 2 for its fraction (halfway from UpgradeMin's 1 to UpgradeMax's 3) and
    // 9 for each step (UpgradeFixed); the tier's own key, 604, the table lacks.
    let rank = 4 + 2 + 2 * 9;
    assert_eq!(gem_rank(&t), Some(rank as f32));
    assert_eq!(
        own.last(),
        Some(&WorldEvent::PowerRankChanged {
            player: alice,
            power_rank: before + rank
        })
    );
    assert_eq!(
        t.registry.stats(SessionId(1)).unwrap().value(2),
        health + 50.0
    );
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    let socketed = inventory
        .container(ContainerKind::Gems)
        .unwrap()
        .get(gem_slot(block, 0).unwrap())
        .unwrap();
    assert_eq!(socketed.item.prefab, BLUE);
    // Bob is told the change without the gem inventory's slots, which are not shown to others.
    assert!(
        matches!(&to(&events, 2)[..], [WorldEvent::EquipmentChanged { update, .. }]
        if update.changes.iter().all(|c| c.container != ContainerKind::Gems))
    );

    // Kept: back to the bag's slot 5, the stats and power rank gone.
    let id = i64::try_from(socketed.item.id.0).unwrap();
    t.registry
        .unsocket_gem(SessionId(1), 0, id, true, 5)
        .unwrap();
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(
        inventory
            .container(ContainerKind::Adventure)
            .unwrap()
            .get(5)
            .unwrap()
            .item
            .prefab,
        BLUE
    );
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(before));
    assert_eq!(gem_rank(&t), Some(0.0));
}

#[test]
fn refused_gems_change_nothing_and_a_gem_not_kept_is_destroyed() {
    let mut t = harness();
    let (_, block) = alice_and_bob(&mut t);
    let held = t.registry.inventory(SessionId(1)).unwrap().clone();
    // The red gem in a blue slot; a slot of level 20; the empowered gem in a normal slot, the
    // plain one in the empowered slot; no slot 3; an empty bag slot.
    for (index, from, refusal) in [
        (0, 1, SocketRefusal::WrongColour),
        (1, 0, SocketRefusal::SlotLocked),
        (0, 2, SocketRefusal::NeedsEmpoweredSlot),
        (2, 0, SocketRefusal::NeedsNormalSlot),
        (3, 0, SocketRefusal::NoSlot),
        (0, 9, SocketRefusal::NoGem),
    ] {
        assert_eq!(
            t.registry.socket_gem(SessionId(1), index, from, BAG),
            Err(refusal),
            "slot {index} from {from}"
        );
    }
    assert_eq!(t.registry.inventory(SessionId(1)), Some(&held));
    // The empowered gem fits the empowered slot; without keep it is destroyed.
    t.registry.socket_gem(SessionId(1), 2, 2, BAG).unwrap();
    let at = gem_slot(block, 2).unwrap();
    let gem = t
        .registry
        .inventory(SessionId(1))
        .unwrap()
        .container(ContainerKind::Gems)
        .unwrap()
        .get(at)
        .unwrap()
        .item
        .id;
    let id = i64::try_from(gem.0).unwrap();
    // Another entity's id, or another slot, takes nothing.
    assert_eq!(
        t.registry.unsocket_gem(SessionId(1), 2, id + 1, true, 5),
        Err(SocketRefusal::NoGem)
    );
    assert_eq!(
        t.registry.unsocket_gem(SessionId(1), 0, id, true, 5),
        Err(SocketRefusal::NoGem)
    );
    t.registry
        .unsocket_gem(SessionId(1), 2, id, false, -1)
        .unwrap();
    let inventory = t.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(SWAP), 0);
}

/// A socketed gem trashed from its slot (`TrashItem` on the gems) takes its stats and power rank
/// with it, as a removal does.
#[test]
fn a_gem_trashed_from_its_slot_takes_its_stats() {
    let mut t = harness();
    let (_, block) = alice_and_bob(&mut t);
    let stood = |t: &Harness| {
        let health = t.registry.stats(SessionId(1)).unwrap().value(2);
        (t.registry.power_rank(SessionId(1)), health)
    };
    let before = stood(&t);
    t.registry.socket_gem(SessionId(1), 0, 0, BAG).unwrap();
    assert_ne!(stood(&t), before);
    let trash = InventoryRequest::Trash {
        container: ContainerKind::Gems,
        at: gem_slot(block, 0).unwrap(),
        count: 1,
    };
    let now = std::time::Instant::now();
    t.registry
        .inventory_request(SessionId(1), trash, now, 0)
        .unwrap();
    assert_eq!(
        t.registry.inventory(SessionId(1)).unwrap().count_of(BLUE),
        0
    );
    assert_eq!(stood(&t), before);
}

/// An empowered gem, bound to no class (0x2D2 f2 −1), is worn once socketed
/// (`Registry::class_gems`), which the engine runs when its power is ready.
#[test]
fn an_empowered_all_class_gem_socketed_is_worn() {
    let mut t = harness();
    alice_and_bob(&mut t);
    assert!(t.registry.class_gems(SessionId(1)).is_empty());
    t.registry.socket_gem(SessionId(1), 2, 2, BAG).unwrap();
    let worn = t.registry.class_gems(SessionId(1));
    let worn: Vec<&str> = worn.iter().map(|(_, path)| path.as_str()).collect();
    assert_eq!(worn, [SWAP]);
}

//! A player's Light in the registry (light and gems design section 2): the sheet's stat 39 sums
//! every source's own modifiers, a gem dragon's Gem Gain scales its colour's gems' power rank but
//! not their Light (section 4), and a tier of level 13 or more admits only a player whose Light
//! reaches its minimum. The rows are data/gear_values.yaml's; the rest is made up.

use std::collections::BTreeMap;
use std::sync::Arc;

use trove_content::tables::{
    CollectionBonus, Equip, Gear, Gem, GemSlot, GemSlots, GemTier, GemTiers, ItemCatalog, ItemDef,
    Modifier, PowerRankTable, item_def, item_rarity, item_type, slot_type,
};
use trove_store::Store;
use trove_world::gear::roll;
use trove_world::inventory::{GemData, GemRoll, InventoryUpdate, class_slot};
use trove_world::stats::{Granted, chosen_modifiers, collection_modifiers};
use trove_world::worlds::{TierRefusal, ZoneLevel};
use trove_world::{
    ContainerKind, ItemData, ItemStack, PlayerSeed, Progress, SessionId, WorldEvent,
};

use crate::common::{Harness, content, flat_worlds, install_root, tuning};

const HAT: &str = "equipment/zq_crystal_hat";
const OPAL: &str = "item/gem/small/zq_opal_t7";

/// The bag's registry index (0x196, FACT).
const BAG: i64 = 203;

/// The cosmic gem tier's own power rank key, 100 power rank.
const GEM_KEY: i64 = 604;

fn light(amount: f32) -> Modifier {
    Modifier {
        stat: 39,
        op: 1,
        amount,
        label: String::new(),
        flags: Modifier::DEFAULT_FLAGS,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    }
}

/// A harness with a Crystal1 hat and a cosmic gem of tier 49, one cosmic gem slot.
fn harness() -> Harness {
    let hat = ItemDef {
        category: "Equipment".into(),
        rarity: item_rarity::CRYSTAL1,
        item_type: item_type::HAT,
        equip: Some(Equip {
            slot_type: slot_type::HAT,
            modifiers: Vec::new(),
            power_rank_key: 0,
            class: -1,
        }),
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
        }),
        name_key: "$prefabs_loot_hat_zq_name".into(),
        ..ItemDef::new(HAT)
    };
    let opal = ItemDef {
        category: "Gems".into(),
        item_type: item_type::GEM,
        gem: Some(Gem {
            tier: 49,
            colours: vec![5],
            class: -1,
            level: -1,
            pool: Vec::new(),
            more: Vec::new(),
            augments: Vec::new(),
        }),
        ..ItemDef::new(OPAL)
    };
    let slot = GemSlot {
        min_tier: 0,
        max_tier: 99,
        unlock_level: 1,
        needs_unlock: false,
        colour: 5,
    };
    let content = Arc::new(
        Arc::unwrap_or_clone(content())
            .with_items(ItemCatalog::from_items(vec![hat, opal]))
            .with_power_ranks(PowerRankTable {
                rows: BTreeMap::from([(GEM_KEY, 100)]),
            })
            .with_gem_slots(GemSlots {
                groups: vec![vec![slot]],
            })
            .with_gem_tiers(GemTiers {
                tiers: BTreeMap::from([(
                    49,
                    GemTier {
                        highest_level: 10,
                        stat_count: 1,
                        power_rank_keys: [0, 0, 0, 0, GEM_KEY],
                        ..GemTier::default()
                    },
                )]),
            }),
    );
    let factory = flat_worlds(&content.blocks);
    Harness::with_factory(Store::open_in_memory().unwrap(), content, Box::new(factory))
}

/// An ally chosen on the bar that gives `amount` Light under `Pet`.
fn ally(amount: f32) -> Vec<Modifier> {
    let ally = ItemDef {
        equip: Some(Equip {
            slot_type: slot_type::PET,
            modifiers: vec![light(amount)],
            power_rank_key: 0,
            class: -1,
        }),
        ..ItemDef::new("collections/pet/zq_ally")
    };
    chosen_modifiers(&ally, &PowerRankTable::default(), slot_type::PET)
}

#[test]
fn a_players_light_sums_its_gear_its_gems_and_its_ally() {
    let mut t = harness();
    let alice = t.account("Alice");
    // A Crystal1 hat at 2 stars: its official Light, 50 to 200, two fifths of the way: 110.
    let def = t.registry.content().items.get(HAT).unwrap().clone();
    let hat = roll(&def, item_rarity::CRYSTAL1, 2, 5, &tuning().gear).unwrap();
    let class = t.registry.content().classes.default_class().unwrap();
    let worn = class_slot(class.0 as usize, slot_type::HAT).unwrap();
    // At class level 20, which a Crystal piece asks for; below it the piece is unbound.
    let level = Progress {
        level: 20,
        ..Progress::START
    };
    let seed = PlayerSeed::new(alice)
        .with_progress(BTreeMap::from([(class, level)]))
        .with_chosen(ally(450.0))
        .with_starter_items(vec![(
            ContainerKind::Class,
            worn,
            ItemStack::new(HAT, 1).with_data(ItemData::Gear(hat)),
        )]);
    t.registry
        .join_hub(&mut t.store, SessionId(1), seed)
        .unwrap();
    assert_eq!(t.registry.light(SessionId(1)), Some(450 + 110));
    // A cosmic gem rolled to 40 Light, socketed from the bag.
    t.registry
        .grant_items(&mut t.store, alice, &[cosmic_gem()], &[])
        .unwrap();
    t.registry.socket_gem(SessionId(1), 0, 0, BAG).unwrap();
    assert_eq!(t.registry.light(SessionId(1)), Some(450 + 110 + 40));
    assert_eq!(t.registry.light(SessionId(9)), None);
}

/// A cosmic gem of tier 49 rolled to 40 Light.
fn cosmic_gem() -> ItemStack {
    let gem = GemData {
        tier: 49,
        level: 0,
        stats: vec![light(40.0)],
        rolls: vec![GemRoll {
            stat: 39,
            op: 1,
            ups: vec![0.5],
            low: 33.0,
            high: 44.0,
        }],
        steps: Vec::new(),
        karma: None,
        rarity: None,
        gain: 0.0,
    };
    ItemStack::new(OPAL, 1).with_data(ItemData::Gem(gem))
}

/// The Gem Gain of the gem in the first gem slot of `update`, when it changed there in place.
fn patched_gain(update: &InventoryUpdate) -> Option<f32> {
    let gems = update
        .changes
        .iter()
        .find(|c| c.container == ContainerKind::Gems)?;
    let (at, slot) = gems.slots.first()?;
    match &slot.as_ref()?.item.data {
        ItemData::Gem(gem) if gems.patched.contains(at) => Some(gem.gain),
        _ => None,
    }
}

#[test]
fn the_opal_dragon_makes_a_socketed_cosmic_gem_count_a_tenth_more_power_rank_not_light() {
    // OpalGemStatBoost 0.1 (FACT, the opal dragon's 0x2E2), here as a made-up modifier and,
    // where `TROVE_INSTALL` names one, as the install's own dragon carries it.
    let made_up = CollectionBonus {
        modifiers: vec![Modifier {
            stat: 41,
            amount: 0.1,
            flags: 0x33,
            ..light(0.0)
        }],
        power_rank_key: 0,
        power_rank_label: String::new(),
    };
    opal_dragon_counts(&made_up);
    let Some(root) = install_root() else {
        return;
    };
    let install = trove_content::Install::open(root).expect("the install opens");
    let path = "collections/mount/dragon_gemopal";
    let prefab = (install.read(&format!("prefabs/{path}.binfab"))).expect("the opal dragon");
    let def = item_def(path, &prefab).expect("an item");
    opal_dragon_counts(&def.collection_bonus.expect("its bonus"));
}

/// Earning `dragon`, the opal dragon's bonus, with a cosmic gem socketed: stat 41 of the sheet
/// is 0.1, the gem is patched in place with its Gem Gain 0.1, its 100 power rank counts 110 and
/// its Light stays.
fn opal_dragon_counts(dragon: &CollectionBonus) {
    let mut t = harness();
    let alice = t.account("Alice");
    t.registry
        .join_hub(&mut t.store, SessionId(1), PlayerSeed::new(alice))
        .unwrap();
    t.registry
        .grant_items(&mut t.store, alice, &[cosmic_gem()], &[])
        .unwrap();
    t.registry.socket_gem(SessionId(1), 0, 0, BAG).unwrap();
    let rank = t.registry.power_rank(SessionId(1)).unwrap();
    assert_eq!(t.registry.light(SessionId(1)), Some(40));
    let bonuses = collection_modifiers(dragon, &PowerRankTable::default());
    let events = t
        .registry
        .set_granted(SessionId(1), Granted::Bonuses, bonuses)
        .unwrap();
    let gains: Vec<f32> = events
        .iter()
        .filter_map(|out| match &out.event {
            WorldEvent::InventoryChanged { update, .. } => patched_gain(update),
            _ => None,
        })
        .collect();
    let sheet = t.registry.stats(SessionId(1)).unwrap();
    assert!((sheet.value(41) - 0.1).abs() < 1e-6, "{}", sheet.value(41));
    assert_eq!(gains, [0.1]);
    assert_eq!(t.registry.power_rank(SessionId(1)), Some(rank + 10));
    assert_eq!(t.registry.light(SessionId(1)), Some(40));
}

#[test]
fn uber_10_admits_a_player_at_its_power_rank_only_with_its_light() {
    let mut t = harness();
    let uber_10 = ZoneLevel::new(13).unwrap();
    // Bob's power rank without a base: what the others' bases make up to Uber 10's 15,000.
    let bob = t.account("Bob");
    let seed = PlayerSeed::new(bob).with_chosen(ally(0.0));
    t.registry
        .join_hub(&mut t.store, SessionId(1), seed)
        .unwrap();
    let base = uber_10.power_rank() - t.registry.power_rank(SessionId(1)).unwrap();
    // Half a Light short of 2,125 is refused, though it shows 2,125: the atlas compares the stat
    // unrounded. Exactly 2,125 enters (WIKI 04.2025).
    for (session, name, light) in [(2, "Alice", 2_124.5), (3, "Carol", 2_125.0)] {
        let account = t.account(name);
        let seed = PlayerSeed::new(account)
            .with_base_power_rank(base)
            .with_chosen(ally(light));
        t.registry
            .join_hub(&mut t.store, SessionId(session), seed)
            .unwrap();
        assert_eq!(t.registry.power_rank(SessionId(session)), Some(15_000));
    }
    assert_eq!(t.registry.light(SessionId(2)), Some(2_125));
    assert_eq!(
        t.registry.tier_admission(SessionId(2), uber_10),
        Err(TierRefusal::Light {
            tier: uber_10,
            needs: 2_125
        })
    );
    assert_eq!(t.registry.tier_admission(SessionId(3), uber_10), Ok(()));
    // Below level 13 the power rank alone counts: Uber 9's Geode 100 is not a tier's.
    let uber_9 = ZoneLevel::new(12).unwrap();
    let bare = t.account("Dave");
    let seed = PlayerSeed::new(bare).with_base_power_rank(base);
    t.registry
        .join_hub(&mut t.store, SessionId(4), seed)
        .unwrap();
    assert_eq!(t.registry.light(SessionId(4)), Some(0));
    assert_eq!(t.registry.tier_admission(SessionId(4), uber_9), Ok(()));
}

//! A player's stats end to end: libretrv-client logs in, and its own entity's stats component 0x0E
//! carries the base, the modifiers of its class level, its weapon and the collection bonus of a
//! dragon it earned, and the context of an owned class, from which it computes the power rank and
//! stats trvd holds; before it earned the dragon, its power rank lacked the dragon's. An admin
//! takes the weapon from its class slot, and a delta of 0x0E removes the weapon's modifiers by
//! their keys. The class levels, items and bonus are made up; the players are the synthetic
//! builder's.

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;

use libretrv_admin::results::InventoryReport;
use libretrv_admin::{AccountId, AccountRef, ContainerName, InventoryRemoveParams, Request};
use libretrv_codec::RawMessage;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::typed::Message;
use libretrv_content::tables::{
    ClassGear, CollectionBonus, Equip, Gear, ItemCatalog, ItemDef, Modifier, PowerRankTable,
    item_rarity, slot_type,
};
use libretrv_entity::{EntityView, UpdateView, Val};
use libretrv_world::WorldContent;
use libretrv_world::inventory::ContainerKind;
use libretrv_world::stats::{STAT_COUNT, Source, StatSheet, op};
use libretrvd::world::content::{COLLECTION_KINDS, PlayerBuilder, SYNTHETIC_MARK};

use support::e2e::*;
use support::*;

const GLYPH: u64 = 900_000_000_000_771;
const NAME: &str = "Zq Stats";
const EMAIL: &str = "zq.stats@example.invalid";

/// The synthetic builder's second mount: the made-up dragon.
fn dragon() -> String {
    format!("collections/mount/{SYNTHETIC_MARK}_2")
}
/// The stats component.
const STATS: u64 = 0x0e;

fn modifier(stat: i64, op: i64, amount: f32, label: &str, flags: i64) -> Modifier {
    Modifier {
        stat,
        op,
        amount,
        label: label.to_owned(),
        flags,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    }
}

/// The placeholder content with: the synthetic builder's blocks, and its weapons as common gear
/// that adds 12 to stat 0; its second mount, which no player owns until it earns it ([`dragon()`]),
/// as a dragon of 500 health and the `Dragon` key; every class's first level 30 % more health; a
/// table of 1 for a common piece and 30 for a dragon.
fn content() -> Arc<WorldContent> {
    let mut items: Vec<ItemDef> = PlayerBuilder::synthetic()
        .starter_items(None)
        .into_iter()
        .map(|(kind, _, stack)| {
            if kind == ContainerKind::Build {
                return ItemDef {
                    category: "Blocks".into(),
                    stackable: true,
                    ..ItemDef::new(&stack.prefab)
                };
            }
            ItemDef {
                category: "Equipment".into(),
                rarity: item_rarity::COMMON,
                equip: Some(Equip {
                    slot_type: slot_type::WEAPON,
                    modifiers: vec![modifier(0, op::ADD, 12.0, "", 3)],
                    power_rank_key: 0,
                    class: -1,
                }),
                gear: Some(Gear {
                    level_requirement: 0,
                    upgrades: 0,
                    level: 0,
                    rolls: Vec::new(),
                    effects: String::new(),
                    bound: true,
                }),
                ..ItemDef::new(&stack.prefab)
            }
        })
        .collect();
    let dragon = dragon();
    assert!(dragon.starts_with(COLLECTION_KINDS[0].dir));
    items.push(ItemDef {
        collection_bonus: Some(CollectionBonus {
            modifiers: vec![modifier(2, op::ADD, 500.0, "zq_dragon_maxhealth", 1)],
            power_rank_key: 500,
            power_rank_label: "zq_dragon_powerrank".into(),
        }),
        ..ItemDef::new(&dragon)
    });
    let placeholder = libretrvd::world::tables::placeholder();
    let levels: BTreeMap<String, ClassGear> = placeholder
        .classes
        .iter()
        .map(|class| {
            let first = vec![modifier(2, op::MULTIPLY_SUM, 0.3, "", 3)];
            (
                class.key.clone(),
                ClassGear {
                    level_stats: BTreeMap::from([(1, first)]),
                    ..ClassGear::default()
                },
            )
        })
        .collect();
    Arc::new(
        Arc::unwrap_or_clone(placeholder)
            .with_items(ItemCatalog::from_items(items))
            .with_class_gear(levels)
            .with_power_ranks(PowerRankTable {
                rows: BTreeMap::from([(1, 1), (500, 30)]),
            }),
    )
}

/// A `ModData` the client reads from a map entry.
fn read_modifier(value: &Val) -> Modifier {
    let Val::Obj(obj) = value else {
        panic!("not a modifier: {value:?}");
    };
    let int = |num| match obj.get(0, num) {
        Some(Val::Int(v)) => *v,
        _ => 0,
    };
    let float = |num| match obj.get(0, num) {
        Some(Val::F32(v)) => *v,
        _ => 0.0,
    };
    Modifier {
        stat: int(0),
        op: int(1),
        amount: float(2),
        label: match obj.get(0, 3) {
            Some(Val::Str(label)) => label.clone(),
            _ => String::new(),
        },
        flags: int(5),
        depth_factor: float(6),
        depth_mode: int(7),
        added: float(8),
    }
}

/// The sheet the client builds from the own entity's 0x0E, and the map's keys.
fn sheet_of(entity: &[u8]) -> (StatSheet, Vec<u64>) {
    let view = EntityView::parse(entity).unwrap();
    let stats = view.component(STATS).unwrap();
    let Some(Val::List(base)) = stats.get(0, 0) else {
        panic!("no base array");
    };
    let mut array = [0.0; STAT_COUNT];
    for (at, value) in base.iter().enumerate().take(STAT_COUNT) {
        if let Val::F32(v) = value {
            array[at] = *v;
        }
    }
    let Some(Val::Map(entries)) = stats.get(0, 1) else {
        panic!("no modifier map");
    };
    let Some(Val::Int(context)) = stats.get(0, 5) else {
        panic!("no context");
    };
    let mut sheet = StatSheet::new(array);
    sheet.set(
        Source::Bonuses,
        entries
            .iter()
            .map(|(_, value)| read_modifier(value))
            .collect(),
    );
    sheet.set_context(context);
    (sheet, entries.iter().map(|(key, _)| *key).collect())
}

/// The own entity in the tap's `WORLD_LOCAL_PLAYER_LOADED`.
fn own_entity(tap: &Tap) -> Vec<u8> {
    let loaded: RawMessage = tap
        .first(
            Leg::World,
            Dir::ToClient,
            wire::WorldLocalPlayerLoaded::TYPE_ID,
        )
        .expect("a WORLD_LOCAL_PLAYER_LOADED");
    loaded.field(2).unwrap().value.as_bytes().unwrap().to_vec()
}

/// The own entity's updates the tap passed so far that carry the stats.
fn stats_updates(tap: &Tap, entity: u64) -> Vec<Vec<u8>> {
    tap.messages(Leg::World, Dir::ToClient)
        .iter()
        .filter(|message| message.type_id == wire::WorldEntityUpdate::TYPE_ID)
        .filter(|message| {
            message
                .field(0)
                .and_then(|field| field.value.as_int())
                .is_some_and(|id| u64::try_from(id) == Ok(entity))
        })
        .filter_map(|message| {
            let run = message.field(1)?.value.as_bytes()?;
            let update = UpdateView::parse(run).ok()?;
            Some(update.component(STATS)?.body().to_vec())
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_own_entity_carries_the_stats_and_a_change_goes_by_its_keys() {
    let mut harness = Harness::start_with(Options {
        world_content: Some(content()),
        ..Options::default()
    })
    .await;
    let id = harness.allow_and_skip(GLYPH, NAME).await;
    // Without the dragon: 15 for the class level and 1 for the weapon.
    let first = enter(&harness, GLYPH, EMAIL, 1).await;
    let blob = first.loaded.field(2).unwrap().value.as_bytes().unwrap();
    let (sheet, _) = sheet_of(blob);
    assert_eq!((sheet.power_rank(), sheet.integer(2)), (16, 1300));
    drop(first);
    harness.wait_for_sessions(0).await;
    harness.collect(id, &dragon()).await;
    let tap = Tap::start(&harness, untouched()).await;
    let session = login_with(tap.as_addr(), client_config(GLYPH)).await;
    let own = session.own_entity_id().unwrap();

    // 15 for the class level, 1 for the common weapon, 30 for the dragon; (1,000 + 500) × 1.3
    // health and the weapon's 12 over trvd's base 100; the context of a trvd world and an
    // owned class.
    let entity = own_entity(&tap);
    let (sheet, keys) = sheet_of(&entity);
    assert_eq!(sheet.power_rank(), 46);
    assert_eq!((sheet.integer(2), sheet.value(0)), (1950, 112.0));
    assert_eq!(sheet.context(), 9);
    assert_eq!(sheet.base()[25], 0.0, "no base power rank");
    let labels: Vec<String> = sheet
        .modifiers()
        .values()
        .map(|m| m.label.clone())
        .collect();
    assert!(labels.iter().any(|label| label == "classmods"));
    assert!(labels.iter().any(|label| label == "Weapon"));
    assert!(labels.iter().any(|label| label == "zq_dragon_powerrank"));

    // The admin takes the active class's weapon: its two modifiers go, by their keys.
    let view = EntityView::parse(&entity).unwrap();
    let Some(Val::Int(class)) = view.component(0x14).unwrap().get(0, 2) else {
        panic!("no active class");
    };
    let slot = u32::try_from(class * 6 + 3).unwrap();
    let mut admin = harness.admin().await;
    let taken: InventoryReport = serde_json::from_value(
        admin
            .call(&Request::InventoryRemove(InventoryRemoveParams {
                account: AccountRef::Id(AccountId(id)),
                container: ContainerName::Class,
                slot,
                count: None,
            }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(taken.online);
    wait_for_record(&tap, "the stats' delta", |_| {
        !stats_updates(&tap, own).is_empty()
    })
    .await;
    let body = stats_updates(&tap, own).pop().unwrap();
    let delta = libretrv_entity::ComponentView::parse_delta(STATS, &body).unwrap();
    assert!(delta.notes().is_empty(), "{:?}", delta.notes());
    let patch = delta.patch(0, 1).unwrap();
    assert_eq!(patch.count, u64::try_from(keys.len() - 2).unwrap());
    assert_eq!(patch.removed.len(), 2);
    assert!(patch.removed.iter().all(|key| keys.contains(key)));
    assert!(patch.entries.is_empty(), "nothing added");
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

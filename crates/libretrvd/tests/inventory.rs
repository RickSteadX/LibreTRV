//! Inventory requests end to end: libretrv-client throws part of a stack of blocks away, splits a
//! stack and merges it back, swaps two stacks, gives one to the first
//! personal chest, sorts the build bag, which merges two stacks, and sets a quick slot of build
//! mode. A tap reads each answer, an update of the own entity with the changed slots alone, and
//! logging in again finds everything as it was left. The players are the synthetic builder's,
//! whose new player holds a stack of each block of its Primal set and of each placeable of the
//! placeholder content; their item catalog is made up here. Every value is made up.

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;

use libretrv_admin::results::{HeldItem, InventoryReport};
use libretrv_admin::{
    AccountId, AccountRef, AdminClient, AdminError, ContainerName, GearGrantParams, GemGrantParams,
    InventoryGrantParams, InventoryRemoveParams, PrefabPath, Request, StatGiven, StatName,
};
use libretrv_client::{NetEvent, NetParam, Session};
use libretrv_codec::RawMessage;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::typed::Message;
use libretrv_content::tables::{
    Gear, Gem, GemLevel, GemSlot, GemSlots, GemStatRange, GemTier, GemTiers, ItemCatalog, ItemDef,
    WeightedStat, item_type,
};
use libretrv_entity::{Change, EntityView, Obj, UpdateView, Val};
use libretrv_world::WorldContent;
use libretrv_world::inventory::ContainerKind;
use libretrvd::world::content::PlayerBuilder;

use support::e2e::*;
use support::*;

const GLYPH: u64 = 900_000_000_000_741;
const NAME: &str = "Zq Bags";
/// The bag's component.
const BAG_WIRE: u64 = 0x196;
/// The build bag's registry index and component, and the first personal chest's.
const BUILD: u32 = 201;
const BUILD_WIRE: u64 = 0x192;
const CHEST: i64 = 121;
const CHEST_WIRE: u64 = 0xf2;
/// The quick slots' component.
const QUICK_SLOTS: u64 = 0x5e;
/// A new player's stack of each starter block.
const STACK: i64 = 100;

/// A made-up potion, which stacks and goes to the bag.
const POTION: &str = "item/zq_potion";
/// A made-up loot sword and a made-up gem, of [`GEM_TIER`].
const SWORD: &str = "equipment/zq_sword";
const GEM: &str = "item/gem/zq_gem";
/// The made-up gem tiers: 4 of six levels and two stats, critical hit 1 to 2 and critical damage
/// 10 to 20, a step a level of 1; and 104 of nine levels.
const GEM_TIER: i64 = 4;

/// The placeholder world content with an item catalog of what the synthetic builder's players
/// hold (its blocks, which stack, and its weapons) and of [`POTION`], [`SWORD`] and [`GEM`], and
/// the gem tiers of [`GEM_TIER`].
fn content() -> Arc<WorldContent> {
    let mut items: Vec<ItemDef> = PlayerBuilder::synthetic()
        .starter_items(None)
        .into_iter()
        .map(|(kind, _, stack)| {
            // A block carries the install's 0x62, 0x68 and placement tool 0x64, so that the build
            // mode's quick slots take it.
            let block = kind == ContainerKind::Build;
            ItemDef {
                category: if block { "Blocks" } else { "Equipment" }.into(),
                stackable: block,
                components: if block {
                    vec![0x00, 0x62, 0x68, 0x64]
                } else {
                    vec![0x00]
                },
                ..ItemDef::new(&stack.prefab)
            }
        })
        .collect();
    items.push(ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(POTION)
    });
    items.push(ItemDef {
        category: "Equipment".into(),
        name_key: "$prefabs_loot_zq_sword_name".into(),
        item_type: item_type::WEAPON_MELEE,
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
            bound: true,
        }),
        ..ItemDef::new(SWORD)
    });
    items.push(ItemDef {
        category: "Items".into(),
        gem: Some(Gem {
            tier: GEM_TIER,
            colours: Vec::new(),
            class: -1,
            level: -1,
            pool: [7, 22]
                .map(|stat| WeightedStat {
                    stat,
                    op: 1,
                    weight: 1.0,
                })
                .to_vec(),
            more: Vec::new(),
            augments: Vec::new(),
        }),
        ..ItemDef::new(GEM)
    });
    let placeholder = libretrvd::world::tables::placeholder();
    let range = |stat, low| GemStatRange {
        stat,
        op: 1,
        low,
        high: low * 2.0,
        step: 1.0,
    };
    let gem_tiers = GemTiers {
        tiers: BTreeMap::from([
            (
                GEM_TIER,
                GemTier {
                    highest_level: 6,
                    stat_count: 2,
                    ranges: vec![range(7, 1.0), range(22, 10.0)],
                    // A stat at level 1 and its list's second, a step at each level after.
                    levels: (1..=6)
                        .map(|level| {
                            let rewards = vec![if level == 1 { 2 } else { 3 }];
                            let random = vec![(1.0, vec![2]); usize::from(level == 1)];
                            (
                                level,
                                GemLevel {
                                    rewards,
                                    random,
                                    ..GemLevel::default()
                                },
                            )
                        })
                        .collect(),
                    ..GemTier::default()
                },
            ),
            (
                104,
                GemTier {
                    highest_level: 9,
                    ..GemTier::default()
                },
            ),
        ]),
    };
    Arc::new(
        Arc::unwrap_or_clone(placeholder)
            .with_items(ItemCatalog::from_items(items))
            .with_gem_tiers(gem_tiers)
            .with_gem_slots(GemSlots {
                groups: vec![vec![GemSlot {
                    min_tier: 0,
                    max_tier: 99,
                    unlock_level: 1,
                    needs_unlock: false,
                    colour: -1,
                }]],
            }),
    )
}

fn event(name: &str, constant: Option<u32>, params: Vec<NetParam>) -> NetEvent {
    NetEvent {
        name: name.to_owned(),
        params,
        constant,
    }
}

/// The own entity's updates the tap passed so far that carry component `wire`, as its delta.
fn updates_of(tap: &Tap, entity: u64, wire: u64) -> Vec<Vec<u8>> {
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
            Some(update.component(wire)?.body().to_vec())
        })
        .collect()
}

/// Sends `event` and waits until the tap has passed `count` own updates carrying `wire`; returns
/// the last one's slot patch of field 0.
async fn answered(
    session: &mut Session,
    tap: &Tap,
    event: NetEvent,
    wire: u64,
    count: usize,
) -> Vec<(u64, Change)> {
    let entity = session.own_entity_id().unwrap();
    session.send_net_event(&event).await.unwrap();
    wait_for_record(tap, "the request's answer", |_| {
        updates_of(tap, entity, wire).len() >= count
    })
    .await;
    let body = updates_of(tap, entity, wire).pop().unwrap();
    libretrv_entity::ComponentView::parse_delta(wire, &body)
        .unwrap()
        .patch(0, 0)
        .map(|patch| patch.entries)
        .unwrap_or_default()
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moves_trashes_a_chest_a_sort_and_a_quick_slot_stay_after_logging_in_again() {
    let mut harness = Harness::start_with(Options {
        world_content: Some(content()),
        ..Options::default()
    })
    .await;
    harness.allow_and_skip(GLYPH, NAME).await;
    let tap = Tap::start(&harness, untouched()).await;
    let mut session = login_with(tap.as_addr(), client_config(GLYPH)).await;
    let entity = i64::try_from(session.own_entity_id().unwrap()).unwrap();
    // A new player's 14 stacks, the Primal set's 7 and the placeholder's 7 placeables, in the
    // build bag's first slots.
    let blocks = session.own_container(BUILD_WIRE).unwrap().to_vec();
    assert_eq!(blocks.len(), 55);
    let counts: Vec<i64> = blocks.iter().map(|slot| slot.count).collect();
    assert_eq!(counts[..15], [[STACK; 14].as_slice(), &[0]].concat());
    let name = |at: usize| blocks[at].item.clone().unwrap().0;
    let (first, second) = (name(0), name(1));
    let swap = |from, to, count| {
        event(
            "SwapItemsWithinInventory",
            None,
            vec![
                NetParam::Int64(entity),
                NetParam::Int(i64::from(BUILD)),
                NetParam::Int(from),
                NetParam::Int(to),
                NetParam::Int(count),
            ],
        )
    };
    let kept = |count| Change::Update(Val::Obj(Obj::new().with(1, Val::Int(count))));
    let emptied = Change::Update(Val::Obj(Obj::new().with(0, Val::Null).with(1, Val::Int(0))));

    // Thirty of the second thrown away: the stack keeps its entity, its count alone sent.
    let trash = event(
        "TrashItem",
        Some(BUILD),
        vec![NetParam::Int(1), NetParam::Int(30)],
    );
    let patch = answered(&mut session, &tap, trash, BUILD_WIRE, 1).await;
    assert_eq!(patch, [(1, kept(70))]);
    // Forty of the first into slot 20: a new entity there.
    let patch = answered(&mut session, &tap, swap(0, 20, 40), BUILD_WIRE, 2).await;
    assert_eq!(patch.len(), 2);
    assert_eq!(patch[0], (0, kept(60)));
    assert!(matches!(
        &patch[1],
        (20, Change::Update(Val::Obj(slot)))
            if matches!(slot.get(0, 0), Some(Val::Prefab { path, .. }) if *path == first)
                && slot.get(0, 1) == Some(&Val::Int(40))
    ));
    // Merged back.
    let patch = answered(&mut session, &tap, swap(20, 0, 40), BUILD_WIRE, 3).await;
    assert_eq!(patch, [(0, kept(STACK)), (20, emptied.clone())]);
    let patch = answered(&mut session, &tap, swap(0, 1, STACK), BUILD_WIRE, 4).await;
    assert_eq!(patch.iter().map(|(at, _)| *at).collect::<Vec<_>>(), [0, 1]);
    // The first into the first personal chest, wherever it goes there.
    let give = event(
        "GiveTo",
        Some(BUILD),
        vec![
            NetParam::Int64(entity),
            NetParam::Int(1),
            NetParam::Int(STACK),
            NetParam::Int(CHEST),
            NetParam::Int(777),
            NetParam::Int(-1),
        ],
    );
    let patch = answered(&mut session, &tap, give, CHEST_WIRE, 1).await;
    assert_eq!(patch.len(), 1);
    assert_eq!(patch[0].0, 0);
    // Twenty of the second to slot 19, then a sort: the two stacks merge into the first, and the
    // stacks behind the chest's close up.
    answered(&mut session, &tap, swap(0, 19, 20), BUILD_WIRE, 6).await;
    let sort = event(
        "ReorderAndCleanUp",
        Some(BUILD),
        vec![
            NetParam::Int(0),
            NetParam::Int(55),
            NetParam::List(Vec::new()),
        ],
    );
    let patch = answered(&mut session, &tap, sort, BUILD_WIRE, 7).await;
    assert_eq!(
        patch.iter().map(|(at, _)| *at).collect::<Vec<_>>(),
        (0..14).chain([19]).collect::<Vec<_>>()
    );
    assert_eq!(patch[0], (0, kept(70)));
    assert_eq!(patch[13..], [(13, emptied.clone()), (19, emptied.clone())]);
    // Build mode's first quick slot names the build bag's slot 0.
    let quick = event(
        "SetQuickSlot",
        Some(47),
        vec![NetParam::Int(1), NetParam::Int(0), NetParam::Int(200)],
    );
    let own = session.own_entity_id().unwrap();
    session.send_net_event(&quick).await.unwrap();
    wait_for_record(&tap, "the quick slot's answer", |_| {
        !updates_of(&tap, own, QUICK_SLOTS).is_empty()
    })
    .await;
    // A request on another entity's inventory is not served: nothing answers it.
    let before = updates_of(&tap, own, BUILD_WIRE).len();
    let mut other = swap(0, 1, 10);
    other.params[0] = NetParam::Int64(entity + 1);
    session.send_net_event(&other).await.unwrap();

    drop(session);
    harness.wait_for_sessions(0).await;
    assert_eq!(updates_of(&tap, own, BUILD_WIRE).len(), before);

    // Logging in again: the second's 70 and the other stacks in the build bag, the first's 100 in
    // the chest, the quick slot.
    let tap = Tap::start(&harness, untouched()).await;
    let again = login_with(tap.as_addr(), client_config(GLYPH)).await;
    let held = |wire| -> Vec<(String, i64)> {
        again
            .own_container(wire)
            .unwrap()
            .iter()
            .filter_map(|slot| Some((slot.item.as_ref()?.0.clone(), slot.count)))
            .collect()
    };
    let mut build = vec![(second, 70)];
    build.extend((2..14).map(|at| (name(at), STACK)));
    assert_eq!(held(BUILD_WIRE), build);
    assert_eq!(again.own_container(BUILD_WIRE).unwrap()[0].count, 70);
    assert_eq!(held(CHEST_WIRE), [(first, STACK)]);
    let entity = own_entity(&tap);
    let quick_slots = EntityView::parse(&entity)
        .unwrap()
        .component(QUICK_SLOTS)
        .unwrap()
        .field(3);
    let Some(Val::List(build_mode)) = quick_slots else {
        panic!("build mode's quick slots: {quick_slots:?}");
    };
    assert_eq!(build_mode[0], Val::Int(200));
    drop(again);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// `call`'s answer as an item report.
async fn report(admin: &mut AdminClient, request: Request) -> InventoryReport {
    serde_json::from_value(admin.call(&request).await.unwrap()).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admin_grant_reaches_a_player_in_game_and_one_in_no_world_at_its_login() {
    let mut harness = Harness::start_with(Options {
        world_content: Some(content()),
        ..Options::default()
    })
    .await;
    let id = harness.allow_and_skip(GLYPH, NAME).await;
    let account = || AccountRef::Id(AccountId(id));
    let prefab = |path: &str| PrefabPath::new(path).unwrap();
    let tap = Tap::start(&harness, untouched()).await;
    let session = login_with(tap.as_addr(), client_config(GLYPH)).await;
    let own = session.own_entity_id().unwrap();
    let mut admin = harness.admin().await;

    // Seven potions: into the bag's first slot, at once, as an update of the own entity.
    let granted = report(
        &mut admin,
        Request::InventoryGrant(InventoryGrantParams {
            account: account(),
            prefab: prefab(POTION),
            count: 7,
        }),
    )
    .await;
    assert!(granted.online);
    assert_eq!(
        granted.slots,
        [HeldItem {
            container: ContainerName::Bag,
            slot: 0,
            prefab: Some(POTION.to_owned()),
            count: 7,
        }]
    );
    wait_for_record(&tap, "the grant's update", |_| {
        !updates_of(&tap, own, BAG_WIRE).is_empty()
    })
    .await;
    let body = updates_of(&tap, own, BAG_WIRE).pop().unwrap();
    let patch = libretrv_entity::ComponentView::parse_delta(BAG_WIRE, &body)
        .unwrap()
        .patch(0, 0)
        .unwrap();
    assert_eq!(patch.count, 150);
    assert!(matches!(
        &patch.entries[..],
        [(0, Change::Update(Val::Obj(slot)))]
            if matches!(slot.get(0, 0), Some(Val::Prefab { path, .. }) if path == POTION)
                && slot.get(0, 1) == Some(&Val::Int(7))
    ));
    // A piece of gear and a gem, each into the next free slot.
    let gear = report(
        &mut admin,
        Request::GearGrant(GearGrantParams {
            account: account(),
            prefab: Some(prefab(SWORD)),
            item_type: None,
            rarity: Some(7),
            level: Some(2),
            stats: Vec::new(),
            style: None,
            unchecked: false,
        }),
    )
    .await;
    assert_eq!(gear.slots[0].slot, 1);
    // Its report: a Shadow1 piece at level 2, its primary and the two secondaries a Shadow
    // piece drops with.
    let made = gear.made.expect("the piece made");
    assert_eq!(
        (made.rarity.as_deref(), made.level, made.stats.len()),
        (Some("Shadow1"), 2, 3)
    );
    assert_eq!(made.stats[0].stat, "physical_damage");
    let gem = report(
        &mut admin,
        Request::GemGrant(GemGrantParams {
            account: account(),
            prefab: Some(prefab(GEM)),
            element: None,
            size: None,
            ability: None,
            tier: None,
            level: Some(3),
            stats: vec![StatGiven {
                stat: StatName::CriticalDamage,
                amount: Some(21.5),
            }],
            unchecked: false,
        }),
    )
    .await;
    assert_eq!(gem.slots[0].slot, 2);
    let made = gem.made.expect("the gem made");
    assert_eq!((made.tier, made.level), (Some(GEM_TIER), 3));
    assert_eq!(
        made.stats
            .iter()
            .map(|stat| (stat.stat.as_str(), stat.amount == 21.5))
            .collect::<Vec<_>>(),
        [("critical_damage", true), ("critical_hit", false)]
    );
    // The gem goes as its prefab with its tier and level over the prefab's (0x2D2 fields 0, 4).
    wait_for_record(&tap, "the gem's update", |_| {
        updates_of(&tap, own, BAG_WIRE).len() >= 3
    })
    .await;
    let body = updates_of(&tap, own, BAG_WIRE).pop().unwrap();
    let patch = libretrv_entity::ComponentView::parse_delta(BAG_WIRE, &body)
        .unwrap()
        .patch(0, 0)
        .unwrap();
    let [(2, Change::Update(Val::Obj(slot)))] = &patch.entries[..] else {
        panic!("not the gem's slot: {:?}", patch.entries);
    };
    let Some(Val::Prefab {
        path, overrides, ..
    }) = slot.get(0, 0)
    else {
        panic!("not a prefab pointer");
    };
    assert_eq!(path, GEM);
    let (_, body) = overrides.iter().find(|(wire, _)| *wire == 0x2d2).unwrap();
    let gem_data = libretrv_entity::ComponentView::parse_delta(0x2d2, body).unwrap();
    assert_eq!(
        (gem_data.field(0), gem_data.field(4)),
        (Some(Val::Int(GEM_TIER)), Some(Val::Int(3)))
    );
    // Its rolls, which the item's details list: one entry a stat (0x2D2 field 5).
    assert!(matches!(
        gem_data.field(5),
        Some(Val::Obj(rolls)) if matches!(rolls.get(0, 0), Some(Val::List(entries)) if entries.len() == 2)
    ));
    // Its two stats as 0x82's modifiers.
    let (_, body) = overrides.iter().find(|(wire, _)| *wire == 0x82).unwrap();
    let equip = libretrv_entity::ComponentView::parse_delta(0x82, body).unwrap();
    assert!(matches!(equip.field(1), Some(Val::List(stats)) if stats.len() == 2));
    // A gem tier the game lacks, and a level above the tier's highest.
    for (tier, level) in [(Some(5), 1), (Some(104), 10), (None, 7)] {
        let error = admin
            .call(&Request::GemGrant(GemGrantParams {
                account: account(),
                prefab: Some(prefab(GEM)),
                element: None,
                size: None,
                ability: None,
                tier,
                level: Some(level),
                stats: Vec::new(),
                unchecked: false,
            }))
            .await
            .unwrap_err();
        assert_eq!(
            error.rpc().unwrap().code,
            AdminError::INVALID_PARAMS,
            "{tier:?} {level}"
        );
    }
    // Refusals: an unknown prefab, a gem that is no gear, a slot that holds nothing.
    let refused = |error: libretrv_admin::ClientError| error.rpc().unwrap().code;
    let unknown = admin
        .call(&Request::InventoryGrant(InventoryGrantParams {
            account: account(),
            prefab: prefab("item/zq_nothing"),
            count: 1,
        }))
        .await
        .unwrap_err();
    assert_eq!(refused(unknown), AdminError::NOT_FOUND);
    let not_gear = admin
        .call(&Request::GearGrant(GearGrantParams {
            account: account(),
            prefab: Some(prefab(GEM)),
            item_type: None,
            rarity: None,
            level: None,
            stats: Vec::new(),
            style: None,
            unchecked: false,
        }))
        .await
        .unwrap_err();
    assert_eq!(refused(not_gear), AdminError::INVALID_PARAMS);
    let nothing = admin
        .call(&Request::InventoryRemove(InventoryRemoveParams {
            account: account(),
            container: ContainerName::Bag,
            slot: 40,
            count: None,
        }))
        .await
        .unwrap_err();
    assert_eq!(refused(nothing), AdminError::NOT_FOUND);
    // Two potions taken away.
    let taken = report(
        &mut admin,
        Request::InventoryRemove(InventoryRemoveParams {
            account: account(),
            container: ContainerName::Bag,
            slot: 0,
            count: Some(2),
        }),
    )
    .await;
    assert_eq!((taken.slots[0].slot, taken.slots[0].count), (0, 5));
    // Each change is audited, naming the account.
    let audit: Vec<libretrv_admin::results::AuditEntry> = serde_json::from_value(
        admin
            .call(&Request::AuditTail(libretrv_admin::AuditTailParams {
                n: 10,
                action_prefix: None,
            }))
            .await
            .unwrap(),
    )
    .unwrap();
    let target = format!("account:{id}");
    let actions: Vec<&str> = audit
        .iter()
        .filter(|entry| entry.target.as_deref() == Some(target.as_str()))
        .map(|entry| entry.action.as_str())
        .filter(|action| !action.starts_with("account.") && !action.starts_with("import."))
        .collect();
    assert_eq!(
        actions,
        [
            "inventory.grant",
            "gear.grant",
            "gem.grant",
            "inventory.remove"
        ]
    );

    // In no world: the grant is stored, and the next login shows it.
    drop(session);
    harness.wait_for_sessions(0).await;
    let stored = report(
        &mut admin,
        Request::InventoryGrant(InventoryGrantParams {
            account: account(),
            prefab: prefab(POTION),
            count: 10,
        }),
    )
    .await;
    assert!(!stored.online);
    assert_eq!((stored.slots[0].slot, stored.slots[0].count), (0, 15));
    let listed = report(
        &mut admin,
        Request::InventoryList(libretrv_admin::AccountParams { account: account() }),
    )
    .await;
    assert!(
        listed
            .slots
            .iter()
            .any(|slot| slot.container == ContainerName::Bag
                && slot.prefab.as_deref() == Some(POTION)
                && slot.count == 15)
    );
    let tap = Tap::start(&harness, untouched()).await;
    let again = login_with(tap.as_addr(), client_config(GLYPH)).await;
    let bag = again.own_container(BAG_WIRE).unwrap();
    assert_eq!(
        (
            bag[0].item.as_ref().map(|(path, _)| path.as_str()),
            bag[0].count
        ),
        (Some(POTION), 15)
    );
    assert_eq!(
        bag[1].item.as_ref().map(|(path, _)| path.as_str()),
        Some(SWORD)
    );
    drop(again);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// A gem socketed from the bag reaches the gem inventory and the stats in one update.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gem_socketed_from_the_bag_reaches_the_gem_inventory_and_the_stats() {
    let mut harness = Harness::start_with(Options {
        world_content: Some(content()),
        ..Options::default()
    })
    .await;
    let id = harness.allow_and_skip(GLYPH, NAME).await;
    let tap = Tap::start(&harness, untouched()).await;
    let mut session = login_with(tap.as_addr(), client_config(GLYPH)).await;
    let own = session.own_entity_id().unwrap();
    let mut admin = harness.admin().await;
    let gem = report(
        &mut admin,
        Request::GemGrant(GemGrantParams {
            account: AccountRef::Id(AccountId(id)),
            prefab: Some(PrefabPath::new(GEM).unwrap()),
            element: None,
            size: None,
            ability: None,
            tier: None,
            level: Some(2),
            stats: Vec::new(),
            unchecked: false,
        }),
    )
    .await;
    let slot = i64::from(gem.slots[0].slot);
    wait_for_record(&tap, "the gem's grant", |_| {
        !updates_of(&tap, own, BAG_WIRE).is_empty()
    })
    .await;
    let socket = event(
        "Equip",
        Some(363),
        vec![NetParam::Int(0), NetParam::Int(slot), NetParam::Int(203)],
    );
    let asked = std::time::Instant::now();
    session.send_net_event(&socket).await.unwrap();
    wait_for_record(&tap, "the socket's update", |_| {
        !updates_of(&tap, own, 0x2d8).is_empty()
    })
    .await;
    // Not in the frame of the client's item tooltip (docs/research/client-crashes.md section 8).
    assert!(asked.elapsed() >= libretrvd::world::EQUIP_ANSWER_DELAY);
    // The class's entry patched in place: its first slot alone, of twelve.
    let body = updates_of(&tap, own, 0x2d8).pop().unwrap();
    let gems = libretrv_entity::ComponentView::parse_delta(0x2d8, &body).unwrap();
    use libretrv_content::binfab::{DeltaEntry, Value};
    let Some(Value::MapDelta {
        count: 18, entries, ..
    }) = gems.sections()[0].get(0)
    else {
        panic!("not a map delta of the 18 classes");
    };
    let [(_, DeltaEntry::Update(Value::Object(entry)))] = &entries[..] else {
        panic!("not one class patched");
    };
    assert!(matches!(
        entry.get(0),
        Some(Value::VectorDelta { count: 12, entries, .. }) if entries.len() == 1 && entries[0].0 == 0
    ));
    assert_eq!(
        updates_of(&tap, own, BAG_WIRE).len(),
        2,
        "the bag slot left"
    );
    assert!(!updates_of(&tap, own, 0x0e).is_empty(), "the gems' stats");
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

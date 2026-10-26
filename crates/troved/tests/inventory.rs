//! Inventory requests end to end (docs/gear-plan.md step 5): trove-client throws part of a stack
//! of blocks away, splits a stack and merges it back, swaps two stacks, gives one to the first
//! personal chest, sorts the build bag, which merges two stacks, and sets a quick slot of build
//! mode. A tap reads each answer, an update of the own entity with the changed slots alone, and
//! logging in again finds everything as it was left. The players are the synthetic builder's,
//! whose new player holds a stack of each block of its Primal set; their item catalog is made up
//! here. Every value is made up.

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;

use trove_admin::results::{HeldItem, InventoryReport};
use trove_admin::{
    AccountId, AccountRef, AdminClient, AdminError, ContainerName, GearGrantParams, GemGrantParams,
    InventoryGrantParams, InventoryRemoveParams, PrefabPath, Request,
};
use trove_client::{NetEvent, NetParam, Session};
use trove_codec::RawMessage;
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::typed::Message;
use trove_content::tables::{Gear, Gem, GemTiers, ItemCatalog, ItemDef};
use trove_entity::{Change, EntityView, Obj, UpdateView, Val};
use trove_world::WorldContent;
use trove_world::inventory::ContainerKind;
use troved::world::content::PlayerBuilder;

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
/// A made-up piece of gear and a made-up gem, of [`GEM_TIER`].
const SWORD: &str = "equipment/zq_sword";
const GEM: &str = "item/gem/zq_gem";
/// The made-up gem tiers and their highest levels.
const GEM_TIER: i64 = 4;
const GEM_TIERS: [(i64, i64); 2] = [(GEM_TIER, 6), (104, 9)];

/// The placeholder world content with an item catalog of what the synthetic builder's players
/// hold (its blocks, which stack, and its weapons) and of [`POTION`], [`SWORD`] and [`GEM`], and
/// the gem tiers [`GEM_TIERS`].
fn content() -> Arc<WorldContent> {
    let mut items: Vec<ItemDef> = PlayerBuilder::synthetic()
        .starter_items()
        .into_iter()
        .map(|(kind, _, stack)| {
            let block = kind == ContainerKind::Build;
            ItemDef {
                category: if block { "Blocks" } else { "Equipment" }.into(),
                stackable: block,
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
        gear: Some(Gear {
            level_requirement: 0,
            upgrades: 0,
            level: 0,
            rolls: Vec::new(),
            effects: String::new(),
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
        }),
        ..ItemDef::new(GEM)
    });
    let placeholder = troved::world::tables::placeholder();
    let gem_tiers = GemTiers {
        highest_level: BTreeMap::from(GEM_TIERS),
    };
    Arc::new(
        Arc::unwrap_or_clone(placeholder)
            .with_items(ItemCatalog::from_items(items))
            .with_gem_tiers(gem_tiers),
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
    trove_entity::ComponentView::parse_delta(wire, &body)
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
    // A new player's seven stacks of the Primal set, in the build bag's first slots.
    let blocks = session.own_container(BUILD_WIRE).unwrap().to_vec();
    assert_eq!(blocks.len(), 55);
    assert_eq!(
        blocks.iter().map(|slot| slot.count).collect::<Vec<_>>()[..8],
        [STACK, STACK, STACK, STACK, STACK, STACK, STACK, 0]
    );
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
    // Forty of the first into slot 10: a new entity there.
    let patch = answered(&mut session, &tap, swap(0, 10, 40), BUILD_WIRE, 2).await;
    assert_eq!(patch.len(), 2);
    assert_eq!(patch[0], (0, kept(60)));
    assert!(matches!(
        &patch[1],
        (10, Change::Update(Val::Obj(slot)))
            if matches!(slot.get(0, 0), Some(Val::Prefab { path, .. }) if *path == first)
                && slot.get(0, 1) == Some(&Val::Int(40))
    ));
    // Merged back.
    let patch = answered(&mut session, &tap, swap(10, 0, 40), BUILD_WIRE, 3).await;
    assert_eq!(patch, [(0, kept(STACK)), (10, emptied.clone())]);
    // The two stacks swap.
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
    // Twenty of the second to slot 9, then a sort: the two stacks merge into the first, and the
    // stacks behind the chest's close up.
    answered(&mut session, &tap, swap(0, 9, 20), BUILD_WIRE, 6).await;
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
        [0, 1, 2, 3, 4, 5, 6, 9]
    );
    assert_eq!(patch[0], (0, kept(70)));
    assert_eq!(patch[6..], [(6, emptied.clone()), (9, emptied.clone())]);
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

    // Logging in again: the second's 70 and the rest of the set in the build bag, the first's 100
    // in the chest, the quick slot.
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
    build.extend((2..7).map(|at| (name(at), STACK)));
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
    let patch = trove_entity::ComponentView::parse_delta(BAG_WIRE, &body)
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
            prefab: prefab(SWORD),
            rarity: 7,
            level: 2,
        }),
    )
    .await;
    assert_eq!(gear.slots[0].slot, 1);
    let gem = report(
        &mut admin,
        Request::GemGrant(GemGrantParams {
            account: account(),
            prefab: prefab(GEM),
            tier: None,
            level: 3,
        }),
    )
    .await;
    assert_eq!(gem.slots[0].slot, 2);
    // The gem goes as its prefab with its tier and level over the prefab's (0x2D2 fields 0, 4).
    wait_for_record(&tap, "the gem's update", |_| {
        updates_of(&tap, own, BAG_WIRE).len() >= 3
    })
    .await;
    let body = updates_of(&tap, own, BAG_WIRE).pop().unwrap();
    let patch = trove_entity::ComponentView::parse_delta(BAG_WIRE, &body)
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
    let gem_data = trove_entity::ComponentView::parse_delta(0x2d2, body).unwrap();
    assert_eq!(
        (gem_data.field(0), gem_data.field(4)),
        (Some(Val::Int(GEM_TIER)), Some(Val::Int(3)))
    );
    // A gem tier the game lacks, and a level above the tier's highest.
    for (tier, level) in [(Some(5), 1), (Some(104), 10), (None, 7)] {
        let error = admin
            .call(&Request::GemGrant(GemGrantParams {
                account: account(),
                prefab: prefab(GEM),
                tier,
                level,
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
    let refused = |error: trove_admin::ClientError| error.rpc().unwrap().code;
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
            prefab: prefab(GEM),
            rarity: 0,
            level: 0,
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
    let audit: Vec<trove_admin::results::AuditEntry> = serde_json::from_value(
        admin
            .call(&Request::AuditTail(trove_admin::AuditTailParams {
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
        Request::InventoryList(trove_admin::AccountParams { account: account() }),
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

//! Inventory requests end to end (docs/gear-plan.md step 5): trove-client throws part of a stack
//! of blocks away, splits a stack and merges it back, swaps two stacks, gives one to the first
//! personal chest, sorts the build bag, which merges two stacks, and sets a quick slot of build
//! mode. A tap reads each answer, an update of the own entity with the changed slots alone, and
//! logging in again finds everything as it was left. The players are the synthetic builder's,
//! whose new player holds its two stacks of blocks; their item catalog is made up here. Every
//! value is made up.

mod support;

use std::sync::Arc;

use trove_client::{NetEvent, NetParam, Session};
use trove_codec::RawMessage;
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::typed::Message;
use trove_content::tables::{ItemCatalog, ItemDef};
use trove_entity::{Change, EntityView, Obj, UpdateView, Val};
use trove_world::WorldContent;
use trove_world::inventory::ContainerKind;
use troved::world::content::PlayerBuilder;

use support::e2e::*;
use support::*;

const GLYPH: u64 = 900_000_000_000_741;
const NAME: &str = "Zq Bags";
/// The build bag's registry index and component, and the first personal chest's.
const BUILD: u32 = 201;
const BUILD_WIRE: u64 = 0x192;
const CHEST: i64 = 121;
const CHEST_WIRE: u64 = 0xf2;
/// The quick slots' component.
const QUICK_SLOTS: u64 = 0x5e;
/// A new player's stack of each starter block.
const STACK: i64 = 100;

/// The placeholder world content with an item catalog of what the synthetic builder's players
/// hold: its blocks, which stack, and its weapons.
fn content() -> Arc<WorldContent> {
    let items = PlayerBuilder::synthetic()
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
    let placeholder = troved::world::tables::placeholder();
    Arc::new(Arc::unwrap_or_clone(placeholder).with_items(ItemCatalog::from_items(items)))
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
    // A new player's two stacks of blocks, in the build bag's first slots.
    let blocks = session.own_container(BUILD_WIRE).unwrap().to_vec();
    assert_eq!(blocks.len(), 55);
    assert_eq!(
        blocks.iter().map(|slot| slot.count).collect::<Vec<_>>()[..3],
        [STACK, STACK, 0]
    );
    let grey = blocks[0].item.clone().unwrap().0;
    let green = blocks[1].item.clone().unwrap().0;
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

    // Thirty of the green thrown away: the stack keeps its entity, its count alone sent.
    let trash = event(
        "TrashItem",
        Some(BUILD),
        vec![NetParam::Int(1), NetParam::Int(30)],
    );
    let patch = answered(&mut session, &tap, trash, BUILD_WIRE, 1).await;
    assert_eq!(patch, [(1, kept(70))]);
    // Forty of the grey into slot 5: a new entity there.
    let patch = answered(&mut session, &tap, swap(0, 5, 40), BUILD_WIRE, 2).await;
    assert_eq!(patch.len(), 2);
    assert_eq!(patch[0], (0, kept(60)));
    assert!(matches!(
        &patch[1],
        (5, Change::Update(Val::Obj(slot)))
            if matches!(slot.get(0, 0), Some(Val::Prefab { path, .. }) if *path == grey)
                && slot.get(0, 1) == Some(&Val::Int(40))
    ));
    // Merged back.
    let patch = answered(&mut session, &tap, swap(5, 0, 40), BUILD_WIRE, 3).await;
    assert_eq!(patch, [(0, kept(STACK)), (5, emptied.clone())]);
    // The two stacks swap.
    let patch = answered(&mut session, &tap, swap(0, 1, STACK), BUILD_WIRE, 4).await;
    assert_eq!(patch.iter().map(|(at, _)| *at).collect::<Vec<_>>(), [0, 1]);
    // The grey into the first personal chest, wherever it goes there.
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
    // Twenty of the green to slot 9, then a sort: the two stacks merge into the first.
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
    assert_eq!(patch, [(0, kept(70)), (9, emptied.clone())]);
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

    // Logging in again: the green's 70 in the build bag, the grey's 100 in the chest, the
    // quick slot.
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
    assert_eq!(held(BUILD_WIRE), [(green, 70)]);
    assert_eq!(again.own_container(BUILD_WIRE).unwrap()[0].count, 70);
    assert_eq!(held(CHEST_WIRE), [(grey, STACK)]);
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

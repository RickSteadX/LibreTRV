//! The built player end to end: trvd builds each player's own entity into the hub entry, here
//! the synthetic builder's made-up classes with the knight as the
//! starter class, and libretrv-client logs in, switches class and buys one. A tap between them reads
//! what trvd sends. The own entity in `WORLD_LOCAL_PLAYER_LOADED` field 2 keeps the client's
//! rules for an own player, the 130 components in the official order and the starter class, and
//! libretrv-client sees its containers in it: the bag, and the class inventory with every class's
//! starter weapon; a class the player does not own is refused until it is bought, and a bought
//! class rebuilds the player as a switch does, the class inventory kept and the weapon binding
//! moved to the new class's; a switch gives the switcher and the others the same class
//! components, the others without what only the owner gets. Every value is made up.

mod support;

use std::sync::Arc;
use std::time::Duration;

use libretrv_client::Event;
use libretrv_codec::RawMessage;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::typed::Message;
use libretrv_entity::{Change, ComponentView, EntityView, UpdateView, Val};
use libretrvd::reading;
use libretrvd::world::content::{HubEntry, OWN_COMPONENTS};

use support::e2e::*;
use support::entry::STARTER;
use support::store::*;
use support::*;

const GLYPH_A: u64 = 900_000_000_000_731;
const GLYPH_B: u64 = 900_000_000_000_732;
const ALPHA: &str = "Zq Alpha";
const BETA: &str = "Zq Beta";
/// The ice mage: a class the store's class page sells ([`ICEMAGE_PRODUCT`]).
const ICEMAGE: i64 = 6;
/// The entries of 0x14's per-class vectors: the exe's class enum has 18 classes.
const CLASSES: usize = 18;
/// The components a class switch rewrites, in the official update's order: the ability bar, the
/// animation set, the rig, the equipment, the class progression, the head's class, then the head's
/// scale. The class inventory stays as it is: every class's gear is held at once.
const SWITCH_ORDER: [u64; 7] = [0x194, 0x52, 0x50, 0x84, 0x14, 0xdc, 0x178];
/// The class inventory's slot of a class's weapon: `class × 6 + 3` (FACT, `FUN_1406492a0`).
fn weapon_slot(class: i64) -> usize {
    usize::try_from(class * 6 + 3).unwrap()
}

/// The global slot 0x84 binds a slot type to, in `component`'s field 0 (an equipment body or
/// delta).
fn binding(component: &ComponentView<'_>, slot_type: usize) -> Option<i64> {
    match elements(component)
        .into_iter()
        .find(|(t, _)| *t == slot_type)
    {
        Some((_, Val::Int(global))) => Some(global),
        _ => None,
    }
}

/// The elements of field 0 of `component`, by index: every one of a whole list, those a delta
/// sets of a patch.
fn elements(component: &ComponentView<'_>) -> Vec<(usize, Val)> {
    if let Some(Val::List(items)) = component.get(0, 0) {
        return items.into_iter().enumerate().collect();
    }
    component
        .patch(0, 0)
        .map(|patch| {
            patch
                .entries
                .into_iter()
                .map(|(index, change)| match change {
                    Change::Replace(value) | Change::Update(value) => (index as usize, value),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The synthetic builder with the knight as the starter class, so that classes are owned; the
/// store sells the class page trvd builds from its class table.
fn owned_classes() -> Options {
    Options {
        content: Some(Arc::new(
            HubEntry::synthetic(Some(STARTER)).expect("the synthetic entry"),
        )),
        ..Options::default()
    }
}

/// Logs `glyph` in through a tap of its own; returns the session and the tap.
async fn enter(harness: &Harness, glyph: u64) -> (libretrv_client::Session, Tap) {
    let tap = Tap::start(harness, untouched()).await;
    let session = login_with(tap.as_addr(), client_config(glyph)).await;
    (session, tap)
}

/// The own entity the tap saw in `WORLD_LOCAL_PLAYER_LOADED` field 2.
fn own_entity(tap: &Tap) -> Vec<u8> {
    let loaded = tap
        .first(
            Leg::World,
            Dir::ToClient,
            wire::WorldLocalPlayerLoaded::TYPE_ID,
        )
        .expect("a WORLD_LOCAL_PLAYER_LOADED");
    loaded
        .field(2)
        .and_then(|f| f.value.as_bytes())
        .expect("field 2, the own entity")
        .to_vec()
}

/// The values of 0x14's per-class vector `field` (0 the levels, 4 the owned marks).
fn per_class(component: &ComponentView<'_>, field: u64) -> Vec<i64> {
    match component.field(field) {
        Some(Val::List(values)) => values
            .iter()
            .map(|value| match value {
                Val::Int(value) => *value,
                other => panic!("0x14 field {field} holds {other:?}"),
            })
            .collect(),
        other => panic!("0x14 field {field}: {other:?}"),
    }
}

/// The classes 0x14 marks owned, from its field 4.
fn owned(component: &ComponentView<'_>) -> Vec<i64> {
    let marks = per_class(component, 4);
    assert_eq!(marks.len(), CLASSES);
    (0..)
        .zip(marks)
        .filter(|(_, mark)| *mark == 1)
        .map(|(class, _)| class)
        .collect()
}

/// The ids of the entities the slots of an ability bar build from their prefabs, in slot order.
fn prefab_ids(component: &ComponentView<'_>) -> Vec<i64> {
    elements(component)
        .iter()
        .filter_map(|(_, slot)| match slot {
            Val::Obj(obj) => match obj.get(0, 0) {
                Some(Val::Prefab { id, .. }) => Some(*id),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// The class-switch updates of `entity` the tap passed so far, as the run of components each
/// carries.
fn class_updates(tap: &Tap, entity: u64) -> Vec<RawMessage> {
    tap.messages(Leg::World, Dir::ToClient)
        .into_iter()
        .filter(|message| reading::parse_class_update(message).map(|(e, _)| e) == Some(entity))
        .collect()
}

/// The component run of a class-switch update.
fn run(update: &RawMessage) -> &[u8] {
    update
        .field(1)
        .and_then(|f| f.value.as_bytes())
        .expect("the update's components")
}

/// How many class-switch replies (`PlayInitSound`) the tap passed so far.
fn replies(tap: &Tap) -> usize {
    events_of(&tap.messages(Leg::World, Dir::ToClient))
        .iter()
        .filter(|(name, _)| name == "PlayInitSound")
        .count()
}

/// Waits until the client reports its own player switched to `class`.
async fn switched(session: &mut libretrv_client::Session, class: i64) {
    session
        .wait_for_event(TIMEOUT, |event| {
            matches!(
                event,
                Event::ClassChanged { is_self: true, class: Some(c), .. } if *c == class
            )
        })
        .await
        .unwrap_or_else(|error| panic!("no switch to class {class}: {error}"));
}

/// The classes the client reported its own player switched to within `ms` milliseconds.
async fn own_switches(session: &mut libretrv_client::Session, ms: u64) -> Vec<Option<i64>> {
    drain_until(
        session,
        tokio::time::Instant::now() + Duration::from_millis(ms),
    )
    .await
    .into_iter()
    .filter_map(|event| match event {
        Event::ClassChanged {
            is_self: true,
            class,
            ..
        } => Some(class),
        _ => None,
    })
    .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_built_player_enters_with_its_own_entity_and_the_rules_hold() {
    let mut harness = Harness::start_with(owned_classes()).await;
    harness.allow_and_skip(GLYPH_A, ALPHA).await;
    let (session, tap) = enter(&harness, GLYPH_A).await;

    // The own entity keeps every rule the client applies to its own player, in the 130
    // components of the official order, under the session's entity id.
    let blob = own_entity(&tap);
    assert_eq!(libretrv_entity::rules::check_own_player(&blob), []);
    let entity = EntityView::parse(&blob).expect("the own entity reads");
    assert_eq!(
        u64::try_from(entity.id()).ok(),
        session.own_entity_id(),
        "the session's own entity"
    );
    let order: Vec<u64> = OWN_COMPONENTS.iter().map(|(wire, _)| *wire).collect();
    assert_eq!(order.len(), 130);
    assert_eq!(entity.wires().collect::<Vec<_>>(), order);

    // A new player is the starter class, owns it alone, at the start level.
    let class = entity.component(0x14).expect("the class progression");
    assert_eq!(class.field(2), Some(Val::Int(STARTER)));
    assert_eq!(owned(class), [STARTER]);
    let levels = per_class(class, 0);
    let starter = usize::try_from(STARTER).unwrap();
    assert!(levels[starter] >= 1, "{levels:?}");
    assert!(
        levels
            .iter()
            .enumerate()
            .all(|(class, level)| class == starter || *level == 0),
        "{levels:?}"
    );
    // The name, and the position libretrv-client reads from the entity.
    let own = entity.component(0x0).expect("the entity's own fields");
    assert_eq!(own.get(1, 2), Some(Val::Str(ALPHA.to_owned())));
    assert!(
        session.own_position().is_some(),
        "the client's own position"
    );
    // libretrv-client sees its bag, 150 empty slots, and its class inventory: the starter class's
    // weapon alone, at its class's weapon slot and bound.
    let bag = session.own_container(0x196).expect("the bag");
    assert_eq!(bag.len(), 150);
    assert!(bag.iter().all(|slot| slot.item.is_none()));
    let gear = session.own_container(0x1c0).expect("the class inventory");
    assert_eq!(gear.len(), 108);
    assert_eq!(gear.iter().filter(|slot| slot.item.is_some()).count(), 1);
    let weapon = gear[weapon_slot(STARTER)]
        .item
        .as_ref()
        .expect("the weapon");
    assert!(weapon.0.contains("starterweapon"), "{}", weapon.0);
    assert_eq!(gear[weapon_slot(STARTER)].count, 1);
    let blocks = session.own_container(0x192).expect("the build bag");
    assert_eq!(
        blocks.iter().filter(|slot| slot.item.is_some()).count(),
        libretrvd::world::content::PlayerBuilder::synthetic()
            .starter_items(None)
            .iter()
            .filter(|(kind, _, _)| *kind == libretrv_world::inventory::ContainerKind::Build)
            .count()
    );
    let equipment = entity.component(0x84).expect("the equipment");
    assert_eq!(
        binding(equipment, 0),
        Some(700 + i64::try_from(weapon_slot(STARTER)).unwrap())
    );

    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bought_class_rebuilds_the_built_player() {
    let mut harness = Harness::start_with(owned_classes()).await;
    let account = harness.allow_and_skip(GLYPH_A, ALPHA).await;
    // The player holds the class's price in credits.
    harness.give_credits(account, 500).await;
    let (mut a, tap) = enter(&harness, GLYPH_A).await;
    let entity = a.own_entity_id().unwrap();
    let blob = own_entity(&tap);
    let entry = EntityView::parse(&blob).unwrap();
    let entry_bar = prefab_ids(entry.component(0x194).unwrap());
    assert!(!entry_bar.is_empty());

    // A class the player does not own: refused, nothing answers it.
    a.switch_class(ICEMAGE).await.unwrap();
    assert_eq!(own_switches(&mut a, 400).await, []);
    assert_eq!(replies(&tap), 0);
    assert!(class_updates(&tap, entity).is_empty());

    // Bought for its credits, as a coin gives a class: first the class owned, the knight still
    // active; then the grant's events, the update of the items and wallet, the class
    // inventory's delta the ice mage's starter weapon, and the own update that changes the
    // player into the ice mage in place, the class's components in the official update's order:
    // the bar's delta holds the class's abilities with fresh ids, every other item kept as it
    // was.
    a.send_net_event(&purchase_in(ICEMAGE_PRODUCT, "TWC"))
        .await
        .unwrap();
    let to_ice = Some((entity, ICEMAGE));
    wait_for_record(&tap, "the bought class's own update", |_| {
        let updates = class_updates(&tap, entity);
        updates
            .iter()
            .any(|u| reading::parse_class_update(u) == to_ice)
    })
    .await;
    let updates = class_updates(&tap, entity);
    let classes: Vec<_> = updates.iter().map(reading::parse_class_update).collect();
    assert_eq!(classes, [Some((entity, STARTER)), to_ice]);
    let owned_first = UpdateView::parse(run(&updates[0])).unwrap();
    assert_eq!(
        owned(owned_first.component(0x14).unwrap()),
        [STARTER, ICEMAGE]
    );
    let messages = tap.messages(Leg::World, Dir::ToClient);
    let at = |update: &RawMessage| messages.iter().position(|m| m == update).unwrap();
    let gear = messages.iter().find(|message| {
        let update = message.type_id == wire::WorldEntityUpdate::TYPE_ID;
        update && UpdateView::parse(run(message)).is_ok_and(|v| v.component(0x1c0).is_some())
    });
    let gear = gear.expect("the starter weapon's update");
    assert!(at(&updates[0]) < at(gear) && at(gear) < at(&updates[1]));
    let weapon = UpdateView::parse(run(gear)).unwrap();
    let slots = elements(weapon.component(0x1c0).unwrap());
    assert_eq!(slots.len(), 1);
    assert_eq!(slots[0].0, weapon_slot(ICEMAGE));
    let bought = UpdateView::parse(run(&updates[1])).expect("the own update reads");
    assert_eq!(bought.wires().collect::<Vec<_>>(), SWITCH_ORDER);
    let class = bought.component(0x14).unwrap();
    assert_eq!(class.field(2), Some(Val::Int(ICEMAGE)));
    assert_eq!(owned(class), [STARTER, ICEMAGE]);
    let bar = prefab_ids(bought.component(0x194).unwrap());
    assert!(!bar.is_empty());
    assert!(bar.iter().all(|id| !entry_bar.contains(id)), "fresh ids");
    assert!(bar.len() < entry_bar.len(), "the generic abilities stay");
    // The weapon binding moves to the ice mage's weapon slot.
    assert_eq!(
        binding(bought.component(0x84).unwrap(), 0),
        Some(700 + i64::try_from(weapon_slot(ICEMAGE)).unwrap())
    );
    assert_eq!(replies(&tap), 1);
    switched(&mut a, ICEMAGE).await;
    assert_eq!(own_switches(&mut a, 200).await, [], "reported once");

    // Owned now: a switch back to the knight and to the ice mage again each change the class.
    for class in [STARTER, ICEMAGE] {
        a.switch_class(class).await.unwrap();
        switched(&mut a, class).await;
    }
    wait_for_record(&tap, "four class updates", |_| {
        class_updates(&tap, entity).len() >= 4
    })
    .await;
    let updates = class_updates(&tap, entity);
    assert_eq!(updates.len(), 4);
    let last = UpdateView::parse(run(&updates[3])).unwrap();
    assert_eq!(last.wires().collect::<Vec<_>>(), SWITCH_ORDER);
    let class = last.component(0x14).unwrap();
    assert_eq!(class.field(2), Some(Val::Int(ICEMAGE)));
    assert_eq!(owned(class), [STARTER, ICEMAGE]);

    drop(a);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_sends_the_switcher_and_the_others_the_same_class_components() {
    let harness = Harness::start().await;
    harness.allow_and_skip(GLYPH_A, ALPHA).await;
    harness.allow_and_skip(GLYPH_B, BETA).await;
    let (mut a, tap_a) = enter(&harness, GLYPH_A).await;
    let (mut b, tap_b) = enter(&harness, GLYPH_B).await;
    let entity_b = b.own_entity_id().unwrap();
    a.wait_for_event(
        TIMEOUT,
        |event| matches!(event, Event::PlayerArrived { entity_id, .. } if *entity_id == entity_b),
    )
    .await
    .expect("Alpha is shown Beta");

    b.switch_class(ICEMAGE).await.unwrap();
    for tap in [&tap_a, &tap_b] {
        wait_for_record(tap, "the switch's update", |_| {
            !class_updates(tap, entity_b).is_empty()
        })
        .await;
    }
    let own = class_updates(&tap_b, entity_b);
    let seen = class_updates(&tap_a, entity_b);
    let own = UpdateView::parse(run(&own[0])).unwrap();
    let seen = UpdateView::parse(run(&seen[0])).unwrap();
    assert_eq!(own.wires().collect::<Vec<_>>(), SWITCH_ORDER);
    assert_eq!(seen.wires().collect::<Vec<_>>(), SWITCH_ORDER);

    // Every field the others get is the switcher's own, with the same value; the class
    // progression keeps only the active class for them, and both name the same abilities.
    for wire in SWITCH_ORDER {
        let mine = own.component(wire).unwrap();
        let theirs = seen.component(wire).unwrap();
        assert_eq!(theirs.sections().len(), mine.sections().len(), "{wire:#x}");
        for section in 0..theirs.sections().len() {
            for field in theirs.fields(section) {
                assert_eq!(
                    theirs.get(section, field),
                    mine.get(section, field),
                    "{wire:#x} section {section} field {field}"
                );
            }
        }
    }
    let class = seen.component(0x14).unwrap();
    assert_eq!(class.fields(0), [2]);
    assert_eq!(class.field(2), Some(Val::Int(ICEMAGE)));
    assert!(own.component(0x14).unwrap().fields(0).len() > 1);
    let abilities = prefab_ids(own.component(0x194).unwrap());
    assert!(!abilities.is_empty());
    assert_eq!(abilities, prefab_ids(seen.component(0x194).unwrap()));

    drop((a, b));
    harness.wait_for_sessions(0).await;
}

//! Equipping end to end (docs/gear-plan.md step 8): an admin grants trove-client a rolled hat, the
//! client equips it with `EquipItem`, and one update of its own entity carries the bag slot left,
//! the hat slot filled under a new id, the binding and the stats; `UnequipAndRemove` takes it back
//! to the bag the same way; a Shadow hat at level 1 is refused, nothing sent. Gear on the model
//! (step 9): two trove-clients see the hat one of them puts on, the style it puts over the hat
//! and the hat taken off, each as the rig's part at its key, the head's hat and 0x1B6 in place.
//! The items, the looks and the power ranks are made up; the players are the synthetic builder's.

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;

use trove_admin::results::InventoryReport;
use trove_admin::{AccountId, AccountRef, ContainerName, GearGrantParams, PrefabPath, Request};
use trove_client::{NetEvent, NetParam};
use trove_codec::RawMessage;
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::typed::Message;
use trove_content::tables::{
    Equip, Gear, ItemCatalog, ItemDef, PowerRankTable, StatRoll, item_rarity, item_type, slot_type,
};
use trove_entity::{Change, EntityView, UpdateView, Val};
use trove_world::WorldContent;
use trove_world::inventory::{ContainerKind, class_slot, global_slot};
use troved::HubEntry;
use troved::world::classes::CLASS_NUMBERS;
use troved::world::content::{GearLooks, ItemLook, PlayerBuilder, Style};

use support::e2e::*;
use support::*;

const GLYPH: u64 = 900_000_000_000_772;
const NAME: &str = "Zq Gear";
const HAT: &str = "equipment/zq_hat";
const SHADOW_HAT: &str = "equipment/zq_shadow_hat";
/// The equipment component, whose events `EquipItem` and `UnequipAndRemove` are (field 4 = 66).
const EQUIPMENT: u32 = 66;

fn hat(path: &str, rarity: i64) -> ItemDef {
    ItemDef {
        category: "Equipment".into(),
        rarity,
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

/// The placeholder content with the synthetic builder's items, a common hat and a Shadow hat, and
/// their rarities' power ranks.
fn content() -> Arc<WorldContent> {
    let mut items: Vec<ItemDef> = PlayerBuilder::synthetic()
        .starter_items()
        .into_iter()
        .map(|(kind, _, stack)| ItemDef {
            category: if kind == ContainerKind::Build {
                "Blocks"
            } else {
                "Equipment"
            }
            .into(),
            stackable: kind == ContainerKind::Build,
            ..ItemDef::new(&stack.prefab)
        })
        .collect();
    items.push(hat(HAT, item_rarity::COMMON));
    items.push(hat(SHADOW_HAT, item_rarity::SHADOW1));
    let placeholder = troved::world::tables::placeholder();
    Arc::new(
        Arc::unwrap_or_clone(placeholder)
            .with_items(ItemCatalog::from_items(items))
            .with_power_ranks(PowerRankTable {
                rows: BTreeMap::from([(1, 1), (8, 55)]),
            }),
    )
}

fn equip_event(name: &str, slot: i64) -> NetEvent {
    NetEvent {
        name: name.to_owned(),
        params: vec![NetParam::Int(slot)],
        constant: Some(EQUIPMENT),
    }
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

/// The own entity's updates that carry the equipment, each as its component runs.
fn equipment_updates(tap: &Tap, entity: u64) -> Vec<Vec<u8>> {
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
            let run = message.field(1)?.value.as_bytes()?.to_vec();
            UpdateView::parse(&run).ok()?.component(0x84)?;
            Some(run)
        })
        .collect()
}

async fn grant(
    admin: &mut trove_admin::AdminClient,
    id: u64,
    prefab: &str,
    rarity: u32,
) -> InventoryReport {
    serde_json::from_value(
        admin
            .call(&Request::GearGrant(GearGrantParams {
                account: AccountRef::Id(AccountId(id)),
                prefab: Some(PrefabPath::new(prefab).unwrap()),
                item_type: None,
                rarity: Some(rarity),
                level: Some(0),
                stats: Vec::new(),
                style: None,
                unchecked: false,
            }))
            .await
            .unwrap(),
    )
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_equip_and_its_removal_go_in_place_and_the_rules_refuse() {
    let mut harness = Harness::start_with(Options {
        world_content: Some(content()),
        ..Options::default()
    })
    .await;
    let id = harness.allow_and_skip(GLYPH, NAME).await;
    let tap = Tap::start(&harness, untouched()).await;
    let mut session = login_with(tap.as_addr(), client_config(GLYPH)).await;
    let own = session.own_entity_id().unwrap();
    let entity = own_entity(&tap);
    let view = EntityView::parse(&entity).unwrap();
    let Some(Val::Int(class)) = view.component(0x14).unwrap().get(0, 2) else {
        panic!("no active class");
    };
    let hat_at = class_slot(usize::try_from(class).unwrap(), slot_type::HAT).unwrap();
    let hat_global = global_slot(ContainerKind::Class, hat_at).unwrap();
    let mut admin = harness.admin().await;

    // A rolled common hat into the bag's first slot, then equipped from it.
    let granted = grant(&mut admin, id, HAT, 0).await;
    assert_eq!(granted.slots[0].container, ContainerName::Bag);
    let bag_slot = i64::from(granted.slots[0].slot);
    let asked = std::time::Instant::now();
    session
        .send_net_event(&equip_event("EquipItem", bag_slot))
        .await
        .unwrap();
    wait_for_record(&tap, "the equip's update", |_| {
        !equipment_updates(&tap, own).is_empty()
    })
    .await;
    // Not in the frame of the client's item tooltip (docs/research/client-crashes.md section 8).
    assert!(asked.elapsed() >= troved::world::EQUIP_ANSWER_DELAY);
    let run = equipment_updates(&tap, own).pop().unwrap();
    let update = UpdateView::parse(&run).unwrap();
    let wires: Vec<u64> = update.components().iter().map(|c| c.wire()).collect();
    assert_eq!(wires, [0x196, 0x1c0, 0x84, 0x0e]);
    for component in update.components() {
        assert!(component.notes().is_empty(), "{:#x}", component.wire());
    }
    let bag = update.component(0x196).unwrap().patch(0, 0).unwrap();
    assert_eq!(bag.entries.len(), 1);
    let worn = update.component(0x1c0).unwrap().patch(0, 0).unwrap();
    let [(at, Change::Update(Val::Obj(slot)))] = &worn.entries[..] else {
        panic!("not the hat slot: {:?}", worn.entries);
    };
    assert_eq!(*at, u64::try_from(hat_at).unwrap());
    assert!(matches!(slot.get(0, 0), Some(Val::Prefab { path, .. }) if path == HAT));
    let bindings = update.component(0x84).unwrap().patch(0, 0).unwrap();
    assert_eq!(
        bindings.entries,
        [(
            u64::try_from(slot_type::HAT).unwrap(),
            Change::Update(Val::Int(hat_global))
        )]
    );

    // Taken off into the bag: the slot empty, the binding −1, the hat's modifiers gone.
    session
        .send_net_event(&equip_event("UnequipAndRemove", hat_global))
        .await
        .unwrap();
    wait_for_record(&tap, "the removal's update", |_| {
        equipment_updates(&tap, own).len() >= 2
    })
    .await;
    let run = equipment_updates(&tap, own).pop().unwrap();
    let update = UpdateView::parse(&run).unwrap();
    let bindings = update.component(0x84).unwrap().patch(0, 0).unwrap();
    assert_eq!(
        bindings.entries,
        [(
            u64::try_from(slot_type::HAT).unwrap(),
            Change::Update(Val::Int(-1))
        )]
    );
    let modifiers = update.component(0x0e).unwrap().patch(0, 1).unwrap();
    assert!(!modifiers.removed.is_empty());

    // A Shadow hat needs level 10: refused, nothing sent, the hat still in the bag.
    let shadow = grant(&mut admin, id, SHADOW_HAT, 7).await;
    let shadow_slot = i64::from(shadow.slots[0].slot);
    session
        .send_net_event(&equip_event("EquipItem", shadow_slot))
        .await
        .unwrap();
    let listed: InventoryReport = serde_json::from_value(
        admin
            .call(&Request::InventoryList(trove_admin::AccountParams {
                account: AccountRef::Id(AccountId(id)),
            }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(
        listed
            .slots
            .iter()
            .any(|held| held.container == ContainerName::Bag
                && i64::from(held.slot) == shadow_slot
                && held.prefab.as_deref() == Some(SHADOW_HAT))
    );
    assert_eq!(equipment_updates(&tap, own).len(), 2);
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// A style over the hat.
const CROWN: &str = "zq_crown.blueprint";

/// The hub's players with a look for the hat: every class hangs a hat at `AP_hat`, the test's
/// hats have a model, and [`CROWN`] is a hat style.
fn dressed_hub() -> Arc<HubEntry> {
    use trove_content::tables::{Appearance, AttachPoint, appearance_type};
    let entries = CLASS_NUMBERS
        .iter()
        .map(|(number, _)| {
            (
                *number,
                vec![AttachPoint {
                    part: "AP_hat".into(),
                    effects: "AP_hat".into(),
                    item_type: item_type::HAT,
                    part_mode: 0,
                }],
            )
        })
        .collect();
    let hat = |blueprint: &str| ItemLook {
        blueprint: blueprint.into(),
        name_key: format!("${blueprint}"),
        description_key: String::new(),
        item_type: item_type::HAT,
        effects: String::new(),
    };
    let items = [
        (HAT.to_owned(), hat("zq_hat.blueprint")),
        (SHADOW_HAT.to_owned(), hat("zq_shadow_hat.blueprint")),
    ]
    .into();
    let crown = Style {
        appearance: Appearance {
            blueprint: CROWN.into(),
            name_key: "$zq_crown".into(),
            description_key: String::new(),
            appearance_type: appearance_type::HAT,
            tags: Vec::new(),
            prefab: String::new(),
        },
        item_type: item_type::HAT,
    };
    let players =
        PlayerBuilder::synthetic().with_looks(GearLooks::from_parts(entries, items, vec![crown]));
    Arc::new(HubEntry::synthetic_with(players, None).unwrap())
}

/// The updates of `entity` the tap saw going to its client, each as its component runs, that
/// carry the rig.
fn rig_updates(tap: &Tap, entity: u64) -> Vec<Vec<u8>> {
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
            let run = message.field(1)?.value.as_bytes()?.to_vec();
            UpdateView::parse(&run).ok()?.component(0x50)?;
            Some(run)
        })
        .collect()
}

/// What an update does to the rig: the keys it puts parts in, with their blueprints, and those it
/// removes.
fn rig_change(run: &[u8]) -> (Vec<(u64, String)>, Vec<u64>) {
    let update = UpdateView::parse(run).unwrap();
    let parts = update.component(0x50).unwrap().patch(0, 1).unwrap();
    let put = parts
        .entries
        .iter()
        .map(|(key, change)| match change {
            Change::Replace(Val::Obj(part)) => match part.get(0, 0) {
                Some(Val::Str(blueprint)) => (*key, blueprint.clone()),
                _ => (*key, String::new()),
            },
            other => panic!("{other:?}"),
        })
        .collect();
    (put, parts.removed)
}

fn wires(run: &[u8]) -> Vec<u64> {
    UpdateView::parse(run)
        .unwrap()
        .components()
        .iter()
        .map(|c| c.wire())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_players_see_each_others_hat_its_style_and_its_removal() {
    let mut harness = Harness::start_with(Options {
        world_content: Some(content()),
        content: Some(dressed_hub()),
        ..Options::default()
    })
    .await;
    let id = harness.allow_and_skip(GLYPH, NAME).await;
    harness.allow_and_skip(GLYPH + 1, "Zq Watcher").await;
    let (tap_a, tap_b) = (
        Tap::start(&harness, untouched()).await,
        Tap::start(&harness, untouched()).await,
    );
    let mut a = login_with(tap_a.as_addr(), client_config(GLYPH)).await;
    let mut b = login_with(tap_b.as_addr(), client_config(GLYPH + 1)).await;
    let own = a.own_entity_id().unwrap();
    b.wait_for_event(TIMEOUT, |event| {
        matches!(event, trove_client::Event::PlayerArrived { entity_id, .. } if *entity_id == own)
    })
    .await
    .unwrap();
    let mut admin = harness.admin().await;
    let granted = grant(&mut admin, id, HAT, 0).await;
    let bag_slot = i64::from(granted.slots[0].slot);

    // On: the hat's part at its key (0, the class's one point), the head's hat, to both.
    a.send_net_event(&equip_event("EquipItem", bag_slot))
        .await
        .unwrap();
    for tap in [&tap_a, &tap_b] {
        wait_for_record(tap, "the hat on the rig", |_| {
            !rig_updates(tap, own).is_empty()
        })
        .await;
        let run = rig_updates(tap, own).pop().unwrap();
        assert_eq!(
            rig_change(&run),
            (vec![(0, "zq_hat.blueprint".to_owned())], vec![])
        );
        let update = UpdateView::parse(&run).unwrap();
        assert_eq!(
            update.component(0xdc).unwrap().get(0, 8),
            Some(Val::Str("zq_hat.blueprint".into()))
        );
    }

    // The style over it, from the collections window: the part replaced at its key, the class's
    // styles, the head; the hat changed in place, its new look to its owner alone.
    a.send_net_event(&NetEvent {
        name: "Equip".to_owned(),
        params: vec![
            NetParam::Int(0),
            NetParam::Text(CROWN.as_bytes().to_vec().into()),
        ],
        constant: Some(222),
    })
    .await
    .unwrap();
    for (tap, owner) in [(&tap_a, true), (&tap_b, false)] {
        wait_for_record(tap, "the style on the rig", |_| {
            rig_updates(tap, own).len() >= 2
        })
        .await;
        let run = rig_updates(tap, own).pop().unwrap();
        assert_eq!(wires(&run), [0x1c0, 0x50, 0x1b6, 0xdc]);
        assert_eq!(rig_change(&run), (vec![(0, CROWN.to_owned())], vec![]));
        let update = UpdateView::parse(&run).unwrap();
        let slot = update.component(0x1c0).unwrap().patch(0, 0).unwrap();
        let [(_, Change::Update(Val::Obj(slot)))] = &slot.entries[..] else {
            panic!("one slot: {:?}", slot.entries);
        };
        let Some(Val::Patch { changes }) = slot.get(0, 0) else {
            panic!("not changed in place: {slot:?}");
        };
        assert_eq!(changes.is_empty(), !owner);
    }

    // Off into the bag: the part removed, to both.
    let entity = own_entity(&tap_a);
    let view = EntityView::parse(&entity).unwrap();
    let Some(Val::Int(class)) = view.component(0x14).unwrap().get(0, 2) else {
        panic!("no active class");
    };
    let hat_at = class_slot(usize::try_from(class).unwrap(), slot_type::HAT).unwrap();
    let hat_global = global_slot(ContainerKind::Class, hat_at).unwrap();
    a.send_net_event(&equip_event("UnequipAndRemove", hat_global))
        .await
        .unwrap();
    for tap in [&tap_a, &tap_b] {
        wait_for_record(tap, "the hat off the rig", |_| {
            rig_updates(tap, own).len() >= 3
        })
        .await;
        let run = rig_updates(tap, own).pop().unwrap();
        assert_eq!(rig_change(&run), (vec![], vec![0]));
    }
    drop(a);
    drop(b);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

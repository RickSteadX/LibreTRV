//! Equipping end to end (docs/gear-plan.md step 8): an admin grants trove-client a rolled hat, the
//! client equips it with `EquipItem`, and one update of its own entity carries the bag slot left,
//! the hat slot filled under a new id, the binding and the stats; `UnequipAndRemove` takes it back
//! to the bag the same way; a Shadow hat at level 1 is refused, nothing sent. Gear on the model
//! (step 9): two trove-clients see the hat one of them puts on, the style it puts over the hat
//! and the hat taken off, each as the rig's part at its key, the head's hat and 0x1B6 in place.
//! Upgrades (gear upgrade steps F3 to F7): a piece stored before the official form logs in with
//! its amounts, a star at a Forge patches a piece in place for its flux, the rarity step keeps a
//! worn piece's amounts and unbinds it below its new level, at a login too, the Chaos Forge draws
//! a piece's last stats anew, and the Enchanted Forge adds a stat, boosts it, lowers the required
//! level and puts an aura on a worn sword, which its rig shows (F8), and names the next aura
//! before it is paid for (F9). The items, the looks, the auras and the power ranks are made up; the players are the
//! synthetic builder's.

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Value, json};

use trove_admin::results::InventoryReport;
use trove_admin::{
    AccountId, AccountRef, ContainerName, DisplayName, GearGrantParams, LevelSetParams, PrefabPath,
    Request,
};
use trove_client::{NetEvent, NetParam};
use trove_codec::RawMessage;
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::typed::Message;
use trove_content::tables::{
    Equip, Gear, ItemCatalog, ItemDef, ItemUpgrades, Material, Offer, PowerRankTable, StatRoll,
    Station, StationBook, UpgradeStation, item_rarity, item_type, slot_type, upgrade_station,
    upgrade_type,
};
use trove_entity::{Change, EntityView, UpdateView, Val};
use trove_store::ItemRow;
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
/// A Stellar1 hat whose prefab asks 2 levels more than its rarity (0x100 field 1).
const STELLAR_HAT: &str = "equipment/zq_stellar_hat";
const RING: &str = "equipment/zq_ring";
const FLUX: &str = "item/zq_flux";
const TENTACLE: &str = "item/zq_tentacle";
const PEARL: &str = "item/zq_pearl";
const TOME: &str = "item/zq_tome";
const GLIM: &str = "item/zq_glim";
/// A Radiant1 sword and spear.
const SWORD: &str = "equipment/zq_sword";
const SPEAR: &str = "equipment/zq_spear";
/// The rarity step's materials: cores, souls and deepstone.
const MYSTIC: [&str; 3] = ["item/zq_core", "item/zq_soul", "item/zq_deepstone"];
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

/// The placeholder content with the synthetic builder's items, a common hat, a Shadow hat, a
/// Stellar hat, a ring, a sword, a spear, flux, a tentacle, a pearl, a tome, Glim and the rarity
/// step's materials, and the power ranks of Common, Shadow1, Crystal5 and Mystic1.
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
    let mut stellar = hat(STELLAR_HAT, item_rarity::STELLAR1);
    stellar.gear.as_mut().unwrap().level_requirement = 2;
    items.push(stellar);
    let mut ring = hat(RING, item_rarity::COMMON);
    ring.item_type = item_type::RING_MAX_HEALTH;
    ring.equip.as_mut().unwrap().slot_type = slot_type::RING;
    items.push(ring);
    for (path, item_type) in [
        (SWORD, item_type::WEAPON_MELEE),
        (SPEAR, item_type::WEAPON_SPEAR),
    ] {
        let mut weapon = hat(path, item_rarity::RADIANT1);
        weapon.item_type = item_type;
        weapon.equip.as_mut().unwrap().slot_type = slot_type::WEAPON;
        items.push(weapon);
    }
    let materials = [FLUX, TENTACLE, PEARL, TOME, GLIM];
    items.extend(materials.iter().chain(&MYSTIC).map(|path| ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(path)
    }));
    let placeholder = troved::world::tables::placeholder();
    Arc::new(
        Arc::unwrap_or_clone(placeholder)
            .with_items(ItemCatalog::from_items(items))
            .with_power_ranks(PowerRankTable {
                rows: BTreeMap::from([(1, 1), (8, 55), (27, 1000), (28, 1300)]),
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

/// The own entity in the tap's last `WORLD_LOCAL_PLAYER_LOADED`.
fn own_entity(tap: &Tap) -> Vec<u8> {
    let loaded: RawMessage = tap
        .messages(Leg::World, Dir::ToClient)
        .into_iter()
        .rfind(|message| message.type_id == wire::WorldLocalPlayerLoaded::TYPE_ID)
        .expect("a WORLD_LOCAL_PLAYER_LOADED");
    loaded.field(2).unwrap().value.as_bytes().unwrap().to_vec()
}

/// The own entity's updates that carry component `wire`, each as its component runs.
fn own_updates(tap: &Tap, entity: u64, wire: u64) -> Vec<Vec<u8>> {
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
            UpdateView::parse(&run).ok()?.component(wire)?;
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
        !own_updates(&tap, own, 0x84).is_empty()
    })
    .await;
    // Not in the frame of the client's item tooltip (docs/research/client-crashes.md section 8).
    assert!(asked.elapsed() >= troved::world::EQUIP_ANSWER_DELAY);
    let run = own_updates(&tap, own, 0x84).pop().unwrap();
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
        own_updates(&tap, own, 0x84).len() >= 2
    })
    .await;
    let run = own_updates(&tap, own, 0x84).pop().unwrap();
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
    assert_eq!(own_updates(&tap, own, 0x84).len(), 2);
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// Gear upgrade step F3: a piece stored before the official form logs in with its amounts as
/// stored and its rolls in that form.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stored_legacy_piece_logs_in_in_the_official_form_with_its_amounts() {
    const LEGACY: u64 = 900_000_000_000_773;
    // A level-3 hat with its primary and a secondary, each value its amount then: 10/13 of it
    // is its 0-star value and 15/13 its 5-star value. Its secondaries were not counted then.
    let roll =
        |stat, value| json!({"stat": stat, "op": 1, "boosts": 0, "value": value, "top": value});
    let modifier = |stat, amount| json!({"stat": stat, "op": 1, "amount": amount, "label": "", "flags": 3, "depth_factor": 0.0, "depth_mode": 0, "added": 0.0});
    let data = json!({"gear": {"rarity": 1, "level": 3,
        "rolls": [roll(2, 130.0), roll(15, 6.5)],
        "stats": [modifier(2, 130.0), modifier(15, 6.5)], "look": null}});
    let prepare = move |store: &mut trove_store::Store| {
        let admin = trove_store::Actor::Admin { uid: 0, pid: 1 };
        let account = store
            .accounts()
            .allow(admin, &LEGACY.to_string(), Some(NAME));
        let account = account.unwrap().id;
        store.import().skip(admin, account).unwrap();
        let row = trove_store::ItemRow {
            container: ContainerKind::Adventure.index(),
            slot: 0,
            prefab: HAT.into(),
            count: 1,
            data: Some(data),
        };
        store.items().write(account, &[row], &[]).unwrap();
    };
    let mut harness = Harness::start_with(Options {
        world_content: Some(content()),
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    let tap = Tap::start(&harness, untouched()).await;
    let session = login_with(tap.as_addr(), client_config(LEGACY)).await;
    let entity = own_entity(&tap);
    let view = EntityView::parse(&entity).unwrap();
    let Some(Val::List(bag)) = view.component(0x196).unwrap().get(0, 0) else {
        panic!("no bag");
    };
    let Val::Obj(slot) = &bag[0] else {
        panic!("not a slot");
    };
    let Some(Val::Prefab { overrides, .. }) = slot.get(0, 0) else {
        panic!("not a prefab pointer");
    };
    let delta = |wire| {
        let (_, body) = overrides.iter().find(|(at, _)| *at == wire).unwrap();
        trove_entity::ComponentView::parse_delta(wire, body).unwrap()
    };
    // Fields `nums` of each object of a list.
    let read = |list: Option<Val>, nums: &[u64]| -> Vec<Vec<Option<Val>>> {
        let Some(Val::List(list)) = list else {
            panic!("not a list");
        };
        let fields = |obj: &Val| match obj {
            Val::Obj(obj) => nums.iter().map(|&n| obj.get(0, n).cloned()).collect(),
            _ => Vec::new(),
        };
        list.iter().map(fields).collect()
    };
    let float = |value| Some(Val::F32(value));
    assert_eq!(
        read(delta(0x82).field(1), &[2]),
        [[float(130.0)], [float(6.5)]]
    );
    let gear = delta(0x100);
    assert_eq!(
        read(gear.field(8), &[4, 8, 9]),
        [
            [Some(Val::Bool(true)), float(100.0), float(150.0)],
            [None, float(5.0), float(7.5)],
        ]
    );
    assert_eq!(
        [1, 3, 6, 9, 10].map(|field| gear.field(field)),
        [None, Some(Val::Int(1)), Some(Val::Int(5)), None, None]
    );
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// The placeholder station as an upgrade station of `kind` offering each of `offered`'s types for
/// its materials, with the upgrade table's `costs`, over [`content`]'s items.
fn forge_content(
    kind: i64,
    offered: &[(i64, Vec<Material>)],
    costs: BTreeMap<i64, BTreeMap<i64, Vec<Material>>>,
) -> WorldContent {
    let offers = (0..14)
        .map(|upgrade| {
            let offer = offered.iter().find(|(offered, _)| *offered == upgrade);
            Offer {
                materials: offer
                    .map(|(_, materials)| materials.clone())
                    .unwrap_or_default(),
                offered: offer.is_some(),
            }
        })
        .collect();
    let station = Station {
        upgrades: Some(UpgradeStation { kind, offers }),
        ..Station::default()
    };
    let mut content = Arc::unwrap_or_clone(content());
    content.stations = StationBook::from_stations([(FORGE.1.to_owned(), station)]);
    content.upgrades = ItemUpgrades {
        costs,
        ..ItemUpgrades::default()
    };
    content
}

/// The placeholder station's item and the object it places, the forge tests' forge.
const FORGE: (&str, &str) = troved::world::tables::PLACEHOLDER_OBJECTS[0];

/// A row of `count` of `prefab` in `slot` of `kind`, with `data`.
fn row(kind: ContainerKind, slot: u32, prefab: &str, count: u32, data: Option<Value>) -> ItemRow {
    let (container, prefab) = (kind.index(), prefab.into());
    ItemRow {
        container,
        slot,
        prefab,
        count,
        data,
    }
}

/// trove-client logged in as `glyph`, whose store holds `rows`, with `content` (and `hub`'s
/// players when given), standing outside the hub's plaza two blocks from a forge an admin placed:
/// the harness, the tap, the session and the forge's entity id.
async fn at_forge(
    glyph: u64,
    content: WorldContent,
    rows: Vec<ItemRow>,
    hub: Option<Arc<HubEntry>>,
) -> (Harness, Tap, trove_client::Session, i64) {
    use trove_client::{Movement, Vec3};

    let prepare = move |store: &mut trove_store::Store| {
        let admin = trove_store::Actor::Admin { uid: 0, pid: 1 };
        let account = store
            .accounts()
            .allow(admin, &glyph.to_string(), Some(NAME));
        let account = account.unwrap().id;
        store.import().skip(admin, account).unwrap();
        store.items().write(account, &rows, &[]).unwrap();
    };
    let harness = Harness::start_with(Options {
        world_content: Some(Arc::new(content)),
        content: hub,
        prepare: Some(Box::new(prepare)),
        ..Options::default()
    })
    .await;
    let tap = Tap::start(&harness, untouched()).await;
    let mut session = login_with(tap.as_addr(), client_config(glyph)).await;
    let (position, velocity) = (
        Vec3 {
            x: 103.5,
            y: 85.0,
            z: 64.5,
        },
        Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
    );
    let step = Movement { position, velocity };
    session.send_movement(&step).await.unwrap();
    let forge = place_forge(&harness, &tap, [105, 85, 64]).await;
    (harness, tap, session, forge)
}

/// A forge an admin placed at `at` in the hub: the entity id of its spawn to `tap`'s client.
async fn place_forge(harness: &Harness, tap: &Tap, at: [i32; 3]) -> i64 {
    use trove_admin::{WorldName, WorldPlaceObjectParams, WorldRef};

    let forges = || -> Vec<i64> {
        let spawns = tap.messages(Leg::World, Dir::ToClient);
        let shown = spawns
            .iter()
            .filter_map(troved::reading::parse_object_spawn);
        shown
            .filter(|object| object.asset_path.as_deref() == Some(FORGE.1))
            .map(|object| i64::try_from(object.entity).unwrap())
            .collect()
    };
    let before = forges().len();
    let place = WorldPlaceObjectParams {
        world: WorldRef::Name(WorldName::new("hub").unwrap()),
        prefab: PrefabPath::new(FORGE.0).unwrap(),
        at,
        rotation: None,
    };
    let mut admin = harness.admin().await;
    admin.call(&Request::WorldPlaceObject(place)).await.unwrap();
    wait_for_record(tap, "the forge's spawn", |_| forges().len() > before).await;
    forges()[before]
}

/// `UpgradeItem (global slot, 8, upgrade, forge, "", −1)` on the own 0x126 (field 4 = 147).
fn upgrade_item(slot: i64, upgrade: i64, forge: i64) -> NetEvent {
    let params = vec![
        NetParam::Int(slot),
        NetParam::Int(8),
        NetParam::Int(upgrade),
        NetParam::Int64(forge),
        NetParam::Text(Vec::new().into()),
        NetParam::Int(-1),
    ];
    let constant = Some(147);
    NetEvent {
        name: "UpgradeItem".into(),
        params,
        constant,
    }
}

/// Gear upgrade step F4: `UpgradeItem (bag slot, 8, 1, forge, "", −1)` at a Forge gives a piece a
/// star for its flux, no sooner than the tooltip's delay: one update with the flux taken and the
/// piece patched in place, at its new level and its amount by the client's formula. The requests
/// sent first take and send nothing: a piece at 5 stars, a forge out of reach, a booster, a piece
/// whose star asks a tentacle the player lacks and one whose star the table does not price.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_star_at_the_forge_takes_its_flux_and_patches_the_piece_in_place() {
    // A Common star costs 2 flux, a sixth too, so only the rule refuses it; an Uncommon one a
    // tentacle and 2 flux; a Rare one is not listed.
    let flux = || Material {
        prefab: FLUX.into(),
        count: 2,
    };
    let tentacle = Material {
        prefab: TENTACLE.into(),
        count: 1,
    };
    let common = (0..=6).map(|stars| (stars, vec![flux()])).collect();
    let uncommon = BTreeMap::from([(1, vec![tentacle, flux()])]);
    let costs = BTreeMap::from([
        (item_rarity::COMMON, common),
        (item_rarity::UNCOMMON, uncommon),
    ]);
    let offered = [(upgrade_type::ADD_QUALITY, Vec::new())];
    let content = forge_content(upgrade_station::FORGE, &offered, costs);
    // In the bag hats of 100 at 0 stars and 150 at 5: Common at 0, at 5 and at 0 stars again,
    // Uncommon and Rare at 0; 5 flux. Each refused request names its own hat, so one answered
    // shows before the star's.
    let modifier = |amount| json!({"stat": 2, "op": 1, "amount": amount, "label": "", "flags": 3, "depth_factor": 0.0, "depth_mode": 0, "added": 0.0});
    let piece = |rarity, level, amount| {
        Some(json!({"gear": {"rarity": rarity, "level": level, "form": 1,
        "rolls": [{"stat": 2, "op": 1, "boosts": 0, "value": 100.0, "top": 150.0}],
        "stats": [modifier(amount)], "look": null}}))
    };
    let pieces = [
        piece(item_rarity::COMMON, 0, 100.0),
        piece(item_rarity::COMMON, 5, 150.0),
        piece(item_rarity::COMMON, 0, 100.0),
        piece(item_rarity::UNCOMMON, 0, 100.0),
        piece(item_rarity::RARE, 0, 100.0),
    ];
    let mut rows: Vec<ItemRow> = (0..)
        .zip(pieces)
        .map(|(slot, piece)| row(ContainerKind::Adventure, slot, HAT, 1, piece))
        .collect();
    rows.push(row(ContainerKind::Currency, 0, FLUX, 5, None));
    let (mut harness, tap, mut session, forge) =
        at_forge(900_000_000_000_774, content, rows, None).await;
    // Twice the station reach (tuning.yaml's 12) and more from the player.
    let far = place_forge(&harness, &tap, [135, 85, 64]).await;
    let own = session.own_entity_id().unwrap();
    let star = |slot, forge| upgrade_item(slot, upgrade_type::ADD_QUALITY, forge);
    let mut boosted = star(2, forge);
    boosted.params[4] = NetParam::Text(FLUX.as_bytes().to_vec().into());
    for refused in [
        star(1, forge),
        star(2, far),
        boosted,
        star(3, forge),
        star(4, forge),
    ] {
        session.send_net_event(&refused).await.unwrap();
    }
    let asked = std::time::Instant::now();
    session.send_net_event(&star(0, forge)).await.unwrap();
    wait_for_record(&tap, "the star's update", |_| {
        !own_updates(&tap, own, 0x196).is_empty()
    })
    .await;
    assert!(asked.elapsed() >= troved::world::EQUIP_ANSWER_DELAY);
    let runs = own_updates(&tap, own, 0x196);
    assert_eq!(runs.len(), 1, "a refused request was answered");
    let update = UpdateView::parse(&runs[0]).unwrap();
    let wires: Vec<u64> = update.components().iter().map(|c| c.wire()).collect();
    assert_eq!(wires, [0x196, 0x120]);
    let currency = update.component(0x120).unwrap().patch(0, 0).unwrap();
    let left = Val::Obj(trove_entity::Obj::new().with(1, Val::Int(3)));
    assert_eq!(currency.entries, [(0, Change::Update(left))]);
    let bag = update.component(0x196).unwrap().patch(0, 0).unwrap();
    let [(0, Change::Update(Val::Obj(slot)))] = &bag.entries[..] else {
        panic!("not the first slot alone: {:?}", bag.entries);
    };
    assert_eq!(slot.get(0, 1), None, "a count");
    let Some(Val::Patch { changes }) = slot.get(0, 0) else {
        panic!("not changed in place: {slot:?}");
    };
    let delta = |wire| {
        let (_, body) = changes.iter().find(|(at, _)| *at == wire).unwrap();
        trove_entity::ComponentView::parse_delta(wire, body).unwrap()
    };
    assert_eq!(delta(0x100).get(0, 7), Some(Val::Int(1)));
    // 100 + 0.2 × (150 − 100).
    let Some(Val::List(stats)) = delta(0x82).field(1) else {
        panic!("no stats");
    };
    let [Val::Obj(stat)] = &stats[..] else {
        panic!("not one stat: {stats:?}");
    };
    assert_eq!(stat.get(0, 2), Some(&Val::F32(110.0)));
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// Gear upgrade step F5: the rarity step (type 3) of a worn Crystal5 hat at 5 stars takes its
/// materials and patches the hat in place at Mystic1 and 0 stars, its roll's 0-star value its old
/// 5-star value, so its amount stays. At class level 25 the hat, which now asks for 30, is unbound
/// and its modifiers go; at 30 another hat's step leaves its binding, stats and power rank alone.
/// Back at 25, a login leaves the worn Mystic1 hat unbound, and so does a class switch and back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_rarity_step_keeps_the_amounts_and_unbinds_a_hat_the_class_cannot_wear() {
    const STEPPED: u64 = 900_000_000_000_775;
    // The step to Mystic1 costs 250 cores, 25 souls and 100 deepstone; Common's key 0 lists it.
    let cost: Vec<Material> = MYSTIC
        .iter()
        .zip([250, 25, 100])
        .map(|(prefab, count)| Material {
            prefab: (*prefab).into(),
            count,
        })
        .collect();
    let costs = BTreeMap::from([
        (item_rarity::COMMON, BTreeMap::from([(0, cost.clone())])),
        (item_rarity::MYSTIC1, BTreeMap::from([(0, cost)])),
    ]);
    let step = [(upgrade_type::INCREASE_RARITY, Vec::new())];
    let mut content = forge_content(upgrade_station::FORGE, &step, costs);
    content.upgrades.rarity_from = item_rarity::CRYSTAL5;
    // In the bag two Crystal5 hats at 5 stars of 100 at 0 stars and 150 at 5; 600 of each material.
    let modifier = json!({"stat": 2, "op": 1, "amount": 150.0, "label": "", "flags": 3, "depth_factor": 0.0, "depth_mode": 0, "added": 0.0});
    let piece = json!({"gear": {"rarity": item_rarity::CRYSTAL5, "level": 5, "form": 1,
        "rolls": [{"stat": 2, "op": 1, "boosts": 0, "value": 100.0, "top": 150.0}],
        "stats": [modifier], "look": null}});
    let mut rows: Vec<ItemRow> = (0..2)
        .map(|slot| row(ContainerKind::Adventure, slot, HAT, 1, Some(piece.clone())))
        .collect();
    rows.extend(
        (0..)
            .zip(MYSTIC)
            .map(|(slot, prefab)| row(ContainerKind::Currency, slot, prefab, 600, None)),
    );
    let (mut harness, tap, mut session, forge) = at_forge(STEPPED, content, rows, None).await;
    let own = session.own_entity_id().unwrap();
    let entity = own_entity(&tap);
    let view = EntityView::parse(&entity).unwrap();
    let Some(Val::Int(class)) = view.component(0x14).unwrap().get(0, 2) else {
        panic!("no active class");
    };
    let hat_at = class_slot(usize::try_from(class).unwrap(), slot_type::HAT).unwrap();
    let hat_global = global_slot(ContainerKind::Class, hat_at).unwrap();
    let mut admin = harness.admin().await;
    for (round, level) in [25, 30].into_iter().enumerate() {
        // At `level`, the bag's next hat put on, then stepped.
        let account = AccountRef::Name(DisplayName::new(NAME).unwrap());
        let set = LevelSetParams {
            account,
            level,
            class: None,
        };
        admin.call(&Request::LevelSet(set)).await.unwrap();
        let bag = global_slot(ContainerKind::Adventure, round).unwrap();
        let wear = equip_event("EquipItem", bag);
        session.send_net_event(&wear).await.unwrap();
        wait_for_record(&tap, "the equip's update", |_| {
            own_updates(&tap, own, 0x84).len() > 2 * round
        })
        .await;
        let step = upgrade_item(hat_global, upgrade_type::INCREASE_RARITY, forge);
        session.send_net_event(&step).await.unwrap();
        wait_for_record(&tap, "the step's update", |_| {
            own_updates(&tap, own, 0x120).len() > round
        })
        .await;
        let run = &own_updates(&tap, own, 0x120)[round];
        let update = UpdateView::parse(run).unwrap();
        let wires: Vec<u64> = update.components().iter().map(|c| c.wire()).collect();
        let unbound = level == 25;
        let expected: &[u64] = if unbound {
            &[0x1c0, 0x120, 0x84, 0x0e]
        } else {
            &[0x1c0, 0x120]
        };
        assert_eq!(wires, expected, "at level {level}");
        let currency = update.component(0x120).unwrap().patch(0, 0).unwrap();
        let left = [[350, 575, 500], [100, 550, 400]][round].map(|count| {
            Change::Update(Val::Obj(trove_entity::Obj::new().with(1, Val::Int(count))))
        });
        assert_eq!(currency.entries, (0..).zip(left).collect::<Vec<_>>());
        let worn = update.component(0x1c0).unwrap().patch(0, 0).unwrap();
        let [(at, Change::Update(Val::Obj(slot)))] = &worn.entries[..] else {
            panic!("not the hat slot alone: {:?}", worn.entries);
        };
        assert_eq!(*at, u64::try_from(hat_at).unwrap());
        let Some(Val::Patch { changes }) = slot.get(0, 0) else {
            panic!("not changed in place: {slot:?}");
        };
        let delta = |wire| {
            let (_, body) = changes.iter().find(|(at, _)| *at == wire).unwrap();
            trove_entity::ComponentView::parse_delta(wire, body).unwrap()
        };
        assert_eq!(delta(0x62).get(0, 9), Some(Val::Int(item_rarity::MYSTIC1)));
        let gear = delta(0x100);
        assert_eq!(gear.get(0, 7), Some(Val::Int(0)));
        // 0 stars of 150 to 225 (150 × 1.5, tuning's gain), as 5 stars of 100 to 150 were.
        let only = |list| match list {
            Some(Val::List(list)) if list.len() == 1 => list[0].clone(),
            other => panic!("not one: {other:?}"),
        };
        let Val::Obj(roll) = only(gear.field(8)) else {
            panic!("not a roll");
        };
        assert_eq!(roll.get(0, 8), Some(&Val::F32(150.0)));
        assert_eq!(roll.get(0, 9), Some(&Val::F32(225.0)));
        let Val::Obj(stat) = only(delta(0x82).field(1)) else {
            panic!("not a stat");
        };
        assert_eq!(stat.get(0, 2), Some(&Val::F32(150.0)));
        if unbound {
            let bindings = update.component(0x84).unwrap().patch(0, 0).unwrap();
            let hat = u64::try_from(slot_type::HAT).unwrap();
            assert_eq!(bindings.entries, [(hat, Change::Update(Val::Int(-1)))]);
            let modifiers = update.component(0x0e).unwrap().patch(0, 1).unwrap();
            assert!(!modifiers.removed.is_empty());
        }
    }
    let account = AccountRef::Name(DisplayName::new(NAME).unwrap());
    let set = LevelSetParams {
        account,
        level: 25,
        class: None,
    };
    admin.call(&Request::LevelSet(set)).await.unwrap();
    drop(session);
    harness.wait_for_sessions(0).await;
    let mut session = login_with(tap.as_addr(), client_config(STEPPED)).await;
    let entity = own_entity(&tap);
    let view = EntityView::parse(&entity).unwrap();
    let Some(Val::List(bindings)) = view.component(0x84).unwrap().get(0, 0) else {
        panic!("no bindings");
    };
    assert_eq!(
        bindings[usize::try_from(slot_type::HAT).unwrap()],
        Val::Int(-1)
    );
    // A switch to another class and back leaves it unbound too.
    let own = session.own_entity_id().unwrap();
    let (switches, binds) = (
        own_updates(&tap, own, 0x14).len(),
        own_updates(&tap, own, 0x84).len(),
    );
    let other = CLASS_NUMBERS.iter().find(|(number, _)| *number != class);
    for to in [other.unwrap().0, class] {
        session.switch_class(to).await.unwrap();
    }
    let back = |run: &Vec<u8>| {
        let update = UpdateView::parse(run).unwrap();
        update.component(0x14).unwrap().get(0, 2) == Some(Val::Int(class))
    };
    wait_for_record(&tap, "the switch back", |_| {
        own_updates(&tap, own, 0x14)[switches..].iter().any(back)
    })
    .await;
    let hat = u64::try_from(slot_type::HAT).unwrap();
    for run in &own_updates(&tap, own, 0x84)[binds..] {
        let update = UpdateView::parse(run).unwrap();
        let bindings = update.component(0x84).unwrap().patch(0, 0).unwrap();
        let bound = (hat, Change::Update(Val::Int(hat_global)));
        assert!(!bindings.entries.contains(&bound), "a switch bound the hat");
    }
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// Gear upgrade step F6: PickNewStats (type 4) at a Chaos Forge takes its tentacle and flux and
/// draws a Shadow hat's third and fourth stats anew, each from its place's group, no stat twice,
/// their boosts and the hat's stars kept; its first two stay as they were. A ring's request, sent
/// first, takes and sends nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_chaos_forge_draws_the_last_stats_anew_and_spares_the_first_two_and_rings() {
    use trove_world::gear::{GearKind, StatKind, secondary_groups, stat_kind};

    // The Chaos Forge's own cost: a tentacle and 10 flux.
    let cost = vec![
        Material {
            prefab: TENTACLE.into(),
            count: 1,
        },
        Material {
            prefab: FLUX.into(),
            count: 10,
        },
    ];
    let offered = [(upgrade_type::PICK_NEW_STATS, cost)];
    let content = forge_content(upgrade_station::CHAOS_FORGE, &offered, BTreeMap::new());
    // In the bag a Shadow1 hat at 3 stars and a ring, each with a primary and three secondaries of
    // 0, 1, 1 and 2 boosts; 2 tentacles and 15 flux.
    let kinds = [
        stat_kind::MAXIMUM_HEALTH,
        stat_kind::ATTACK_SPEED,
        stat_kind::MAGIC_FIND,
        stat_kind::CRITICAL_DAMAGE,
    ];
    let boosts = [0, 1, 1, 2];
    let rolls: Vec<Value> = kinds
        .iter()
        .zip(boosts)
        .map(|(kind, boosts)| json!({"stat": kind.stat, "op": kind.op, "boosts": boosts, "value": 10.0, "top": 15.0}))
        .collect();
    let stats: Vec<Value> = kinds
        .iter()
        .map(|kind| json!({"stat": kind.stat, "op": kind.op, "amount": 13.0, "label": "", "flags": 3, "depth_factor": 0.0, "depth_mode": 0, "added": 0.0}))
        .collect();
    let piece = json!({"gear": {"rarity": item_rarity::SHADOW1, "level": 3, "secondaries": 3,
        "form": 1, "rolls": rolls, "stats": stats, "look": null}});
    let rows = vec![
        row(
            ContainerKind::Adventure,
            0,
            SHADOW_HAT,
            1,
            Some(piece.clone()),
        ),
        row(ContainerKind::Adventure, 1, RING, 1, Some(piece)),
        row(ContainerKind::Currency, 0, TENTACLE, 2, None),
        row(ContainerKind::Currency, 1, FLUX, 15, None),
    ];
    let (mut harness, tap, mut session, forge) =
        at_forge(900_000_000_000_776, content, rows, None).await;
    let own = session.own_entity_id().unwrap();
    for at in [1, 0] {
        let slot = global_slot(ContainerKind::Adventure, at).unwrap();
        let chaos = upgrade_item(slot, upgrade_type::PICK_NEW_STATS, forge);
        session.send_net_event(&chaos).await.unwrap();
    }
    wait_for_record(&tap, "the reroll's update", |_| {
        !own_updates(&tap, own, 0x196).is_empty()
    })
    .await;
    let runs = own_updates(&tap, own, 0x196);
    assert_eq!(runs.len(), 1, "the ring was answered");
    let update = UpdateView::parse(&runs[0]).unwrap();
    let currency = update.component(0x120).unwrap().patch(0, 0).unwrap();
    let left = [1, 5]
        .map(|count| Change::Update(Val::Obj(trove_entity::Obj::new().with(1, Val::Int(count)))));
    assert_eq!(currency.entries, (0..).zip(left).collect::<Vec<_>>());
    let bag = update.component(0x196).unwrap().patch(0, 0).unwrap();
    let [(0, Change::Update(Val::Obj(slot)))] = &bag.entries[..] else {
        panic!("not the hat's slot alone: {:?}", bag.entries);
    };
    let Some(Val::Patch { changes }) = slot.get(0, 0) else {
        panic!("not changed in place: {slot:?}");
    };
    let delta = |wire| {
        let (_, body) = changes.iter().find(|(at, _)| *at == wire).unwrap();
        trove_entity::ComponentView::parse_delta(wire, body).unwrap()
    };
    let gear = delta(0x100);
    assert_eq!(gear.get(0, 7), Some(Val::Int(3)), "the stars");
    let Some(Val::List(after)) = gear.field(8) else {
        panic!("no rolls");
    };
    // A roll's or a stat's kind, by the fields of its stat and its operation.
    let kind = |value: &Val, (stat, op)| match value {
        Val::Obj(object) => match (object.get(0, stat), object.get(0, op)) {
            (Some(Val::Int(stat)), Some(Val::Int(op))) => StatKind {
                stat: *stat,
                op: *op,
            },
            other => panic!("no stat: {other:?}"),
        },
        other => panic!("not an object: {other:?}"),
    };
    let roll_kinds: Vec<StatKind> = after.iter().map(|roll| kind(roll, (0, 3))).collect();
    // The first two as they were: stat, operation, boosts, 0-star and 5-star values.
    for (at, roll) in after.iter().enumerate().take(2) {
        let Val::Obj(roll) = roll else {
            panic!("not a roll: {roll:?}");
        };
        let (stat, op) = (kinds[at].stat, kinds[at].op);
        let kept = [
            Val::Int(stat),
            Val::Int(op),
            Val::Int(boosts[at]),
            Val::F32(10.0),
            Val::F32(15.0),
        ];
        let fields = [0, 3, 7, 8, 9].map(|field| roll.get(0, field).cloned());
        assert_eq!(fields, kept.map(Some), "roll {at}");
    }
    // The third from the second group and the fourth from the first, as new pieces roll them,
    // with their boosts; no stat twice.
    let groups = secondary_groups(GearKind::Hat, item_rarity::SHADOW1);
    for (at, group) in [(2, groups[1]), (3, groups[0])] {
        assert!(group.contains(&roll_kinds[at]), "roll {at} off its group");
        let Val::Obj(roll) = &after[at] else {
            panic!("not a roll");
        };
        assert_eq!(
            roll.get(0, 7),
            Some(&Val::Int(boosts[at])),
            "roll {at}'s boosts"
        );
        assert_ne!(roll.get(0, 8), Some(&Val::F32(10.0)), "roll {at} not drawn");
    }
    let mut distinct = roll_kinds.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), 4, "a stat twice: {roll_kinds:?}");
    // The stats follow the rolls.
    let Some(Val::List(stats)) = delta(0x82).field(1) else {
        panic!("no stats");
    };
    let stat_kinds: Vec<StatKind> = stats.iter().map(|stat| kind(stat, (0, 1))).collect();
    assert_eq!(stat_kinds, roll_kinds);
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// Gear upgrade step F7: at an Enchanted Forge a pearl gives a Stellar hat with two secondaries a
/// third (AddStat, type 0), the next pearl boosts its one roll below two boosts, the new one, its
/// amount ×1.1 (AddStatBonus, type 5), and a tome gives the hat its own 0x100 field 1, its
/// prefab's less one (ReduceMinimumLevel, type 2); each takes its material and patches the hat in
/// place. A boost while every roll has two, a fourth secondary, and a tome for a hat asking level 1
/// or at the floor of −10 take and send nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_enchanted_forge_adds_a_stat_boosts_it_and_lowers_the_required_level() {
    use trove_world::gear::{GearKind, StatKind, secondary_groups, stat_kind};

    // The Enchanted Forge's own costs: a pearl a stat or a boost, a tome a level.
    let one = |prefab: &str| {
        vec![Material {
            prefab: prefab.into(),
            count: 1,
        }]
    };
    let offered = [
        (upgrade_type::ADD_STAT, one(PEARL)),
        (upgrade_type::REDUCE_MINIMUM_LEVEL, one(TOME)),
        (upgrade_type::ADD_STAT_BONUS, one(PEARL)),
    ];
    let content = forge_content(upgrade_station::ADVANCED_FORGE, &offered, BTreeMap::new());
    // In the bag the hat at 3 stars, its primary and two secondaries boosted twice each, and two
    // like it a tome may not lower: a Stellar1 one at −9, which asks level 1, and a Crystal1 one
    // at −10; 2 pearls and a tome.
    let kinds = [
        stat_kind::MAXIMUM_HEALTH,
        stat_kind::MOVEMENT_SPEED,
        stat_kind::MAGIC_FIND,
    ];
    let rolls: Vec<Value> = kinds
        .iter()
        .map(|kind| json!({"stat": kind.stat, "op": kind.op, "boosts": 2, "value": 10.0, "top": 15.0}))
        .collect();
    let stats: Vec<Value> = kinds
        .iter()
        .map(|kind| json!({"stat": kind.stat, "op": kind.op, "amount": 16.9, "label": "", "flags": 3, "depth_factor": 0.0, "depth_mode": 0, "added": 0.0}))
        .collect();
    let piece = json!({"gear": {"rarity": item_rarity::STELLAR1, "level": 3, "secondaries": 2,
        "form": 1, "rolls": rolls, "stats": stats, "look": null}});
    let lowered = |rarity, offset| {
        let mut piece = piece.clone();
        piece["gear"]["rarity"] = json!(rarity);
        piece["gear"]["level_requirement"] = json!(offset);
        Some(piece)
    };
    let hats = [
        Some(piece.clone()),
        lowered(item_rarity::STELLAR1, -9),
        lowered(item_rarity::CRYSTAL1, -10),
    ];
    let mut rows: Vec<ItemRow> = (0..)
        .zip(hats)
        .map(|(slot, hat)| row(ContainerKind::Adventure, slot, STELLAR_HAT, 1, hat))
        .collect();
    rows.extend([
        row(ContainerKind::Currency, 0, PEARL, 2, None),
        row(ContainerKind::Currency, 1, TOME, 1, None),
    ]);
    let (mut harness, tap, mut session, forge) =
        at_forge(900_000_000_000_777, content, rows, None).await;
    let own = session.own_entity_id().unwrap();
    let bag = |at| global_slot(ContainerKind::Adventure, at).unwrap();
    // Each upgrade after the one before it is answered, the refused requests sent before it: the
    // hat's 0x100 field 1, field 3, its rolls' kinds and boosts, and its amounts, as its update
    // patches them.
    let mut patched = Vec::new();
    let (stat, bonus, tome) = (
        upgrade_type::ADD_STAT,
        upgrade_type::ADD_STAT_BONUS,
        upgrade_type::REDUCE_MINIMUM_LEVEL,
    );
    let rounds = [
        vec![(0, bonus), (0, stat)],
        vec![(0, stat), (0, bonus)],
        vec![(1, tome), (2, tome), (0, tome)],
    ];
    for (round, requests) in rounds.into_iter().enumerate() {
        for (at, upgrade) in requests {
            let request = upgrade_item(bag(at), upgrade, forge);
            session.send_net_event(&request).await.unwrap();
        }
        wait_for_record(&tap, "the upgrade's update", |_| {
            own_updates(&tap, own, 0x196).len() > round
        })
        .await;
        let run = &own_updates(&tap, own, 0x196)[round];
        let update = UpdateView::parse(run).unwrap();
        let wires: Vec<u64> = update.components().iter().map(|c| c.wire()).collect();
        assert_eq!(wires, [0x196, 0x120], "round {round}");
        if round == 0 {
            let currency = update.component(0x120).unwrap().patch(0, 0).unwrap();
            let left = Val::Obj(trove_entity::Obj::new().with(1, Val::Int(1)));
            assert_eq!(currency.entries, [(0, Change::Update(left))], "the pearls");
        }
        let bag = update.component(0x196).unwrap().patch(0, 0).unwrap();
        let [(0, Change::Update(Val::Obj(slot)))] = &bag.entries[..] else {
            panic!("not the hat's slot alone: {:?}", bag.entries);
        };
        let Some(Val::Patch { changes }) = slot.get(0, 0) else {
            panic!("not changed in place: {slot:?}");
        };
        let delta = |wire| {
            let (_, body) = changes.iter().find(|(at, _)| *at == wire).unwrap();
            trove_entity::ComponentView::parse_delta(wire, body).unwrap()
        };
        let gear = delta(0x100);
        let Some(Val::List(rolls)) = gear.field(8) else {
            panic!("no rolls");
        };
        let rolls: Vec<(StatKind, Option<Val>)> = rolls
            .iter()
            .map(|roll| match roll {
                Val::Obj(roll) => match (roll.get(0, 0), roll.get(0, 3)) {
                    (Some(Val::Int(stat)), Some(Val::Int(op))) => {
                        let kind = StatKind {
                            stat: *stat,
                            op: *op,
                        };
                        (kind, roll.get(0, 7).cloned())
                    }
                    other => panic!("no stat: {other:?}"),
                },
                other => panic!("not a roll: {other:?}"),
            })
            .collect();
        let Some(Val::List(stats)) = delta(0x82).field(1) else {
            panic!("no stats");
        };
        let amounts: Vec<Option<Val>> = stats
            .iter()
            .map(|stat| match stat {
                Val::Obj(stat) => stat.get(0, 2).cloned(),
                other => panic!("not a stat: {other:?}"),
            })
            .collect();
        patched.push((gear.field(1), gear.field(3), rolls, amounts));
    }
    let twice = Some(Val::Int(2));
    // The first pearl: a third secondary, unboosted, of the group of the first, not its stat.
    let (offset, secondaries, rolls, amounts) = &patched[0];
    assert_eq!((offset, secondaries), (&None, &Some(Val::Int(3))));
    let held: Vec<(StatKind, Option<Val>)> =
        kinds.iter().map(|&kind| (kind, twice.clone())).collect();
    assert_eq!(rolls[..3], held[..]);
    let (added, boosts) = &rolls[3];
    let first = secondary_groups(GearKind::Hat, item_rarity::STELLAR1)[0];
    assert!(first.contains(added) && !kinds.contains(added), "{added}");
    assert_eq!(boosts, &Some(Val::Int(0)));
    let Some(Val::F32(unboosted)) = amounts[3] else {
        panic!("no amount: {amounts:?}");
    };
    // The held ones at 3 stars, twice boosted: (10 + 0.6 × 5) × 1.3.
    for amount in &amounts[..3] {
        let Some(Val::F32(amount)) = amount else {
            panic!("no amount: {amounts:?}");
        };
        assert!((amount - 16.9).abs() < 0.01, "{amount}");
    }
    // The next pearl: the new stat boosted once, ×1.1 (its amount, about 16 to 18 here, keeps
    // above the client's least, plus one).
    let (_, _, rolls, amounts) = &patched[1];
    let boosts: Vec<Option<Val>> = rolls.iter().map(|(_, boosts)| boosts.clone()).collect();
    assert_eq!(
        boosts,
        [twice.clone(), twice.clone(), twice, Some(Val::Int(1))]
    );
    assert_eq!(amounts[3], Some(Val::F32(unboosted * 1.1)));
    // The tome: the prefab's 2, less one.
    assert_eq!(patched[2].0, Some(Val::Int(1)));
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// Gear upgrade step F8: PickNewParticles (type 6) at an Enchanted Forge takes its Glim and puts
/// the rotation's first aura on a worn Radiant sword with none, in one update: its slot patched in
/// place with 0x100 f10 the aura's collectable and f9 its melee particles, and the rig's part at
/// the sword's effects point carrying them; a second player sees the slot patched in place. A
/// spear wearing the first aura goes to the next the install holds, whose spear file it lacks, so
/// it takes the melee file. A Stellar hat wearing the hats' first aura goes to their second.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_aura_at_the_enchanted_forge_shows_on_the_worn_sword_and_a_spear_falls_back_to_melee() {
    use trove_content::tables::ClassGear;
    use trove_world::forge::{AuraBook, AuraEntry, ForgeData};

    // The Enchanted Forge's own cost, 75 Glim; the data file's weapon kinds and fallback, with a
    // rotation of three auras: the second's collectable the install lacks, the third's spear file.
    let glim = vec![Material {
        prefab: GLIM.into(),
        count: 75,
    }];
    let offered = [(upgrade_type::PICK_NEW_PARTICLES, glim)];
    let mut content = forge_content(upgrade_station::ADVANCED_FORGE, &offered, BTreeMap::new());
    let mut lists = ForgeData::builtin().auras.clone();
    lists.weapon = ["zq_acid", "zq_gone", "zq_heart"]
        .map(|name| AuraEntry::Name(name.into()))
        .into();
    let lacks = [
        "collections/aura/aura_zq_gone",
        "particles/weapon_aura_spear_zq_heart.pkfx",
    ];
    lists.hat = ["zq_halo", "zq_star"]
        .map(|name| AuraEntry::Named {
            name: name.into(),
            file: format!("character_aura_{name}"),
        })
        .into();
    content.auras = AuraBook::from_lists(&lists, |path| !lacks.contains(&path));
    // Every class wields swords.
    let swords = ClassGear {
        item_types: vec![item_type::WEAPON_MELEE],
        ..ClassGear::default()
    };
    let stems = troved::world::tables::PLACEHOLDER_CLASS_STEMS.iter();
    content.class_gear = stems
        .map(|stem| ((*stem).to_owned(), swords.clone()))
        .collect();
    // In the bag the sword with no aura, the spear wearing the first and a Stellar hat wearing the
    // hats' first; 225 Glim.
    let modifier = json!({"stat": 2, "op": 1, "amount": 100.0, "label": "", "flags": 3, "depth_factor": 0.0, "depth_mode": 0, "added": 0.0});
    let worn_by = |rarity: i64, aura: Value| {
        Some(json!({"gear": {"rarity": rarity, "level": 0, "form": 1,
        "rolls": [{"stat": 2, "op": 1, "boosts": 0, "value": 100.0, "top": 150.0}],
        "stats": [modifier], "look": null, "aura": aura}}))
    };
    let piece = |aura| worn_by(item_rarity::RADIANT1, aura);
    let acid = json!("collections/aura/aura_zq_acid");
    let halo = json!("collections/aura/aura_zq_halo");
    let rows = vec![
        row(ContainerKind::Adventure, 0, SWORD, 1, piece(Value::Null)),
        row(ContainerKind::Adventure, 1, SPEAR, 1, piece(acid)),
        row(
            ContainerKind::Adventure,
            2,
            STELLAR_HAT,
            1,
            worn_by(item_rarity::STELLAR1, halo),
        ),
        row(ContainerKind::Currency, 0, GLIM, 225, None),
    ];
    let hub = Some(dressed_hub());
    let (mut harness, tap, mut session, forge) =
        at_forge(900_000_000_000_778, content, rows, hub).await;
    let own = session.own_entity_id().unwrap();
    // The sword put on at level 10, Radiant's.
    let entity = own_entity(&tap);
    let view = EntityView::parse(&entity).unwrap();
    let Some(Val::Int(class)) = view.component(0x14).unwrap().get(0, 2) else {
        panic!("no active class");
    };
    let sword_at = class_slot(usize::try_from(class).unwrap(), slot_type::WEAPON).unwrap();
    let account = AccountRef::Name(DisplayName::new(NAME).unwrap());
    let set = LevelSetParams {
        account,
        level: 10,
        class: None,
    };
    let mut admin = harness.admin().await;
    admin.call(&Request::LevelSet(set)).await.unwrap();
    let bag = |slot| global_slot(ContainerKind::Adventure, slot).unwrap();
    session
        .send_net_event(&equip_event("EquipItem", bag(0)))
        .await
        .unwrap();
    wait_for_record(&tap, "the equip's update", |_| {
        !own_updates(&tap, own, 0x84).is_empty()
    })
    .await;
    // A second player, there from now on.
    const WATCHER: u64 = 900_000_000_000_780;
    harness.allow_and_skip(WATCHER, "Zq Watcher").await;
    let seen = Tap::start(&harness, untouched()).await;
    let mut watcher = login_with(seen.as_addr(), client_config(WATCHER)).await;
    let arrived = |event: &trove_client::Event| match event {
        trove_client::Event::PlayerArrived { entity_id, .. } => *entity_id == own,
        _ => false,
    };
    watcher.wait_for_event(TIMEOUT, arrived).await.unwrap();
    // Each piece's aura after the one before it is answered: its slot's 0x100 fields 10 and 9.
    let worn = global_slot(ContainerKind::Class, sword_at).unwrap();
    let mut auras = Vec::new();
    for (round, slot) in [worn, bag(1), bag(2)].into_iter().enumerate() {
        let request = upgrade_item(slot, upgrade_type::PICK_NEW_PARTICLES, forge);
        session.send_net_event(&request).await.unwrap();
        wait_for_record(&tap, "the aura's update", |_| {
            own_updates(&tap, own, 0x120).len() > round
        })
        .await;
        let run = own_updates(&tap, own, 0x120).swap_remove(round);
        let update = UpdateView::parse(&run).unwrap();
        let (wire, at) = [(0x1c0, sword_at), (0x196, 1), (0x196, 2)][round];
        let slots = update.component(wire).unwrap().patch(0, 0).unwrap();
        let [(patched, Change::Update(Val::Obj(slot)))] = &slots.entries[..] else {
            panic!("not the piece's slot alone: {:?}", slots.entries);
        };
        assert_eq!(*patched, u64::try_from(at).unwrap());
        let Some(Val::Patch { changes }) = slot.get(0, 0) else {
            panic!("not changed in place: {slot:?}");
        };
        let (_, gear) = changes.iter().find(|(at, _)| *at == 0x100).unwrap();
        let gear = trove_entity::ComponentView::parse_delta(0x100, gear).unwrap();
        auras.push((wires(&run), gear.get(0, 10), gear.get(0, 9), run));
    }
    let text = |text: &str| Some(Val::Str(text.into()));
    // The sword: the first aura, its melee particles on the rig's part at its point (key 1).
    let (sent, aura, particles, run) = &auras[0];
    assert_eq!(sent, &[0x1c0, 0x120, 0x50]);
    let glowing = "particles/weapon_aura_melee_zq_acid.pkfx";
    assert_eq!(
        (aura, particles),
        (&text("collections/aura/aura_zq_acid"), &text(glowing))
    );
    let update = UpdateView::parse(run).unwrap();
    let rig = update.component(0x50).unwrap().patch(0, 1).unwrap();
    let [(1, Change::Replace(Val::Obj(part)))] = &rig.entries[..] else {
        panic!("not the sword's part alone: {:?}", rig.entries);
    };
    assert_eq!(part.get(0, 2), text(glowing).as_ref());
    // The watcher: the sword's slot patched in place with the aura.
    wait_for_record(&seen, "the aura, to the watcher", |_| {
        !rig_updates(&seen, own).is_empty()
    })
    .await;
    let run = rig_updates(&seen, own).swap_remove(0);
    let update = UpdateView::parse(&run).unwrap();
    let slots = update.component(0x1c0).unwrap().patch(0, 0).unwrap();
    let [(_, Change::Update(Val::Obj(slot)))] = &slots.entries[..] else {
        panic!("not the sword's slot alone: {:?}", slots.entries);
    };
    let Some(Val::Patch { changes }) = slot.get(0, 0) else {
        panic!("not changed in place: {slot:?}");
    };
    let (_, gear) = changes.iter().find(|(at, _)| *at == 0x100).unwrap();
    let gear = trove_entity::ComponentView::parse_delta(0x100, gear).unwrap();
    assert_eq!(gear.get(0, 10), text("collections/aura/aura_zq_acid"));
    // The spear: the next aura the install holds, in the melee file.
    let (sent, aura, particles, _) = &auras[1];
    assert_eq!(sent, &[0x196, 0x120]);
    let melee = "particles/weapon_aura_melee_zq_heart.pkfx";
    assert_eq!(
        (aura, particles),
        (&text("collections/aura/aura_zq_heart"), &text(melee))
    );
    // The hat: the hats' second aura, in its own file.
    let (sent, aura, particles, _) = &auras[2];
    assert_eq!(sent, &[0x196, 0x120]);
    let star = "particles/character_aura_zq_star.pkfx";
    assert_eq!(
        (aura, particles),
        (&text("collections/aura/aura_zq_star"), &text(star))
    );
    drop(session);
    drop(watcher);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// Gear upgrade step F9: `PreviewUpgradeItem (bag slot, 8, 6, "")` gets the own 0x126 whole, f0
/// the spear as Change Aura would make it under an id of its own, f1 the spear's id and f2 0. The
/// spear has no stats of its own: the following `UpgradeItem` rolls those the preview showed and
/// puts that aura on in the spear's file, and the preview comes again with the next one. After
/// `ClearStoredItem` an upgrade brings none; the last aura's preview then shows none, and an empty
/// slot's holds no item.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_enchanted_forge_previews_the_next_aura_and_the_upgrade_puts_it_on() {
    use trove_world::forge::{AuraBook, AuraEntry, ForgeData};

    // The Enchanted Forge's 75 Glim, and a rotation of two auras.
    let glim = vec![Material {
        prefab: GLIM.into(),
        count: 75,
    }];
    let offered = [(upgrade_type::PICK_NEW_PARTICLES, glim)];
    let mut content = forge_content(upgrade_station::ADVANCED_FORGE, &offered, BTreeMap::new());
    let mut lists = ForgeData::builtin().auras.clone();
    lists.weapon = ["zq_acid", "zq_heart"]
        .map(|name| AuraEntry::Name(name.into()))
        .into();
    content.auras = AuraBook::from_lists(&lists, |_| true);
    // A Radiant spear in the bag with no stats of its own, and Glim for two auras.
    let rows = vec![
        row(ContainerKind::Adventure, 0, SPEAR, 1, None),
        row(ContainerKind::Currency, 0, GLIM, 150, None),
    ];
    let (mut harness, tap, mut session, forge) =
        at_forge(900_000_000_000_779, content, rows, None).await;
    let own = session.own_entity_id().unwrap();
    // The spear's id, as the bag holds it.
    let entity = own_entity(&tap);
    let view = EntityView::parse(&entity).unwrap();
    let Some(Val::List(bag)) = view.component(0x196).unwrap().get(0, 0) else {
        panic!("no bag");
    };
    let Val::Obj(first) = &bag[0] else {
        panic!("not a slot");
    };
    let Some(Val::Prefab { id: spear, .. }) = first.get(0, 0).cloned() else {
        panic!("not a pointer");
    };
    // Field `field` of an item's 0x100: 10 its aura, 9 its particles, 8 its rolls.
    let gear = |values: &[(u64, Vec<u8>)], field| {
        let (_, gear) = values.iter().find(|(at, _)| *at == 0x100).unwrap();
        let gear = trove_entity::ComponentView::parse_delta(0x100, gear).unwrap();
        gear.field(field)
    };
    // Each own 0x126: the id, the aura and the rolls of the item it holds, if any, then fields 1
    // and 2.
    let stored = || {
        let read = |run: &Vec<u8>| {
            let update = UpdateView::parse(run).unwrap();
            let stored = update.component(0x126).unwrap();
            let made = match stored.get(0, 0) {
                Some(Val::Prefab { id, overrides, .. }) => {
                    Some((id, gear(&overrides, 10), gear(&overrides, 8)))
                }
                _ => None,
            };
            (made, stored.get(0, 1), stored.get(0, 2))
        };
        own_updates(&tap, own, 0x126)
            .iter()
            .map(read)
            .collect::<Vec<_>>()
    };
    let named = |name: &str| Some(Val::Str(format!("collections/aura/aura_{name}")));
    let preview = |slot| NetEvent {
        name: "PreviewUpgradeItem".into(),
        params: vec![
            NetParam::Int(slot),
            NetParam::Int(8),
            NetParam::Int(upgrade_type::PICK_NEW_PARTICLES),
            NetParam::Text(Vec::new().into()),
        ],
        constant: Some(147),
    };
    let [slot, empty] = [0, 1].map(|at| global_slot(ContainerKind::Adventure, at).unwrap());
    session.send_net_event(&preview(slot)).await.unwrap();
    wait_for_record(&tap, "the preview", |_| !stored().is_empty()).await;
    let (made, original, last) = stored().swap_remove(0);
    let (id, next, rolled) = made.unwrap();
    assert_ne!(id, spear);
    assert!(matches!(rolled, Some(Val::List(_))), "no rolls: {rolled:?}");
    let fields = (Some(Val::I64(spear)), Some(Val::Int(0)));
    assert_eq!((next, (original, last)), (named("zq_acid"), fields));
    // The upgrade puts that aura on in place, in the spear's file, with the rolls the preview
    // showed; the preview comes again with the next.
    let upgrade = upgrade_item(slot, upgrade_type::PICK_NEW_PARTICLES, forge);
    session.send_net_event(&upgrade).await.unwrap();
    wait_for_record(&tap, "the next preview", |_| stored().len() == 2).await;
    let run = own_updates(&tap, own, 0x120).swap_remove(0);
    let update = UpdateView::parse(&run).unwrap();
    let slots = update.component(0x196).unwrap().patch(0, 0).unwrap();
    let [(0, Change::Update(Val::Obj(patched)))] = &slots.entries[..] else {
        panic!("not the spear's slot alone: {:?}", slots.entries);
    };
    let Some(Val::Patch { changes }) = patched.get(0, 0) else {
        panic!("not changed in place");
    };
    let file = "particles/weapon_aura_spear_zq_acid.pkfx";
    assert_eq!(
        [10, 9, 8].map(|field| gear(changes, field)),
        [named("zq_acid"), Some(Val::Str(file.into())), rolled]
    );
    let next = stored().swap_remove(1).0.map(|(_, next, _)| next);
    assert_eq!(next, Some(named("zq_heart")));
    // Cleared, the next upgrade brings no preview; the last aura's then shows none, and an empty
    // slot's holds no item.
    let clear = NetEvent {
        name: "ClearStoredItem".into(),
        params: Vec::new(),
        constant: Some(147),
    };
    session.send_net_event(&clear).await.unwrap();
    session.send_net_event(&upgrade).await.unwrap();
    wait_for_record(&tap, "the second aura", |_| {
        own_updates(&tap, own, 0x120).len() == 2
    })
    .await;
    session.send_net_event(&preview(slot)).await.unwrap();
    wait_for_record(&tap, "the last aura's preview", |_| stored().len() > 2).await;
    session.send_net_event(&preview(empty)).await.unwrap();
    wait_for_record(&tap, "the empty preview", |_| stored().len() > 3).await;
    let mut stored = stored();
    assert_eq!(stored.len(), 4);
    let none = (None, Some(Val::I64(0)), Some(Val::Int(0)));
    assert_eq!(stored.swap_remove(3), none);
    let past = stored.swap_remove(2).0.map(|(_, next, _)| next);
    assert_eq!(past, Some(named("blank_01")));
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// A style over the hat.
const CROWN: &str = "zq_crown.blueprint";

/// The hub's players with a look for the hat and the sword: every class hangs a hat at `AP_hat`
/// and a sword at `AP_r_prop`, each with its effects there too, the test's hats and sword have a
/// model, and [`CROWN`] is a hat style.
fn dressed_hub() -> Arc<HubEntry> {
    use trove_content::tables::{Appearance, AttachPoint, appearance_type};
    let point = |at: &str, item_type| AttachPoint {
        part: at.into(),
        effects: at.into(),
        item_type,
        part_mode: 0,
    };
    let entries = CLASS_NUMBERS
        .iter()
        .map(|(number, _)| {
            let points = vec![
                point("AP_hat", item_type::HAT),
                point("AP_r_prop", item_type::WEAPON_MELEE),
            ];
            (*number, points)
        })
        .collect();
    let model = |blueprint: &str, item_type| ItemLook {
        blueprint: blueprint.into(),
        name_key: format!("${blueprint}"),
        description_key: String::new(),
        item_type,
        effects: String::new(),
    };
    let hat = |blueprint| model(blueprint, item_type::HAT);
    let items = [
        (HAT.to_owned(), hat("zq_hat.blueprint")),
        (SHADOW_HAT.to_owned(), hat("zq_shadow_hat.blueprint")),
        (
            SWORD.to_owned(),
            model("zq_sword.blueprint", item_type::WEAPON_MELEE),
        ),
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

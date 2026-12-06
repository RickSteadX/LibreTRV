//! Equipping end to end: an admin grants libretrv-client a rolled hat, the client equips it with
//! `EquipItem`, and one update of its own entity carries the bag slot left, the hat slot filled
//! under a new id, the binding and the stats; `UnequipAndRemove` takes it back to the bag the same
//! way; a Shadow hat at level 1 is refused, nothing sent. Gear on the model: two trv-clients see
//! the hat one of them puts on, the style it puts over the hat and the hat taken off, each as the
//! rig's part at its key, the head's hat and 0x1B6 in place.
//!
//! Upgrades: a piece stored before the official form logs in with its amounts, a star at a Forge
//! patches a piece in place for its flux, the rarity step keeps a worn piece's amounts and unbinds
//! it below its new level, at a login too, the Chaos Forge draws a piece's last stats anew, and the
//! Enchanted Forge adds a stat, boosts it, lowers the required level and puts an aura on a worn
//! sword, which its rig shows, and names the next aura before it is paid for, the Gem Forge raises
//! a socketed gem's stat for a focus, and the Gems tab levels a gem up for its dust or fills its
//! karma bar.
//!
//! The items, the looks, the auras and the power ranks are made up; the players are the synthetic
//! builder's.

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Value, json};

use libretrv_admin::results::InventoryReport;
use libretrv_admin::{
    AccountId, AccountRef, ContainerName, DisplayName, GearGrantParams, LevelSetParams, PrefabPath,
    Request,
};
use libretrv_client::{NetEvent, NetParam};
use libretrv_codec::RawMessage;
use libretrv_codec::generated::exe_103_457 as wire;
use libretrv_codec::typed::Message;
use libretrv_content::tables::{
    Equip, Gear, ItemCatalog, ItemDef, ItemUpgrades, Material, Offer, PowerRankTable, StatRoll,
    Station, StationBook, UpgradeStation, item_rarity, item_type, slot_type, upgrade_station,
    upgrade_type,
};
use libretrv_entity::{Change, EntityView, Obj, UpdateView, Val};
use libretrv_store::ItemRow;
use libretrv_world::WorldContent;
use libretrv_world::inventory::{ContainerKind, class_slot, global_slot};
use libretrvd::HubEntry;
use libretrvd::world::classes::CLASS_NUMBERS;
use libretrvd::world::content::{GearLooks, ItemLook, PlayerBuilder, Style};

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
/// The Loot Collector's materials, a filler and a yellow gem of tier 8.
const LOOT: [&str; 3] = [
    "item/zq_block_element",
    "item/zq_gemdust_yellow",
    "item/zq_junk",
];
const GEM: &str = "item/gem/zq_yellow_t8";
/// A flux rock, which the Loot Collector shows unlocked by its tag.
const ROCK: &str = "item/zq_fluxrock";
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
            bound: true,
        }),
        ..ItemDef::new(path)
    }
}

/// The placeholder content with the synthetic builder's items, a common hat, a Shadow hat, a
/// Stellar hat, a ring, a sword, a spear, flux, a tentacle, a pearl, a tome, Glim and the rarity
/// step's materials, and the power ranks of Common, Shadow1, Crystal5 and Mystic1.
fn content() -> Arc<WorldContent> {
    let mut items: Vec<ItemDef> = PlayerBuilder::synthetic()
        .starter_items(None)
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
    items.extend(
        materials
            .iter()
            .chain(&MYSTIC)
            .chain(&LOOT)
            .map(|path| ItemDef {
                category: "Crafting".into(),
                stackable: true,
                ..ItemDef::new(path)
            }),
    );
    let gem = libretrv_content::tables::Gem {
        tier: 8,
        colours: vec![3],
        class: -1,
        level: -1,
        pool: Vec::new(),
        more: Vec::new(),
        augments: Vec::new(),
    };
    items.push(ItemDef {
        category: "Gems".into(),
        rarity: item_rarity::SHADOW1,
        item_type: item_type::GEM,
        equip: hat(GEM, item_rarity::SHADOW1).equip,
        gem: Some(gem),
        ..ItemDef::new(GEM)
    });
    let unlocked = vec![libretrv_world::deconstruct::UNLOCKED_TAG.to_owned()];
    items.push(ItemDef {
        tags: unlocked,
        ..ItemDef::new(ROCK)
    });
    let placeholder = libretrvd::world::tables::placeholder();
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
    admin: &mut libretrv_admin::AdminClient,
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
    assert!(asked.elapsed() >= libretrvd::world::EQUIP_ANSWER_DELAY);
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
            .call(&Request::InventoryList(libretrv_admin::AccountParams {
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

/// A piece stored before the official form logs in with its amounts as stored and its rolls in
/// that form.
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
    let prepare = move |store: &mut libretrv_store::Store| {
        let admin = libretrv_store::Actor::Admin { uid: 0, pid: 1 };
        let account = store
            .accounts()
            .allow(admin, &LEGACY.to_string(), Some(NAME));
        let account = account.unwrap().id;
        store.import().skip(admin, account).unwrap();
        let row = libretrv_store::ItemRow {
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
        libretrv_entity::ComponentView::parse_delta(wire, body).unwrap()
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
const FORGE: (&str, &str) = libretrvd::world::tables::PLACEHOLDER_OBJECTS[0];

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

/// libretrv-client logged in as `glyph`, whose store holds `rows`, with `content` (and `hub`'s
/// players when given), standing outside the hub's plaza two blocks from a forge an admin placed:
/// the harness, the tap, the session and the forge's entity id.
async fn at_forge(
    glyph: u64,
    content: WorldContent,
    rows: Vec<ItemRow>,
    hub: Option<Arc<HubEntry>>,
) -> (Harness, Tap, libretrv_client::Session, i64) {
    use libretrv_client::{Movement, Vec3};

    let prepare = move |store: &mut libretrv_store::Store| {
        let admin = libretrv_store::Actor::Admin { uid: 0, pid: 1 };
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
    use libretrv_admin::{WorldName, WorldPlaceObjectParams, WorldRef};

    let forges = || -> Vec<i64> {
        let spawns = tap.messages(Leg::World, Dir::ToClient);
        let shown = spawns
            .iter()
            .filter_map(libretrvd::reading::parse_object_spawn);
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

/// A star at the Forge takes its flux and patches the piece in place.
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
    assert!(asked.elapsed() >= libretrvd::world::EQUIP_ANSWER_DELAY);
    let runs = own_updates(&tap, own, 0x196);
    assert_eq!(runs.len(), 1, "a refused request was answered");
    let update = UpdateView::parse(&runs[0]).unwrap();
    let wires: Vec<u64> = update.components().iter().map(|c| c.wire()).collect();
    assert_eq!(wires, [0x196, 0x120]);
    let currency = update.component(0x120).unwrap().patch(0, 0).unwrap();
    let left = Val::Obj(libretrv_entity::Obj::new().with(1, Val::Int(3)));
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
        libretrv_entity::ComponentView::parse_delta(wire, body).unwrap()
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

/// The rarity step keeps the amounts and unbinds a hat the class cannot wear.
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
            Change::Update(Val::Obj(
                libretrv_entity::Obj::new().with(1, Val::Int(count)),
            ))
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
            libretrv_entity::ComponentView::parse_delta(wire, body).unwrap()
        };
        assert_eq!(delta(0x62).get(0, 9), Some(Val::Int(item_rarity::MYSTIC1)));
        let gear = delta(0x100);
        assert_eq!(gear.get(0, 7), Some(Val::Int(0)));
        // 0 stars of 150, as 5 stars of 100 to 150 were, to 150 × the goldens' star gain of
        // maximum health at Mystic1 (forge.yaml).
        let only = |list| match list {
            Some(Val::List(list)) if list.len() == 1 => list[0].clone(),
            other => panic!("not one: {other:?}"),
        };
        let Val::Obj(roll) = only(gear.field(8)) else {
            panic!("not a roll");
        };
        assert_eq!(roll.get(0, 8), Some(&Val::F32(150.0)));
        let gains = &libretrv_world::forge::ForgeData::builtin().star_gain;
        let health = libretrv_world::gear::stat_kind::MAXIMUM_HEALTH;
        let gain = gains.of(health, item_rarity::MYSTIC1).unwrap();
        let Some(Val::F32(top)) = roll.get(0, 9) else {
            panic!("no 5-star value: {roll:?}");
        };
        assert!((f64::from(*top) - 150.0 * gain).abs() < 0.01, "{top}");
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

/// The Chaos Forge draws the last two stats anew and spares the first two, and rings.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_chaos_forge_draws_the_last_stats_anew_and_spares_the_first_two_and_rings() {
    use libretrv_world::gear::{GearKind, StatKind, secondary_groups, stat_kind};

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
    let left = [1, 5].map(|count| {
        Change::Update(Val::Obj(
            libretrv_entity::Obj::new().with(1, Val::Int(count)),
        ))
    });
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
        libretrv_entity::ComponentView::parse_delta(wire, body).unwrap()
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

/// The Enchanted Forge adds a stat, boosts it, and lowers the required level.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_enchanted_forge_adds_a_stat_boosts_it_and_lowers_the_required_level() {
    use libretrv_world::gear::{GearKind, StatKind, secondary_groups, stat_kind};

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
            let left = Val::Obj(libretrv_entity::Obj::new().with(1, Val::Int(1)));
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
            libretrv_entity::ComponentView::parse_delta(wire, body).unwrap()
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

/// An aura at the Enchanted Forge shows on the worn sword, and a spear falls back to melee.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_aura_at_the_enchanted_forge_shows_on_the_worn_sword_and_a_spear_falls_back_to_melee() {
    use libretrv_content::tables::ClassGear;
    use libretrv_world::forge::{AuraBook, AuraEntry, ForgeData};

    // The Enchanted Forge's own cost, 75 Glim; the data file's weapon kinds and fallback, with a
    // rotation of four auras: the second's collectable the install lacks, the third the player
    // does not own, the fourth's spear file.
    let glim = vec![Material {
        prefab: GLIM.into(),
        count: 75,
    }];
    let offered = [(upgrade_type::PICK_NEW_PARTICLES, glim)];
    let mut content = forge_content(upgrade_station::ADVANCED_FORGE, &offered, BTreeMap::new());
    let mut lists = ForgeData::builtin().auras.clone();
    lists.weapon = ["zq_acid", "zq_gone", "zq_bone", "zq_heart"]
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
    let stems = libretrvd::world::tables::PLACEHOLDER_CLASS_STEMS.iter();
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
    let owned = ["zq_acid", "zq_heart", "zq_halo", "zq_star"];
    let hub = Some(with_auras(dressed_players(), &["zq_bone"], &owned));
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
    let arrived = |event: &libretrv_client::Event| match event {
        libretrv_client::Event::PlayerArrived { entity_id, .. } => *entity_id == own,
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
        let gear = libretrv_entity::ComponentView::parse_delta(0x100, gear).unwrap();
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
    let gear = libretrv_entity::ComponentView::parse_delta(0x100, gear).unwrap();
    assert_eq!(gear.get(0, 10), text("collections/aura/aura_zq_acid"));
    // The spear: the next aura the install holds and the player owns, in the melee file.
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

/// The Enchanted Forge previews the next aura, and the upgrade puts it on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_enchanted_forge_previews_the_next_aura_and_the_upgrade_puts_it_on() {
    use libretrv_world::forge::{AuraBook, AuraEntry, ForgeData};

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
    let hub = Some(with_auras(
        PlayerBuilder::synthetic(),
        &[],
        &["zq_acid", "zq_heart"],
    ));
    let (mut harness, tap, mut session, forge) =
        at_forge(900_000_000_000_779, content, rows, hub).await;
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
        let gear = libretrv_entity::ComponentView::parse_delta(0x100, gear).unwrap();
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

/// The Loot Collector turns a hat and a gem into their yields, or says it is full.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_loot_collector_turns_a_hat_and_a_gem_into_their_yields_or_says_it_is_full() {
    use libretrv_content::tables::{DeconstructBook, YieldRule};

    let [block, dust, junk] = LOOT;
    let given = |prefab: &str, count| Material {
        prefab: prefab.into(),
        count,
    };
    let rule = |tags: &[&str], fixed, level: i64, at_level| YieldRule {
        tags: tags.iter().map(|tag| (*tag).into()).collect(),
        fixed,
        by_level: BTreeMap::from([(level, vec![at_level])]),
    };
    let equipment = rule(&["Legendary"], vec![given(block, 4)], 2, given(FLUX, 60));
    let gems = rule(
        &["tier 8", "$GemElementYellow"],
        Vec::new(),
        1,
        given(dust, 35),
    );
    let kind = upgrade_station::DECONSTRUCTOR;
    let mut content = forge_content(kind, &[], BTreeMap::new());
    content.deconstruct = DeconstructBook::default()
        .with_table(item_type::HAT, kind, "equipment", vec![equipment])
        .with_table(item_type::GEM, kind, "gem", vec![gems]);
    let hat = json!({"gear": {"rarity": item_rarity::LEGENDARY, "level": 2, "form": 1,
        "rolls": [{"stat": 2, "op": 1, "boosts": 0, "value": 100.0, "top": 150.0}],
        "stats": [], "look": null}});
    let gem = json!({"gem": {"tier": 8, "level": 1, "stats": []}});
    let mut rows = vec![
        row(ContainerKind::Adventure, 3, HAT, 1, Some(hat)),
        row(ContainerKind::Adventure, 4, GEM, 1, Some(gem)),
    ];
    rows.extend((0..500).map(|slot| row(ContainerKind::Currency, slot, junk, 1, None)));
    let (mut harness, tap, mut session, station) =
        at_forge(900_000_000_000_780, content, rows, None).await;
    let own = session.own_entity_id().unwrap();
    let event = |name: &str, constant: ContainerKind, params| NetEvent {
        name: name.into(),
        params,
        constant: Some(constant.index()),
    };
    let collect = NetEvent {
        constant: Some(266),
        ..event(
            "Deconstruct",
            ContainerKind::Adventure,
            vec![
                NetParam::List(vec![NetParam::Int(3), NetParam::Int(4)]),
                NetParam::List(vec![NetParam::Int(1), NetParam::Int(1)]),
                NetParam::Int64(station),
            ],
        )
    };
    let trash = |slot| {
        let params = vec![NetParam::Int(slot), NetParam::Int(1)];
        event("TrashItem", ContainerKind::Currency, params)
    };
    let failed = || {
        let events = support::store::events_of(&tap.messages(Leg::World, Dir::ToClient));
        let failed = events
            .into_iter()
            .filter(|(name, _)| name == "OnDeconstructFailed");
        failed.map(|(_, params)| params).collect::<Vec<_>>()
    };

    // The currency bag full: nothing taken, nothing given.
    session.send_net_event(&collect).await.unwrap();
    wait_for_record(&tap, "the refusal", |_| !failed().is_empty()).await;
    let flags = [NetParam::Int(0), NetParam::Uint(0), NetParam::Uint(1)];
    assert_eq!(failed(), [flags.to_vec()]);
    assert!(own_updates(&tap, own, 0x196).is_empty());

    // Three slots made free: both collected in one update.
    for slot in 0..3 {
        session.send_net_event(&trash(slot)).await.unwrap();
    }
    wait_for_record(&tap, "the trashes", |_| {
        own_updates(&tap, own, 0x120).len() == 3
    })
    .await;
    let asked = std::time::Instant::now();
    session.send_net_event(&collect).await.unwrap();
    wait_for_record(&tap, "the collect", |_| {
        !own_updates(&tap, own, 0x196).is_empty()
    })
    .await;
    assert!(asked.elapsed() >= libretrvd::world::EQUIP_ANSWER_DELAY);
    let runs = own_updates(&tap, own, 0x196);
    let update = UpdateView::parse(&runs[0]).unwrap();
    let wires: Vec<u64> = update.components().iter().map(|c| c.wire()).collect();
    assert_eq!(wires, [0x196, 0x120, 0x2aa, 0x214]);
    let emptied = Change::Update(libretrvd::protocol::empty_slot());
    let bag = update.component(0x196).unwrap().patch(0, 0).unwrap();
    assert_eq!(bag.entries, [(3, emptied.clone()), (4, emptied)]);
    let stack = |change: &Change| {
        let Change::Update(Val::Obj(slot)) = change else {
            panic!("not a slot: {change:?}");
        };
        let (Some(Val::Prefab { path, id, .. }), Some(Val::Int(count))) =
            (slot.get(0, 0), slot.get(0, 1))
        else {
            panic!("not a stack: {slot:?}");
        };
        (path.clone(), *id, *count)
    };
    let currency = update.component(0x120).unwrap().patch(0, 0).unwrap();
    let given = currency.entries.iter().map(|(_, at)| stack(at));
    let given: Vec<_> = given.map(|(path, _, count)| (path, count)).collect();
    let yields = [(block, 4), (FLUX, 60), (dust, 35)].map(|(path, n)| (path.to_owned(), n));
    assert_eq!(given, yields);
    let deleted = update.component(0x2aa).unwrap();
    let [(0, kept)] = &deleted.patch(0, 0).unwrap().entries[..] else {
        panic!("not one copy in the first slot");
    };
    let login = own_entity(&tap);
    let login = EntityView::parse(&login).unwrap();
    let Some(Val::List(bag)) = login.component(0x196).unwrap().get(0, 0) else {
        panic!("no bag at the login");
    };
    let (path, id, _) = stack(kept);
    let was = stack(&Change::Update(bag[4].clone())).1;
    assert!(path == GEM && id != was, "not the gem under a new id");
    let [(0, Change::Update(Val::Obj(note)))] = &deleted.patch(1, 1).unwrap().entries[..] else {
        panic!("no note of the copy");
    };
    assert_eq!(note.get(0, 1), Some(&Val::Int(1)), "not noted as collected");
    assert_eq!(failed().len(), 1, "a refusal answered the collect");

    // The copy stays: a GiveTo to the bag changes nothing before a later trash's update.
    let mut give = vec![NetParam::Int64(i64::try_from(own).unwrap())];
    let bag = i64::from(ContainerKind::Adventure.index());
    give.extend([0, 1, bag, 0, -1].map(NetParam::Int));
    let give = event("GiveTo", ContainerKind::Deleted, give);
    session.send_net_event(&give).await.unwrap();
    session.send_net_event(&trash(3)).await.unwrap();
    wait_for_record(&tap, "the last trash", |_| {
        own_updates(&tap, own, 0x120).len() == 5
    })
    .await;
    assert_eq!(own_updates(&tap, own, 0x2aa).len(), 1);
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// A lock keeps an item from the Loot Collector and lasts past a rejoin.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lock_keeps_an_item_from_the_loot_collector_and_lasts_past_a_rejoin() {
    use libretrv_entity::ComponentView;

    const LOCKER: u64 = 900_000_000_000_781;
    let content = forge_content(upgrade_station::DECONSTRUCTOR, &[], BTreeMap::new());
    let rows = vec![row(ContainerKind::Adventure, 3, ROCK, 1, None)];
    let (mut harness, tap, mut session, station) = at_forge(LOCKER, content, rows, None).await;
    let own = session.own_entity_id().unwrap();
    // The rock's id and its 0x62 field 22 in the last login's bag.
    let rock = |tap: &Tap| {
        let login = own_entity(tap);
        let login = EntityView::parse(&login).unwrap();
        let Some(Val::List(bag)) = login.component(0x196).unwrap().get(0, 0) else {
            panic!("no bag");
        };
        let Val::Obj(slot) = &bag[3] else {
            panic!("not a slot");
        };
        let Some(Val::Prefab { id, overrides, .. }) = slot.get(0, 0) else {
            panic!("not a prefab pointer");
        };
        let (_, identity) = overrides.iter().find(|(wire, _)| *wire == 0x62).unwrap();
        let identity = ComponentView::parse_delta(0x62, identity).unwrap();
        (*id, identity.get(0, 22))
    };
    let lock = |item, locked| {
        let mut payload = libretrvd::world::net_event::encode_params(&[NetParam::Uint(locked)]);
        payload.push(0x00);
        NetEvent {
            name: "ReceiveItemRPCFromClient".into(),
            params: vec![
                NetParam::Int64(item),
                NetParam::Text(b"SetDeconstructLocked".to_vec().into()),
                NetParam::Int(49),
                NetParam::Int64(0),
                NetParam::Text(payload.into()),
            ],
            constant: Some(ContainerKind::Adventure.index()),
        }
    };
    let collect = NetEvent {
        name: "Deconstruct".into(),
        params: vec![
            NetParam::List(vec![NetParam::Int(3)]),
            NetParam::List(vec![NetParam::Int(1)]),
            NetParam::Int64(station),
        ],
        constant: Some(266),
    };
    let failed = || {
        let events = support::store::events_of(&tap.messages(Leg::World, Dir::ToClient));
        let failed = events
            .into_iter()
            .filter(|(name, _)| name == "OnDeconstructFailed");
        failed.map(|(_, params)| params).collect::<Vec<_>>()
    };

    let (id, unlocked) = rock(&tap);
    assert_eq!(unlocked, Some(Val::Int(0)));
    session.send_net_event(&collect).await.unwrap();
    wait_for_record(&tap, "the first refusal", |_| failed().len() == 1).await;
    session.send_net_event(&lock(id, 1)).await.unwrap();
    wait_for_record(&tap, "the lock", |_| {
        !own_updates(&tap, own, 0x196).is_empty()
    })
    .await;
    let runs = own_updates(&tap, own, 0x196);
    let update = UpdateView::parse(&runs[0]).unwrap();
    let bag = update.component(0x196).unwrap().patch(0, 0).unwrap();
    let [(3, Change::Update(Val::Obj(slot)))] = &bag.entries[..] else {
        panic!("not slot 3 alone: {:?}", bag.entries);
    };
    let Some(Val::Patch { changes }) = slot.get(0, 0) else {
        panic!("not changed in place: {slot:?}");
    };
    let [(0x62, identity)] = &changes[..] else {
        panic!("not its 0x62 alone");
    };
    let identity = ComponentView::parse_delta(0x62, identity).unwrap();
    assert_eq!(identity.get(0, 22), Some(Val::Int(1)));
    session.send_net_event(&collect).await.unwrap();
    wait_for_record(&tap, "the second refusal", |_| failed().len() == 2).await;
    let flags = |unknown| vec![NetParam::Int(0), NetParam::Uint(unknown), NetParam::Uint(0)];
    assert_eq!(failed(), [flags(0), flags(1)]);
    assert_eq!(own_updates(&tap, own, 0x196).len(), 1, "the rock was taken");

    // A rejoin keeps the lock; an unlock back to the default stores nothing.
    drop(session);
    harness.wait_for_sessions(0).await;
    let mut session = login_with(tap.as_addr(), client_config(LOCKER)).await;
    let own = session.own_entity_id().unwrap();
    let (id, locked) = rock(&tap);
    assert_eq!(locked, Some(Val::Int(1)));
    let before = own_updates(&tap, own, 0x196).len();
    session.send_net_event(&lock(id, 0)).await.unwrap();
    wait_for_record(&tap, "the unlock", |_| {
        own_updates(&tap, own, 0x196).len() > before
    })
    .await;
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
    let mut store = libretrv_store::Store::open(&harness.db_path).unwrap();
    let account = store.accounts().find_by_glyph_id(&LOCKER.to_string());
    let rows = store.items().load(account.unwrap().unwrap().id).unwrap();
    let stored = rows.iter().find(|row| row.prefab == ROCK).unwrap();
    assert_eq!(stored.data, None);
}

/// Buy-back returns a collected hat for its yield again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn buy_back_returns_a_collected_hat_for_its_yield_again() {
    use libretrv_content::tables::{DeconstructBook, YieldRule};

    const COLLECTOR: u64 = 900_000_000_000_782;
    let block = LOOT[0];
    let given = |prefab: &str, count| Material {
        prefab: prefab.into(),
        count,
    };
    let rule = YieldRule {
        tags: vec!["Legendary".into()],
        fixed: vec![given(block, 4)],
        by_level: BTreeMap::from([(2, vec![given(FLUX, 60)])]),
    };
    let kind = upgrade_station::DECONSTRUCTOR;
    let mut content = forge_content(kind, &[], BTreeMap::new());
    content.deconstruct =
        DeconstructBook::default().with_table(item_type::HAT, kind, "equipment", vec![rule]);
    let hat = |value: f32| {
        let rolls = json!([{"stat": 2, "op": 1, "boosts": 0, "value": value, "top": value * 1.5}]);
        let gear = json!({"rarity": item_rarity::LEGENDARY, "level": 2, "form": 1,
            "rolls": rolls, "stats": [], "look": null});
        Some(json!({ "gear": gear }))
    };
    let rows = vec![
        row(ContainerKind::Adventure, 3, HAT, 1, hat(100.0)),
        row(ContainerKind::Adventure, 4, HAT, 1, hat(200.0)),
    ];
    let (mut harness, tap, mut session, station) = at_forge(COLLECTOR, content, rows, None).await;
    let own = session.own_entity_id().unwrap();
    // An item's path, id and values, in a slot or a record.
    let item = |value: Option<&Val>| match value {
        Some(Val::Obj(slot)) => slot.get(0, 0).cloned(),
        other => other.cloned(),
    };
    let item = |value| match item(value) {
        Some(Val::Prefab {
            path,
            id,
            overrides,
        }) => (path, id, overrides),
        other => panic!("not an item: {other:?}"),
    };
    let login = own_entity(&tap);
    let login = EntityView::parse(&login).unwrap();
    let Some(Val::List(bag)) = login.component(0x196).unwrap().get(0, 0) else {
        panic!("no bag at the login");
    };
    let (_, first, values) = item(bag.get(3));
    let request = |name: &str, picks: [i64; 2]| NetEvent {
        name: name.into(),
        params: vec![
            NetParam::List(picks.map(NetParam::Int).to_vec()),
            // A Buy Back's counts as the real client sends them: 1000 for a record of one piece
            // (OBSERVED on the rig, 2026-11-26); a collect's the stacks' counts.
            NetParam::List(vec![
                NetParam::Int(if name == "BuyBack" { 1000 } else { 1 });
                2
            ]),
            NetParam::Int64(station),
        ],
        constant: Some(266),
    };
    let update = |at: usize| {
        let run = own_updates(&tap, own, 0x214).swap_remove(at);
        let wires: Vec<u64> = UpdateView::parse(&run).unwrap().wires().collect();
        assert_eq!(wires, [0x196, 0x120, 0x214]);
        run
    };

    let collect = request("Deconstruct", [3, 4]);
    session.send_net_event(&collect).await.unwrap();
    wait_for_record(&tap, "the collect", |_| {
        !own_updates(&tap, own, 0x214).is_empty()
    })
    .await;
    let run = update(0);
    let log = UpdateView::parse(&run).unwrap();
    let log = log.component(0x214).unwrap().patch(0, 0).unwrap();
    let [(0, Change::Replace(Val::Obj(record))), (1, _)] = &log.entries[..] else {
        panic!("not two records added: {:?}", log.entries);
    };
    assert_eq!((log.count, log.removed.len()), (2, 0));
    let (path, id, kept) = item(record.get(0, 0));
    assert!(
        path == HAT && id != first && kept == values,
        "not the hat as it was"
    );
    assert_eq!(record.get(0, 1), Some(&Val::Int(1)));
    assert!(matches!(record.get(0, 2), Some(Val::Obj(at)) if at.get(0, 0).is_some()));
    let given = |prefab: &str, count| {
        let material = Obj::new().with(0, Val::Str(prefab.into()));
        Val::Obj(material.with(1, Val::Int(count)))
    };
    let per_unit = Val::List(vec![given(block, 4), given(FLUX, 60)]);
    assert_eq!(record.get(0, 3), Some(&per_unit));
    assert_eq!(record.get(0, 6), Some(&Val::Int(kind)));

    // One flux trashed: the first hat comes back alone.
    let trash = |slot| NetEvent {
        name: "TrashItem".into(),
        params: vec![NetParam::Int(slot), NetParam::Int(1)],
        constant: Some(ContainerKind::Currency.index()),
    };
    session.send_net_event(&trash(1)).await.unwrap();
    session
        .send_net_event(&request("BuyBack", [0, 1]))
        .await
        .unwrap();
    let failed = || {
        let events = support::store::events_of(&tap.messages(Leg::World, Dir::ToClient));
        let failed = events
            .into_iter()
            .filter(|(name, _)| name == "OnBuyBackFailed");
        failed.map(|(_, params)| params).collect::<Vec<_>>()
    };
    wait_for_record(&tap, "the buy back", |_| !failed().is_empty()).await;
    assert_eq!(failed(), [vec![NetParam::Int(1)]]);
    let run = update(1);
    let messages = tap.messages(Leg::World, Dir::ToClient);
    let sent = |m: &RawMessage| m.field(1)?.value.as_bytes().cloned();
    let updated = messages
        .iter()
        .position(|m| sent(m).is_some_and(|sent| sent == run));
    let refused = messages.iter().position(|m| {
        m.type_id == wire::WorldNetEvent::TYPE_ID && server_event(m).1 == "OnBuyBackFailed"
    });
    assert!(
        matches!((updated, refused), (Some(updated), Some(refused)) if updated < refused),
        "the refusal came first"
    );
    let update = UpdateView::parse(&run).unwrap();
    let bag = update.component(0x196).unwrap().patch(0, 0).unwrap();
    let [(_, Change::Update(back))] = &bag.entries[..] else {
        panic!("not one slot filled: {:?}", bag.entries);
    };
    let (path, back, kept) = item(Some(back));
    assert!(path == HAT && ![first, id].contains(&back) && kept == values);
    let currency = update.component(0x120).unwrap().patch(0, 0).unwrap();
    let left = |count| Change::Update(Val::Obj(Obj::new().with(1, Val::Int(count))));
    assert_eq!(currency.entries, [(0, left(4)), (1, left(59))]);
    let log = update.component(0x214).unwrap().patch(0, 0).unwrap();
    assert_eq!((log.count, log.entries.len(), log.removed), (1, 0, vec![0]));

    // The failed try kept nothing it took: a Block Element trashed leaves 3.
    let before = own_updates(&tap, own, 0x120).len();
    session.send_net_event(&trash(0)).await.unwrap();
    wait_for_record(&tap, "the trash", |_| {
        own_updates(&tap, own, 0x120).len() > before
    })
    .await;
    let run = own_updates(&tap, own, 0x120).swap_remove(before);
    let update = UpdateView::parse(&run).unwrap();
    let currency = update.component(0x120).unwrap().patch(0, 0).unwrap();
    assert_eq!(currency.entries, [(0, left(3))]);
    drop(session);
    harness.wait_for_sessions(0).await;
    let session = login_with(tap.as_addr(), client_config(COLLECTOR)).await;
    let login = own_entity(&tap);
    let login = EntityView::parse(&login).unwrap();
    let records = login.component(0x214).unwrap().get(0, 0);
    let Some(Val::Map(records)) = records else {
        panic!("no records at the login: {records:?}");
    };
    let [(1, Val::Obj(record))] = &records[..] else {
        panic!("not the second hat's record alone: {records:?}");
    };
    let whole = (record.get(0, 4), record.get(0, 5));
    assert_eq!(
        whole,
        (Some(&Val::List(Vec::new())), Some(&Val::Bool(false)))
    );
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
    Arc::new(HubEntry::synthetic_with(dressed_players(), None).unwrap())
}

/// `players` knowing the auras `unowned` and `owned` (`collections/aura/aura_<name>`), every
/// player owning those of `owned` beside the synthetic defaults, as the install's own eight.
fn with_auras(players: PlayerBuilder, unowned: &[&str], owned: &[&str]) -> Arc<HubEntry> {
    use libretrv_content::tables::{Collectable, Unlocks, collection_type};
    use libretrvd::world::content::SYNTHETIC_MARK;

    let aura = |name: &&str| format!("collections/aura/aura_{name}");
    let known = unowned.iter().chain(owned).map(aura).collect();
    let first = [(2, "mount"), (5, "magrider"), (6, "flask")]
        .map(|(kind, dir)| (kind, format!("collections/{dir}/{SYNTHETIC_MARK}_1")));
    let defaults = first
        .into_iter()
        .chain(owned.iter().map(|name| (collection_type::AURA, aura(name))));
    let unlocks = Unlocks {
        defaults: defaults
            .map(|(kind, key)| Collectable { kind, key })
            .collect(),
        children: Vec::new(),
    };
    let players = players.with_owned_only(collection_type::AURA, known);
    Arc::new(HubEntry::synthetic_with(players.with_unlocks(&unlocks), None).unwrap())
}

/// The synthetic builder with the looks of [`dressed_hub`].
fn dressed_players() -> PlayerBuilder {
    use libretrv_content::tables::{Appearance, AttachPoint, appearance_type};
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
        group: String::new(),
    };
    PlayerBuilder::synthetic().with_looks(GearLooks::from_parts(entries, items, vec![crown]))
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
    harness.collect(id, CROWN).await;
    harness.allow_and_skip(GLYPH + 1, "Zq Watcher").await;
    let (tap_a, tap_b) = (
        Tap::start(&harness, untouched()).await,
        Tap::start(&harness, untouched()).await,
    );
    let mut a = login_with(tap_a.as_addr(), client_config(GLYPH)).await;
    let mut b = login_with(tap_b.as_addr(), client_config(GLYPH + 1)).await;
    let own = a.own_entity_id().unwrap();
    b.wait_for_event(TIMEOUT, |event| {
        matches!(event, libretrv_client::Event::PlayerArrived { entity_id, .. } if *entity_id == own)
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

/// A hat put on over a worn one answers as na's 6 hat and face equips (103-473) did: one own
/// update of the bag slot left, the hat slot, the rig, the hat's binding sent again unchanged,
/// the head with its mode though the mode stayed, and the stats.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn equipping_a_hat_over_a_worn_hat_answers_in_the_official_order() {
    const NA: [u64; 6] = [0x196, 0x1c0, 0x50, 0x84, 0xdc, 0x0e];
    let mut harness = Harness::start_with(Options {
        world_content: Some(content()),
        content: Some(dressed_hub()),
        ..Options::default()
    })
    .await;
    let id = harness.allow_and_skip(GLYPH, NAME).await;
    let tap = Tap::start(&harness, untouched()).await;
    let mut a = login_with(tap.as_addr(), client_config(GLYPH)).await;
    let own = a.own_entity_id().unwrap();
    let mut admin = harness.admin().await;
    let account = AccountRef::Id(AccountId(id));
    let level = LevelSetParams {
        account,
        level: 30,
        class: None,
    };
    admin.call(&Request::LevelSet(level)).await.unwrap();
    for (n, (prefab, rarity)) in [(HAT, 0), (SHADOW_HAT, 7)].into_iter().enumerate() {
        let granted = grant(&mut admin, id, prefab, rarity).await;
        let bag_slot = i64::from(granted.slots[0].slot);
        a.send_net_event(&equip_event("EquipItem", bag_slot))
            .await
            .unwrap();
        wait_for_record(&tap, "the hat's equip", |_| {
            rig_updates(&tap, own).len() > n
        })
        .await;
    }
    let run = rig_updates(&tap, own).pop().unwrap();
    assert_eq!(wires(&run), NA);
    let update = UpdateView::parse(&run).unwrap();
    let bindings = update.component(0x84).unwrap();
    let hat_binding = bindings.patch(0, 0).unwrap().entries;
    assert_eq!(hat_binding.len(), 1);
    assert_eq!(hat_binding[0].0, u64::try_from(slot_type::HAT).unwrap());
    assert_eq!(bindings.get(0, 2), None);
    // The made-up hats set no mode bit: f0 goes though it stayed 0.
    let head = update.component(0xdc).unwrap();
    assert_eq!(head.get(0, 0), Some(Val::Int(0)));
    let shadow = Val::Str("zq_shadow_hat.blueprint".into());
    assert_eq!(head.get(0, 8), Some(shadow));
    drop(a);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// A gem's 0x2D2 field 5 entry: its `StatRollInfo` fields 0, 2, 8 and 9, its list, its field 5,
/// and the amount of 0x82's modifier at its place; a stat with no roll has no fields 8, 9 and 5,
/// here 0.
type SentRoll = (i64, f32, f32, f32, Vec<f32>, i64, f32);

/// Each roll of the gem in the bag slot `slot`.
fn gem_rolls(slot: &Val) -> Vec<SentRoll> {
    let Val::Obj(slot) = slot else {
        panic!("not a slot");
    };
    let Some(Val::Prefab { overrides, .. }) = slot.get(0, 0) else {
        panic!("not a prefab pointer");
    };
    sent_rolls(overrides)
}

/// Each roll a gem's components `sent` carry.
fn sent_rolls(sent: &[(u64, Vec<u8>)]) -> Vec<SentRoll> {
    let float = |value: Option<&Val>| match value {
        Some(Val::F32(value)) => *value,
        other => panic!("not a float: {other:?}"),
    };
    let objects = |list: Option<&Val>| match list {
        Some(Val::List(list)) => list.clone(),
        other => panic!("not a list: {other:?}"),
    };
    let int = |value: Option<&Val>| match value {
        Some(Val::Int(value)) => *value,
        other => panic!("not an int: {other:?}"),
    };
    let delta = |wire| {
        let (_, body) = sent.iter().find(|(at, _)| *at == wire).unwrap();
        libretrv_entity::ComponentView::parse_delta(wire, body).unwrap()
    };
    let Some(Val::Obj(rolls)) = delta(0x2d2).field(5) else {
        panic!("no rolls");
    };
    let amounts = objects(delta(0x82).field(1).as_ref());
    let entries = objects(rolls.get(0, 0));
    let fields = |(entry, amount): (&Val, &Val)| {
        let (Val::Obj(entry), Val::Obj(amount)) = (entry, amount) else {
            panic!("not an entry");
        };
        let Some(Val::Obj(info)) = entry.get(0, 0) else {
            panic!("no StatRollInfo");
        };
        let ups = objects(entry.get(0, 1))
            .iter()
            .map(|up| float(Some(up)))
            .collect();
        let [low, high] = [8, 9].map(|field| info.get(0, field).map_or(0.0, |v| float(Some(v))));
        let (stat, value) = (int(info.get(0, 0)), float(info.get(0, 2)));
        let fractions = entry.get(0, 5).map_or(0, |v| int(Some(v)));
        let amount = float(amount.get(0, 2));
        (stat, value, low, high, ups, fractions, amount)
    };
    entries.iter().zip(&amounts).map(fields).collect()
}

/// Gems log in with their rolls in the official form, and stored ones keep their amounts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn gems_log_in_with_their_rolls_in_the_official_form_and_stored_ones_keep_their_amounts() {
    use libretrv_content::tables::{GemLevel, GemStatRange, GemTier, GemTiers, WeightedStat};
    use libretrv_world::gems::{GemSpec, make};
    use libretrv_world::inventory::ItemData;

    let ranges = [
        (0, 100.0, 200.0, 20.0),
        (7, 1.0, 2.0, 0.5),
        (22, 10.0, 20.0, 2.0),
    ];
    let level = |at| {
        let rewards = vec![if at == 1 || at == 5 { 2 } else { 3 }];
        let random = vec![(1.0, vec![2]); usize::from(at == 1)];
        (
            at,
            GemLevel {
                rewards,
                random,
                ..GemLevel::default()
            },
        )
    };
    let tier = GemTier {
        highest_level: 6,
        stat_count: 3,
        ranges: ranges
            .map(|(stat, low, high, step)| GemStatRange {
                stat,
                op: 1,
                low,
                high,
                step,
            })
            .to_vec(),
        levels: (1..=6).map(level).collect(),
        ..GemTier::default()
    };
    let mut content = Arc::unwrap_or_clone(content());
    let mut def = content.items.get(GEM).unwrap().clone();
    let weighted = |(stat, ..): (i64, f32, f32, f32)| WeightedStat {
        stat,
        op: 1,
        weight: 1.0,
    };
    def.gem.as_mut().unwrap().pool = ranges.map(weighted).to_vec();
    let spec = GemSpec {
        level: Some(6),
        ..GemSpec::default()
    };
    let made = ItemData::Gem(make(&def, 8, Some(&tier), &spec, 7).unwrap());
    content.gem_tiers = GemTiers {
        tiers: BTreeMap::from([(8, tier)]),
    };
    let modifier = |stat, amount| json!({"stat": stat, "op": 1, "amount": amount, "label": "", "flags": 3, "depth_factor": 0.0, "depth_mode": 0, "added": 0.0});
    let stored = json!({"gem": {"tier": 8, "level": 3, "steps": [2, 0],
        "stats": [modifier(7, 2.25), modifier(22, 26.0), modifier(0, 1.0e7)]}});
    let bag = |slot, data| row(ContainerKind::Adventure, slot, GEM, 1, Some(data));
    let rows = vec![bag(0, serde_json::to_value(made).unwrap()), bag(1, stored)];
    let (mut harness, tap, session, _) = at_forge(900_000_000_000_781, content, rows, None).await;
    let entity = own_entity(&tap);
    let view = EntityView::parse(&entity).unwrap();
    let Some(Val::List(bag)) = view.component(0x196).unwrap().get(0, 0) else {
        panic!("no bag");
    };
    let made = gem_rolls(&bag[0]);
    assert_eq!(made.len(), 3);
    for (at, (stat, value, low, high, ups, fractions, amount)) in made.into_iter().enumerate() {
        let steps = if at < 2 { 4 } else { 1 };
        let (_, tier_low, tier_high, step) = ranges.into_iter().find(|r| r.0 == stat).unwrap();
        assert!((0.0..1.0).contains(&ups[0]), "{ups:?}");
        assert_eq!(ups[1..], vec![-1.0; steps]);
        let stepped = steps as f32 * step;
        assert_eq!((low, high), (tier_low + stepped, tier_high + stepped));
        assert_eq!(fractions, 1);
        assert_eq!((value, amount), (low + ups[0] * (high - low), value));
    }
    assert_eq!(
        gem_rolls(&bag[1]),
        [
            (7, 2.25, 2.0, 3.0, vec![0.25, -1.0, -1.0], 1, 2.25),
            (22, 26.0, 16.0, 26.0, vec![1.0, -1.0, -1.0, -1.0], 1, 26.0),
            (0, 1.0e7, 0.0, 0.0, Vec::new(), 0, 1.0e7),
        ]
    );
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// The Gem Forge raises a socketed gem's stat for a focus and answers its result first, as S1's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_gem_forge_raises_a_socketed_gem_s_stat_for_a_focus_and_answers_its_result_first() {
    use libretrv_content::tables::{Booster, GemStatRange, GemTier, GemTiers};
    const FOCUS: &str = "item/gem/booster/augment2";

    let glim = Material {
        prefab: GLIM.into(),
        count: 75,
    };
    let offered = [(upgrade_type::ADD_GEM_STAT_BONUS, vec![glim])];
    let content = forge_content(upgrade_station::GEM_FORGE, &offered, BTreeMap::new());
    let mut items = content.items.items.clone();
    items.push(ItemDef {
        category: "Crafting".into(),
        stackable: true,
        booster: Some(Booster {
            augment: 0.05,
            ..Booster::default()
        }),
        ..ItemDef::new(FOCUS)
    });
    let range = |stat, low, high, step| GemStatRange {
        stat,
        op: 1,
        low,
        high,
        step,
    };
    let tier = GemTier {
        highest_level: 5,
        stat_count: 3,
        ranges: vec![range(0, 100.0, 200.0, 20.0), range(7, 1.0, 2.0, 0.5)],
        ..GemTier::default()
    };
    let content = content
        .with_items(ItemCatalog::from_items(items))
        .with_gem_tiers(GemTiers {
            tiers: BTreeMap::from([(8, tier)]),
        });
    // In each class's first gem slot a gem of two rolls, each a fraction of 0.5 and a step: 170
    // of 120 to 220, and 2 of 1.5 to 2.5. In the currency bag 100 Glim and 2 foci.
    let modifier = |stat, amount| json!({"stat": stat, "op": 1, "amount": amount, "label": "", "flags": 3, "depth_factor": 0.0, "depth_mode": 0, "added": 0.0});
    let roll = |stat, low, high| json!({"stat": stat, "op": 1, "ups": [0.5, -1.0], "low": low, "high": high});
    let gem = json!({"gem": {"tier": 8, "level": 2,
        "stats": [modifier(0, 170.0), modifier(7, 2.0)],
        "rolls": [roll(0, 120.0, 220.0), roll(7, 1.5, 2.5)]}});
    let socketed = |class: i64| {
        let slot = u32::try_from(class << 16).unwrap();
        row(ContainerKind::Gems, slot, GEM, 1, Some(gem.clone()))
    };
    let mut rows: Vec<ItemRow> = CLASS_NUMBERS.iter().map(|(n, _)| socketed(*n)).collect();
    rows.push(row(ContainerKind::Currency, 0, GLIM, 100, None));
    rows.push(row(ContainerKind::Currency, 1, FOCUS, 2, None));
    let (mut harness, tap, mut session, forge) =
        at_forge(900_000_000_000_782, content, rows, None).await;
    let own = session.own_entity_id().unwrap();
    let entity = own_entity(&tap);
    let view = EntityView::parse(&entity).unwrap();
    let Some(Val::Int(class)) = view.component(0x14).unwrap().get(0, 2) else {
        panic!("no active class");
    };
    let improve = |booster: &str| {
        let mut event = upgrade_item(class << 16, upgrade_type::ADD_GEM_STAT_BONUS, forge);
        event.params[1] = NetParam::Int(i64::from(ContainerKind::Gems.index()));
        event.params[4] = NetParam::Text(booster.as_bytes().to_vec().into());
        event.params[5] = NetParam::Int(0);
        event
    };
    session
        .send_net_event(&improve("item/gem/booster/chaosspark"))
        .await
        .unwrap();
    let asked = std::time::Instant::now();
    session.send_net_event(&improve(FOCUS)).await.unwrap();
    wait_for_record(&tap, "the upgrade's update", |_| {
        !own_updates(&tap, own, 0x2d8).is_empty()
    })
    .await;
    assert!(asked.elapsed() >= libretrvd::world::EQUIP_ANSWER_DELAY);

    // The result on the gem inventory, once, before the one update.
    let messages = tap.messages(Leg::World, Dir::ToClient);
    let runs = own_updates(&tap, own, 0x2d8);
    assert_eq!(runs.len(), 1, "the refused request was answered");
    let sent = |at: &usize| messages[*at].type_id == wire::WorldNetEvent::TYPE_ID;
    let finished: Vec<usize> = (0..messages.len())
        .filter(|at| sent(at) && server_event(&messages[*at]).1 == "ReceiveItemRPC")
        .collect();
    let [at] = finished[..] else {
        panic!("not one result: {finished:?}");
    };
    let event = wire::WorldNetEvent::from_raw(&messages[at]).unwrap();
    assert_eq!(event.event_constant, Some(ContainerKind::Gems.index()));
    let mut result = libretrvd::world::net_event::encode_params(&[NetParam::Int(2)]);
    result.push(0);
    let named = NetParam::text("OnUpgradeFinished");
    let answer = [named, NetParam::Int(361), NetParam::text(result)];
    assert_eq!(server_event(&messages[at]).2[1..], answer);
    let run = |message: &RawMessage| message.field(1)?.value.as_bytes().cloned();
    let updated = messages
        .iter()
        .position(|message| run(message).is_some_and(|run| run == runs[0]));
    assert!(
        updated.is_some_and(|updated| at < updated),
        "the result came after"
    );

    // The cost, the gem in place and the gems' stats.
    let update = UpdateView::parse(&runs[0]).unwrap();
    let wires: Vec<u64> = update.components().iter().map(|c| c.wire()).collect();
    assert_eq!(wires, [0x120, 0x2d8, 0x0e]);
    let currency = update.component(0x120).unwrap().patch(0, 0).unwrap();
    assert_eq!(currency.entries, [(0, left(25)), (1, left(1))]);
    let changes = patched_gem(&update, class);
    let raised = 0.5_f32 + 0.05;
    let value = 120.0 + raised * 100.0;
    assert_eq!(
        sent_rolls(&changes),
        [
            (0, value, 120.0, 220.0, vec![raised, -1.0], 1, value),
            (7, 2.0, 1.5, 2.5, vec![0.5, -1.0], 1, 2.0),
        ]
    );
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// A Fierce gem rerolls a stat from its whole pool, and Move Boost moves a fraction; each is
/// answered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fierce_gem_rerolls_to_health_from_its_second_list_and_move_boost_moves_a_fraction() {
    use libretrv_content::tables::{GemStatRange, GemTier, GemTiers, WeightedStat};
    const SPARK: &str = "item/gem/booster/chaosspark";
    const FLARE: &str = "item/gem/booster/chaosflare";

    let one = |prefab: &str| Material {
        prefab: prefab.into(),
        count: 1,
    };
    let offered = [
        (upgrade_type::RESELECT_GEM_STATS, Vec::new()),
        (upgrade_type::MOVE_GEM_UPGRADE, vec![one(FLARE)]),
    ];
    let content = forge_content(upgrade_station::GEM_FORGE, &offered, BTreeMap::new());
    // A red Fierce gem as the install's `red_t10_concat1`: physical damage, critical hit and
    // critical damage, then the second list's percent and flat health and those three.
    let weighted = |(stat, op)| WeightedStat {
        stat,
        op,
        weight: 1.0,
    };
    let mut items = content.items.items.clone();
    let def = items.iter_mut().find(|def| def.path == GEM).unwrap();
    let gem = def.gem.as_mut().unwrap();
    gem.colours = vec![0];
    gem.pool = [(0, 1), (7, 1), (22, 1)].map(weighted).to_vec();
    gem.more = [(2, 0), (2, 1), (0, 1), (7, 1), (22, 1)]
        .map(weighted)
        .to_vec();
    for booster in [SPARK, FLARE] {
        items.push(ItemDef {
            category: "Crafting".into(),
            stackable: true,
            ..ItemDef::new(booster)
        });
    }
    // Magic damage has a range too: only the gem's pool keeps it out.
    let range = |(stat, op)| GemStatRange {
        stat,
        op,
        low: 10.0,
        high: 20.0,
        step: 1.0,
    };
    let ranges = [(0, 1), (1, 1), (7, 1), (22, 1), (2, 0), (2, 1)];
    let tier = GemTier {
        highest_level: 5,
        stat_count: 3,
        ranges: ranges.map(range).to_vec(),
        reroll: vec![one(SPARK)],
        ..GemTier::default()
    };
    // The station lists tier 1's Reroll Stat cost (FACT, `FUN_1407efc40`).
    let content = content
        .with_items(ItemCatalog::from_items(items))
        .with_gem_tiers(GemTiers {
            tiers: BTreeMap::from([(1, tier.clone()), (8, tier)]),
        });
    // Physical damage of two fractions, the others of one, in each class's first gem slot; a
    // Chaos Spark and a Chaos Flare in the currency bag.
    let modifier = |stat| json!({"stat": stat, "op": 1, "amount": 15.0, "label": "", "flags": 3, "depth_factor": 0.0, "depth_mode": 0, "added": 0.0});
    let roll =
        |stat, ups: &[f32]| json!({"stat": stat, "op": 1, "ups": ups, "low": 10.0, "high": 20.0});
    let gem = json!({"gem": {"tier": 8, "level": 2,
        "stats": [modifier(0), modifier(7), modifier(22)],
        "rolls": [roll(0, &[0.5, 0.25]), roll(7, &[0.5]), roll(22, &[0.5])]}});
    let socketed = |class: i64| {
        let slot = u32::try_from(class << 16).unwrap();
        row(ContainerKind::Gems, slot, GEM, 1, Some(gem.clone()))
    };
    let mut rows: Vec<ItemRow> = CLASS_NUMBERS.iter().map(|(n, _)| socketed(*n)).collect();
    rows.push(row(ContainerKind::Currency, 0, SPARK, 1, None));
    rows.push(row(ContainerKind::Currency, 1, FLARE, 1, None));
    let (mut harness, tap, mut session, forge) =
        at_forge(900_000_000_000_783, content, rows, None).await;
    let own = session.own_entity_id().unwrap();
    let entity = own_entity(&tap);
    let view = EntityView::parse(&entity).unwrap();
    let Some(Val::Int(class)) = view.component(0x14).unwrap().get(0, 2) else {
        panic!("no active class");
    };
    let forged = |upgrade, booster: &str, arg| {
        let mut event = upgrade_item(class << 16, upgrade, forge);
        event.params[1] = NetParam::Int(i64::from(ContainerKind::Gems.index()));
        event.params[4] = NetParam::Text(booster.as_bytes().to_vec().into());
        event.params[5] = NetParam::Int(arg);
        event
    };
    let rolls_after = |count: usize| {
        let runs = own_updates(&tap, own, 0x2d8);
        assert_eq!(runs.len(), count);
        sent_rolls(&patched_gem(
            &UpdateView::parse(runs.last().unwrap()).unwrap(),
            class,
        ))
    };

    // Reroll Stat on critical hit: health, flat or percent, its fraction kept.
    let reroll = forged(upgrade_type::RESELECT_GEM_STATS, SPARK, 1);
    session.send_net_event(&reroll).await.unwrap();
    wait_for_record(&tap, "the reroll's update", |_| {
        !own_updates(&tap, own, 0x2d8).is_empty()
    })
    .await;
    let rolled: Vec<(i64, Vec<f32>)> = rolls_after(1).into_iter().map(|r| (r.0, r.4)).collect();
    assert_eq!(
        rolled,
        [(0, vec![0.5, 0.25]), (2, vec![0.5]), (22, vec![0.5])]
    );

    // Move Boost on physical damage: its last fraction to one of the others.
    let moved = forged(upgrade_type::MOVE_GEM_UPGRADE, FLARE, 0);
    session.send_net_event(&moved).await.unwrap();
    wait_for_record(&tap, "the move's update", |_| {
        own_updates(&tap, own, 0x2d8).len() == 2
    })
    .await;
    let ups: Vec<Vec<f32>> = rolls_after(2).into_iter().map(|r| r.4).collect();
    assert_eq!(ups[0], [0.5]);
    let mut others = [ups[1].clone(), ups[2].clone()];
    others.sort_by_key(Vec::len);
    assert_eq!(others, [vec![0.5], vec![0.5, 0.25]]);

    // Each answered OnUpgradeFinished with Success.
    let mut result = libretrvd::world::net_event::encode_params(&[NetParam::Int(2)]);
    result.push(0);
    let answer = [
        NetParam::text("OnUpgradeFinished"),
        NetParam::Int(361),
        NetParam::text(result),
    ];
    let messages = tap.messages(Leg::World, Dir::ToClient);
    let answers: Vec<_> = messages
        .iter()
        .filter(|message| message.type_id == wire::WorldNetEvent::TYPE_ID)
        .map(server_event)
        .filter(|event| event.1 == "ReceiveItemRPC")
        .map(|event| event.2[1..].to_vec())
        .collect();
    assert_eq!(answers, [answer.clone(), answer]);
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// A slot's count left, as a container's delta carries it.
fn left(count: i64) -> Change {
    Change::Update(Val::Obj(
        libretrv_entity::Obj::new().with(1, Val::Int(count)),
    ))
}

/// The components of the gem `update` patches in place, alone in the first gem slot of `class`.
fn patched_gem(update: &UpdateView, class: i64) -> Vec<(u64, Vec<u8>)> {
    use libretrv_content::binfab::{DeltaEntry, Pointer, Value};

    let gems = update.component(0x2d8).unwrap();
    let Some(Value::MapDelta { entries, .. }) = gems.sections()[0].get(0) else {
        panic!("not a map delta of the classes");
    };
    let [(entry, DeltaEntry::Update(Value::Object(entry_body)))] = &entries[..] else {
        panic!("not one class patched: {entries:?}");
    };
    assert_eq!(*entry, u64::try_from(class).unwrap());
    let Some(Value::VectorDelta { entries, .. }) = entry_body.get(0) else {
        panic!("not the class's slots in part");
    };
    let [(0, Value::Object(slot))] = &entries[..] else {
        panic!("not the first slot alone: {entries:?}");
    };
    let Some(Value::Pointer(Pointer::Other(payload))) = slot.get(0) else {
        panic!("not a pointer: {slot:?}");
    };
    let changes = payload.strip_prefix(&[1, 0]).expect("changed in place");
    let changes = UpdateView::parse(changes).unwrap();
    let changes = changes.components().iter();
    changes.map(|c| (c.wire(), c.body().to_vec())).collect()
}

/// A gem level-up takes its dust and steps each roll, and a failure fills the karma.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gem_level_up_takes_its_dust_and_steps_each_roll_and_a_failure_fills_the_karma() {
    use libretrv_content::tables::{GemDusts, GemInsurance, GemLevel, GemStatRange, GemTier};
    const DUST: &str = LOOT[1];

    let range = |stat, low, high, step| GemStatRange {
        stat,
        op: 1,
        low,
        high,
        step,
    };
    let level = |chance| GemLevel {
        rewards: vec![3],
        materials: vec![Material {
            prefab: FLUX.into(),
            count: 19,
        }],
        chance,
        dust: 10,
        ..GemLevel::default()
    };
    let tier = GemTier {
        highest_level: 7,
        stat_count: 3,
        ranges: vec![
            range(0, 100.0, 200.0, 20.0),
            range(22, 10.0, 20.0, 2.0),
            range(7, 1.0, 2.0, 0.5),
        ],
        levels: BTreeMap::from([(6, level(1.0)), (7, level(0.0))]),
        ..GemTier::default()
    };
    let mut content = Arc::unwrap_or_clone(content());
    content.gem_tiers.tiers.insert(8, tier);
    let mut dusts = vec![(String::new(), String::new()); 6];
    dusts[3].0 = DUST.into();
    content.gem_dusts = GemDusts { fields: dusts };
    let horseshoe = "item/gem/booster/zq_horseshoe";
    content.gem_insurance = GemInsurance {
        entries: vec![(horseshoe.into(), upgrade_type::ADD_GEM_QUALITY)],
    };
    // S1's gem: physical and critical damage with three steps, critical hit with none, each at a
    // fraction of 0.5. In the currency bag the flux and the dust of two tries.
    let modifier = |stat, amount| json!({"stat": stat, "op": 1, "amount": amount, "label": "", "flags": 3, "depth_factor": 0.0, "depth_mode": 0, "added": 0.0});
    let roll =
        |stat, ups, low, high| json!({"stat": stat, "op": 1, "ups": ups, "low": low, "high": high});
    let stepped = json!([0.5, -1.0, -1.0, -1.0]);
    let gem = json!({"gem": {"tier": 8, "level": 5,
        "stats": [modifier(0, 210.0), modifier(22, 21.0), modifier(7, 1.5)],
        "rolls": [roll(0, &stepped, 160.0, 260.0), roll(22, &stepped, 16.0, 26.0),
            roll(7, &json!([0.5]), 1.0, 2.0)]}});
    let socketed = |class: i64| {
        let slot = u32::try_from(class << 16).unwrap();
        row(ContainerKind::Gems, slot, GEM, 1, Some(gem.clone()))
    };
    let mut rows: Vec<ItemRow> = CLASS_NUMBERS.iter().map(|(n, _)| socketed(*n)).collect();
    rows.push(row(ContainerKind::Currency, 0, FLUX, 38, None));
    rows.push(row(ContainerKind::Currency, 1, DUST, 20, None));
    let (mut harness, tap, mut session, _) =
        at_forge(900_000_000_000_783, content, rows, None).await;
    let own = session.own_entity_id().unwrap();
    let entity = own_entity(&tap);
    let view = EntityView::parse(&entity).unwrap();
    let Some(Val::Int(class)) = view.component(0x14).unwrap().get(0, 2) else {
        panic!("no active class");
    };
    let level_up = |booster: &str| {
        let mut event = upgrade_item(class << 16, upgrade_type::ADD_GEM_QUALITY, 0);
        event.params[1] = NetParam::Int(i64::from(ContainerKind::Gems.index()));
        event.params[4] = NetParam::Text(booster.as_bytes().to_vec().into());
        event
    };
    session.send_net_event(&level_up(horseshoe)).await.unwrap();
    let mut results = Vec::new();
    for tries in 1..=2 {
        session.send_net_event(&level_up("")).await.unwrap();
        wait_for_record(&tap, "the try's update", |_| {
            own_updates(&tap, own, 0x2d8).len() == tries
        })
        .await;
        let messages = tap.messages(Leg::World, Dir::ToClient);
        let sent = messages
            .iter()
            .filter(|m| m.type_id == wire::WorldNetEvent::TYPE_ID);
        let finished = sent.filter(|m| server_event(m).1 == "ReceiveItemRPC");
        results.extend(
            finished
                .skip(results.len())
                .map(|m| server_event(m).2[3].clone()),
        );
    }
    let result = |result| {
        let mut params = libretrvd::world::net_event::encode_params(&[NetParam::Int(result)]);
        params.push(0);
        NetParam::text(params)
    };
    assert_eq!(
        results,
        [result(2), result(3)],
        "the refused request was answered"
    );

    // The success: the cost, the gem a level up with a step on each roll, and the gems' stats.
    let runs = own_updates(&tap, own, 0x2d8);
    let update = UpdateView::parse(&runs[0]).unwrap();
    let wires: Vec<u64> = update.components().iter().map(|c| c.wire()).collect();
    assert_eq!(wires, [0x120, 0x2d8, 0x0e]);
    let currency = update.component(0x120).unwrap().patch(0, 0).unwrap();
    assert_eq!(currency.entries, [(0, left(19)), (1, left(10))]);
    let changes = patched_gem(&update, class);
    let field = |changes: &[(u64, Vec<u8>)], wire, field| {
        let (_, body) = changes.iter().find(|(at, _)| *at == wire).unwrap();
        libretrv_entity::ComponentView::parse_delta(wire, body)
            .unwrap()
            .field(field)
    };
    assert_eq!(field(&changes, 0x2d2, 4), Some(Val::Int(6)));
    let four = vec![0.5, -1.0, -1.0, -1.0, -1.0];
    assert_eq!(
        sent_rolls(&changes),
        [
            (0, 230.0, 180.0, 280.0, four.clone(), 1, 230.0),
            (22, 23.0, 18.0, 28.0, four, 1, 23.0),
            (7, 2.0, 1.5, 2.5, vec![0.5, -1.0], 1, 2.0),
        ]
    );
    assert!(changes.iter().all(|(wire, _)| *wire != 0x2a4));

    // The failure: the cost again, and the gem at level 6 with its karma.
    let update = UpdateView::parse(&runs[1]).unwrap();
    let currency = update.component(0x120).unwrap().patch(0, 0).unwrap();
    let emptied: Vec<u64> = currency.entries.iter().map(|(at, _)| *at).collect();
    assert_eq!(emptied, [0, 1]);
    let changes = patched_gem(&update, class);
    assert_eq!(field(&changes, 0x2d2, 4), Some(Val::Int(6)));
    let karma = libretrv_entity::Obj::new()
        .with(0, Val::Str("success".into()))
        .with(1, Val::Int(25));
    let karma = Some(Val::List(vec![Val::Obj(karma)]));
    assert_eq!(field(&changes, 0x2a4, 0), karma);
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// A gem at its top level goes up a tier for its converter and keeps its rolls.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gem_at_its_top_level_goes_up_a_tier_for_its_converter_and_keeps_its_rolls() {
    use libretrv_content::tables::{GemInsurance, GemStatRange, GemTier};
    // Two of the catalog's materials stand in for two converters the tab offers.
    const CONVERTER: &str = TENTACLE;
    const OTHER: &str = PEARL;

    let range = |stat, low, high, step| GemStatRange {
        stat,
        op: 1,
        low,
        high,
        step,
    };
    let from = GemTier {
        highest_level: 5,
        stat_count: 3,
        ranges: vec![range(0, 100.0, 200.0, 20.0), range(7, 1.0, 2.0, 0.5)],
        tier_up: (2, item_rarity::CRYSTAL1),
        converter: vec![Material {
            prefab: CONVERTER.into(),
            count: 1,
        }],
        ..GemTier::default()
    };
    let to = GemTier {
        highest_level: 7,
        stat_count: 3,
        ranges: vec![range(0, 200.0, 300.0, 40.0), range(7, 2.0, 3.0, 1.0)],
        ..GemTier::default()
    };
    let mut content = Arc::unwrap_or_clone(content());
    content.gem_tiers.tiers.extend([(8, from), (9, to)]);
    let upgrade = upgrade_type::UPGRADE_GEM_TIER;
    content.gem_insurance = GemInsurance {
        entries: vec![(CONVERTER.into(), upgrade), (OTHER.into(), upgrade)],
    };
    // A gem of two rolls: physical damage at a fraction of 0.5 and two steps, 190 of 140 to 240,
    // and critical hit at 0.5 and a step, 2 of 1.5 to 2.5. In the currency bag both converters.
    let modifier = |stat, amount| json!({"stat": stat, "op": 1, "amount": amount, "label": "", "flags": 3, "depth_factor": 0.0, "depth_mode": 0, "added": 0.0});
    let roll =
        |stat, ups, low, high| json!({"stat": stat, "op": 1, "ups": ups, "low": low, "high": high});
    let gem = json!({"gem": {"tier": 8, "level": 5,
        "stats": [modifier(0, 190.0), modifier(7, 2.0)],
        "rolls": [roll(0, json!([0.5, -1.0, -1.0]), 140.0, 240.0),
            roll(7, json!([0.5, -1.0]), 1.5, 2.5)]}});
    let socketed = |class: i64| {
        let slot = u32::try_from(class << 16).unwrap();
        row(ContainerKind::Gems, slot, GEM, 1, Some(gem.clone()))
    };
    let mut rows: Vec<ItemRow> = CLASS_NUMBERS.iter().map(|(n, _)| socketed(*n)).collect();
    rows.push(row(ContainerKind::Currency, 0, CONVERTER, 2, None));
    rows.push(row(ContainerKind::Currency, 1, OTHER, 1, None));
    let (mut harness, tap, mut session, _) =
        at_forge(900_000_000_000_784, content, rows, None).await;
    let own = session.own_entity_id().unwrap();
    let entity = own_entity(&tap);
    let view = EntityView::parse(&entity).unwrap();
    let Some(Val::Int(class)) = view.component(0x14).unwrap().get(0, 2) else {
        panic!("no active class");
    };
    let tier_up = |booster: &str| {
        let mut event = upgrade_item(class << 16, upgrade, 0);
        event.params[1] = NetParam::Int(i64::from(ContainerKind::Gems.index()));
        event.params[4] = NetParam::Text(booster.as_bytes().to_vec().into());
        event
    };
    session.send_net_event(&tier_up(OTHER)).await.unwrap();
    tokio::time::sleep(5 * libretrvd::world::EQUIP_ANSWER_DELAY).await;
    let answered = tap.messages(Leg::World, Dir::ToClient).iter().any(|m| {
        m.type_id == wire::WorldNetEvent::TYPE_ID && server_event(m).1 == "ReceiveItemRPC"
    });
    assert!(
        !answered && own_updates(&tap, own, 0x2d8).is_empty(),
        "the other was answered"
    );
    session.send_net_event(&tier_up(CONVERTER)).await.unwrap();
    wait_for_record(&tap, "the tier-up's update", |_| {
        !own_updates(&tap, own, 0x2d8).is_empty()
    })
    .await;
    let messages = tap.messages(Leg::World, Dir::ToClient);
    let sent = messages
        .iter()
        .filter(|m| m.type_id == wire::WorldNetEvent::TYPE_ID);
    let finished = sent.filter(|m| server_event(m).1 == "ReceiveItemRPC");
    let results: Vec<NetParam> = finished.map(|m| server_event(m).2[3].clone()).collect();
    let mut result = libretrvd::world::net_event::encode_params(&[NetParam::Int(2)]);
    result.push(0);
    assert_eq!(results, [NetParam::text(result)], "the other was answered");

    // One converter, the gem a tier up of Crystal1 at the same level, its lists kept.
    let runs = own_updates(&tap, own, 0x2d8);
    assert_eq!(runs.len(), 1, "the other was answered");
    let update = UpdateView::parse(&runs[0]).unwrap();
    let wires: Vec<u64> = update.components().iter().map(|c| c.wire()).collect();
    assert_eq!(wires, [0x120, 0x2d8, 0x0e]);
    let currency = update.component(0x120).unwrap().patch(0, 0).unwrap();
    assert_eq!(currency.entries, [(0, left(1))]);
    let changes = patched_gem(&update, class);
    let field = |wire, field| {
        let (_, body) = changes.iter().find(|(at, _)| *at == wire).unwrap();
        libretrv_entity::ComponentView::parse_delta(wire, body)
            .unwrap()
            .field(field)
    };
    assert_eq!(field(0x2d2, 0), Some(Val::Int(9)));
    assert_eq!(field(0x2d2, 4), Some(Val::Int(5)));
    assert_eq!(field(0x62, 9), Some(Val::Int(item_rarity::CRYSTAL1)));
    assert_eq!(
        sent_rolls(&changes),
        [
            (0, 330.0, 280.0, 380.0, vec![0.5, -1.0, -1.0], 1, 330.0),
            (7, 3.5, 3.0, 4.0, vec![0.5, -1.0], 1, 3.5),
        ]
    );
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

/// Twelve Improve Stats on four highest-level empowered Stellar gems pay each Gem Forger tier in
/// reach at its count of stats at 100 %, and each Builder's Focus tier at its count of gems; both
/// counters show in the own 0x1F2.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn twelve_improve_stats_pay_each_gem_forger_tier_at_its_count() {
    use libretrv_content::tables::{
        BadgeGroup, BadgeTable, BadgeTier, Booster, Claim, Claims, GemStatRange, GemTier, GemTiers,
        Goal,
    };
    use libretrvd::world::net_event::Param;
    const FOCUS: &str = "item/gem/booster/augment2";

    let glim = Material {
        prefab: GLIM.into(),
        count: 1,
    };
    let offered = [(upgrade_type::ADD_GEM_STAT_BONUS, vec![glim])];
    let content = forge_content(upgrade_station::GEM_FORGE, &offered, BTreeMap::new());
    let mut items = content.items.items.clone();
    items.push(ItemDef {
        category: "Crafting".into(),
        stackable: true,
        booster: Some(Booster {
            augment: 0.5,
            ..Booster::default()
        }),
        ..ItemDef::new(FOCUS)
    });
    let ranges = [
        (0, 100.0, 200.0, 20.0),
        (7, 1.0, 2.0, 0.5),
        (22, 10.0, 20.0, 2.0),
    ];
    let range = |(stat, low, high, step)| GemStatRange {
        stat,
        op: 1,
        low,
        high,
        step,
    };
    let tier = GemTier {
        highest_level: 5,
        stat_count: 3,
        ranges: ranges.map(range).to_vec(),
        ..GemTier::default()
    };
    // The 103-475 groups, counters and targets (FACT), each tier's own claim a cubit.
    let badges = [
        ("singlegemstat_badge", 47, [1, 3, 6, 9, 18, 27]),
        ("allgemstats_badge", 48, [1, 2, 3, 5, 7, 9]),
    ];
    let groups = badges.map(|(id, metric, targets)| BadgeGroup {
        id: id.into(),
        tiers: (0..6)
            .map(|rank| BadgeTier {
                rank,
                rewards: vec![format!("{id}_{rank}")],
                class: "upgradegems".into(),
                goal: Goal::Metric {
                    metric,
                    target: targets[usize::try_from(rank).unwrap()],
                },
            })
            .collect(),
    });
    let rewards: Vec<(String, String)> = (groups.iter().flat_map(|g| &g.tiers))
        .map(|t| (t.rewards[0].clone(), format!("badge_{}", t.rewards[0])))
        .collect();
    let claim = |key: &String| {
        let mut object = libretrv_entity::ObjectBuilder::new("claimpoints").unwrap();
        object.set_in(0, 11, Val::Bool(true)).unwrap();
        let claim = Claim {
            kind: "claimpoints".into(),
            object: object.encode(),
            auto: true,
            points: 1,
            ..Claim::default()
        };
        (key.clone(), claim)
    };
    let claims = Claims::from_claims(rewards.iter().map(|(_, key)| claim(key)));
    let mut content = content
        .with_items(ItemCatalog::from_items(items))
        .with_gem_tiers(GemTiers {
            tiers: BTreeMap::from([(110, tier)]),
        });
    let none: [((String, i64), String); 0] = [];
    content.badges = BadgeTable::from_parts(groups.to_vec(), rewards, none);
    content.claims = claims;
    // In the bag four Stellar gems of the empowered tier 110 at its highest level, each of three
    // rolls of a fraction of 0.5 and a step; 20 Glim and 12 foci of +0.5.
    let modifier = |stat, amount| json!({"stat": stat, "op": 1, "amount": amount, "label": "", "flags": 3, "depth_factor": 0.0, "depth_mode": 0, "added": 0.0});
    let roll = |stat, low, high| json!({"stat": stat, "op": 1, "ups": [0.5, -1.0], "low": low, "high": high});
    let gem = json!({"gem": {"tier": 110, "level": 5, "rarity": item_rarity::STELLAR1,
        "stats": [modifier(0, 170.0), modifier(7, 2.0), modifier(22, 17.0)],
        "rolls": [roll(0, 120.0, 220.0), roll(7, 1.5, 2.5), roll(22, 12.0, 22.0)]}});
    let bag = |at: u32| row(ContainerKind::Adventure, at, GEM, 1, Some(gem.clone()));
    let mut rows: Vec<ItemRow> = (0..4).map(bag).collect();
    rows.push(row(ContainerKind::Currency, 0, GLIM, 20, None));
    rows.push(row(ContainerKind::Currency, 1, FOCUS, 12, None));
    let (mut harness, tap, mut session, forge) =
        at_forge(900_000_000_000_789, content, rows, None).await;
    let own = session.own_entity_id().unwrap();
    let completed = || -> Vec<Vec<Param>> {
        let messages = tap.messages(Leg::World, Dir::ToClient);
        let events = messages
            .iter()
            .filter(|m| m.type_id == wire::WorldNetEvent::TYPE_ID)
            .map(server_event);
        let badges = events.filter(|(_, name, _)| name == "OnCompletedBadge");
        badges.map(|(_, _, params)| params).collect()
    };
    let tier = |group: &str, rank| vec![Param::text(group), Param::Int(rank)];
    // The tiers paid by each upgrade: the stats at 100 % are 1 to 12, the gems 1 at every third.
    let mut paid = Vec::new();
    let before = own_updates(&tap, own, 0x196).len();
    for upgrade in 1..=12 {
        paid.extend(match upgrade {
            1 => vec![tier("singlegemstat_badge", 0)],
            3 => vec![tier("singlegemstat_badge", 1), tier("allgemstats_badge", 0)],
            6 => vec![tier("singlegemstat_badge", 2), tier("allgemstats_badge", 1)],
            9 => vec![tier("singlegemstat_badge", 3), tier("allgemstats_badge", 2)],
            _ => Vec::new(),
        });
        let (gem, stat) = ((upgrade - 1) / 3, (upgrade - 1) % 3);
        let mut event = upgrade_item(
            global_slot(ContainerKind::Adventure, gem).unwrap(),
            upgrade_type::ADD_GEM_STAT_BONUS,
            forge,
        );
        event.params[4] = NetParam::text(FOCUS);
        event.params[5] = NetParam::Int(i64::try_from(stat).unwrap());
        session.send_net_event(&event).await.unwrap();
        wait_for_record(&tap, "the upgrade and its tiers", |_| {
            own_updates(&tap, own, 0x196).len() >= before + upgrade
                && completed().len() >= paid.len()
        })
        .await;
        assert_eq!(completed(), paid, "upgrade {upgrade}");
    }
    // The counters, as the last 0x1F2 deltas told them.
    let told = |metric: u64| {
        let mut runs = own_updates(&tap, own, 0x1f2).into_iter().rev();
        runs.find_map(|run| {
            let update = UpdateView::parse(&run).unwrap();
            let patch = update.component(0x1f2)?.patch(0, 0)?;
            patch
                .entries
                .into_iter()
                .find_map(|(at, change)| match change {
                    Change::Update(value) | Change::Replace(value) if at == metric => Some(value),
                    _ => None,
                })
        })
    };
    wait_for_record(&tap, "12 stats and 4 gems", |_| {
        (told(47), told(48)) == (Some(Val::Int(12)), Some(Val::Int(4)))
    })
    .await;
    assert_eq!(completed(), paid, "no tier after the ninth upgrade");
    drop(session);
    harness.wait_for_sessions(0).await;
    harness.stop().await;
}

//! Collectables given once, mastery, dropped pieces and fish at the loot collector.

use super::*;

/// An unlocker used from the bag, a store product's unlocker and a claim each make their
/// collectables the account's own, with what they bring, once; kept after a rejoin.
#[test]
fn collectables_granted_once() {
    use crate::world::content::{
        Catalog, Claiming, Cost, PlayerBuilder, PurchaseRefusal, SYNTHETIC_MARK, StoreData,
    };
    use libretrv_content::tables::{
        Claim, Claims, Collectable, ItemCatalog, ItemDef, StoreItem, collection_type,
    };

    const MOUNT_ITEM: &str = "item/mount/zq_mount";
    const UNLOCKER: &str = "item/unlocker/zq_wings";
    // A product of wings, sold as its unlocker alone; a product of what every player owns
    // would give nothing.
    const STORE: &str = "
class_page: {credits: 500, cubits: 5000, order: reversed, src: made up}
boxes: []
products:
  - {home: UNLOCKS, id: ZQ_WINGS, grants: {12: collections/wings/zqsynthetic_1}, src: made up}
  - {tab: MORE, id: ZQ_WINGS_UNLOCKER, items: {item/unlocker/zq_wings: 1}, credits: 9, src: made up}
collectables: {tab: STYLE, tables: {}, observed: {}}
new: []
";
    let made = |dir: &str| format!("collections/{dir}/{SYNTHETIC_MARK}_2");
    let (mount, wings) = (
        made("mount"),
        format!("collections/wings/{SYNTHETIC_MARK}_1"),
    );
    let costume = format!("{SYNTHETIC_MARK}_knight_costume");
    let blade = format!("{SYNTHETIC_MARK}_blade.blueprint");
    let item = |path: &str| ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let mount_item = ItemDef {
        unlocks: vec![Collectable {
            kind: collection_type::MOUNT,
            key: mount.clone(),
        }],
        ..item(MOUNT_ITEM)
    };
    let unlocker = ItemDef {
        store_item: Some(StoreItem::Unlocker {
            category: "UNLOCKS".into(),
            product: "ZQ_WINGS".into(),
        }),
        ..item(UNLOCKER)
    };
    let gift = Claim {
        collectables: vec![
            Collectable {
                kind: collection_type::SKIN,
                key: costume.clone(),
            },
            Collectable {
                kind: collection_type::CART,
                key: made("magrider"),
            },
        ],
        ..Claim::default()
    };
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let mut content = content.with_items(ItemCatalog::from_items(vec![mount_item, unlocker]));
    content.claims = Claims::from_claims([("zq_gift".to_owned(), gift)]);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let data = StoreData::parse(STORE).unwrap();
    let content = Arc::clone(f.host.registry().content());
    let catalog = Catalog::load(classes, &data, &content, &PlayerBuilder::synthetic()).unwrap();
    assert!(
        catalog.product("ZQ_WINGS_UNLOCKER").is_some(),
        "its unlocker has a use"
    );
    f.host.set_catalog(Arc::new(catalog.clone()));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let stack = [
        libretrv_world::ItemStack::new(MOUNT_ITEM, 2),
        libretrv_world::ItemStack::new(UNLOCKER, 2),
    ];
    f.host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
        .unwrap();
    let held = |f: &Fixture, prefab: &str| {
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        let found = inventory
            .items()
            .find(|(.., slot)| slot.item.prefab == prefab);
        found.map(|(.., slot)| (slot.item.id.0 as i64, slot.count))
    };
    let owns =
        |f: &Fixture, kind, key: &str| f.host.members[&SessionId(1)].collected.holds(kind, key);
    drain(&mut to_alice);

    // The mount's item: used up for the mount, OnConsumed, the slot, then 0x1BC in one frame.
    let (id, _) = held(&f, MOUNT_ITEM).unwrap();
    f.host.consume_item(&mut f.store, SessionId(1), id);
    let own = drain_frames(&mut to_alice);
    assert_eq!(names(&own[0]), ["ReceiveItemRPC"]);
    let updates = own.iter().flatten();
    let updates = updates.filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
    let wires: Vec<u64> = updates.flat_map(update_components).map(|c| c.0).collect();
    assert!(
        wires.contains(&0x196) && wires.contains(&0x1bc),
        "{wires:?}"
    );
    assert!(owns(&f, collection_type::MOUNT, &mount));
    assert_eq!(held(&f, MOUNT_ITEM).map(|(_, n)| n), Some(1));
    // The second stays, and nothing answers.
    f.host.consume_item(&mut f.store, SessionId(1), id);
    assert!(drain(&mut to_alice).is_empty());
    assert_eq!(held(&f, MOUNT_ITEM).map(|(_, n)| n), Some(1));

    // The unlocker gives its product's wings once; the second is refused, the item kept.
    let (id, _) = held(&f, UNLOCKER).unwrap();
    assert!(
        f.host
            .grant_from_item(&mut f.store, SessionId(1), id, None)
            .is_some()
    );
    assert!(owns(&f, collection_type::WINGS, &wings));
    assert!(
        f.host
            .grant_from_item(&mut f.store, SessionId(1), id, None)
            .is_none()
    );
    assert_eq!(held(&f, UNLOCKER).map(|(_, n)| n), Some(1));
    let product = catalog.product("ZQ_WINGS").unwrap();
    let refused = f
        .host
        .grant_product(&mut f.store, alice, product, Cost::Claim);
    assert_eq!(refused.err(), Some(PurchaseRefusal::AlreadyOwn));

    // A claim of a costume pays it and the style it brings, and a magrider.
    let claimed = catalog.claimed(
        &f.host.registry().content().claims,
        &["zq_gift".into()],
        Claiming::Items,
    );
    f.host
        .grant_product(&mut f.store, alice, &claimed, Cost::Claim)
        .unwrap();
    assert!(owns(&f, collection_type::SKIN, &costume));
    assert!(owns(&f, collection_type::EQUIPMENT_APPEARANCE, &blade));
    assert!(owns(&f, collection_type::CART, &made("magrider")));

    // All of it is the account's after a rejoin.
    f.host.leave(&mut f.store, SessionId(1));
    let _ = f.join(1, alice, 41);
    let kept = [
        (collection_type::MOUNT, &mount),
        (collection_type::WINGS, &wings),
        (collection_type::EQUIPMENT_APPEARANCE, &blade),
    ];
    assert!(kept.iter().all(|(kind, key)| owns(&f, *kind, key)));
}

/// A mount used from the bag and a Helmet style the Loot Collector takes pay the files' mastery,
/// each told with its source on 0x1C4; the mount an admin grants pays none.
#[test]
fn earned_collectables_pay_mastery_admins_none() {
    use crate::world::content::{PlayerBuilder, SYNTHETIC_MARK, Style};
    use libretrv_content::tables::{Appearance, Collectable, ItemCatalog, ItemDef, MasteryTable};
    use libretrv_content::tables::{Material, Multipliers, Station, UpgradeStation, YieldRule};
    use libretrv_content::tables::{appearance_type, collection_type, item_type, upgrade_station};
    use libretrv_world::inventory::global_slot;

    const MOUNT_ITEM: &str = "item/mount/zq_mount";
    const HAT: &str = "item/equipment/zq_helm";
    let mount = format!("collections/mount/{SYNTHETIC_MARK}_2");
    let helm = format!("{SYNTHETIC_MARK}_helm.blueprint");
    let collector = Station {
        profession: -1,
        upgrades: Some(UpgradeStation {
            kind: upgrade_station::DECONSTRUCTOR,
            offers: Vec::new(),
        }),
        ..Station::default()
    };
    let mut content = crafting_content(collector, Vec::new());
    let mount_item = ItemDef {
        unlocks: vec![Collectable {
            kind: collection_type::MOUNT,
            key: mount.clone(),
        }],
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(MOUNT_ITEM)
    };
    let hat = ItemDef {
        item_type: item_type::HAT,
        blueprint: Some(helm.clone()),
        tags: vec![libretrv_world::deconstruct::UNLOCKED_TAG.into()],
        category: "Items".into(),
        ..ItemDef::new(HAT)
    };
    let items = content.items.items.iter().cloned().chain([mount_item, hat]);
    let items = ItemCatalog::from_items(items.collect());
    content = content.with_items(items);
    let rule = YieldRule {
        fixed: vec![Material {
            prefab: ZQ_ORE.into(),
            count: 1,
        }],
        ..YieldRule::default()
    };
    let kind = upgrade_station::DECONSTRUCTOR;
    content.deconstruct = (content.deconstruct).with_table(item_type::HAT, kind, "hat", vec![rule]);
    // The sources EquipmentAppearanceHelmet's and Mount's points (the 103-457 track), the
    // mount in a * 2 group.
    content.mastery = MasteryTable {
        deltas: vec![0, 0, 1_000],
        level_rewards: vec![Vec::new(); 3],
        points: BTreeMap::from([(1, 10), (3, 50)]),
        ..MasteryTable::default()
    };
    content.multipliers = Multipliers::from_rows([(collection_type::MOUNT, mount.as_str(), 2.0)]);
    let wanted = [
        mastery_grant(&content.mastery, (3, 2), collection_type::MOUNT, &mount),
        mastery_grant(
            &content.mastery,
            (1, 1),
            collection_type::EQUIPMENT_APPEARANCE,
            &helm,
        ),
    ];
    let style = Style {
        appearance: Appearance {
            blueprint: helm,
            name_key: String::new(),
            description_key: String::new(),
            appearance_type: appearance_type::HELMET,
            tags: Vec::new(),
            prefab: String::new(),
        },
        item_type: item_type::HAT,
        group: String::new(),
    };
    let players = PlayerBuilder::synthetic();
    let looks = players.looks().clone().with_style(style);
    let entry = Arc::new(HubEntry::synthetic_with(players.with_looks(looks), None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content));
    let (station, mut to_alice, mut to_bob) = at_station(&mut f, 1);
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let stack = [
        libretrv_world::ItemStack::new(MOUNT_ITEM, 1),
        libretrv_world::ItemStack::new(HAT, 1),
    ];
    f.host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
        .unwrap();
    let held = |f: &Fixture, prefab: &str| {
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        let mut items = inventory.items();
        let (kind, at, slot) = items.find(|(.., slot)| slot.item.prefab == prefab).unwrap();
        (slot.item.id.0 as i64, global_slot(kind, at).unwrap())
    };
    let granted = |messages: Vec<RawMessage>| mastery_granted(&messages);
    drain(&mut to_alice);

    let (mount_item, _) = held(&f, MOUNT_ITEM);
    f.host.consume_item(&mut f.store, SessionId(1), mount_item);
    assert_eq!(granted(drain(&mut to_alice)), wanted[..1]);

    f.host
        .change_collections(
            &mut f.store,
            Actor::server(),
            bob,
            &[(2, mount.clone())],
            true,
        )
        .unwrap();
    assert!(f.host.members[&SessionId(2)].collected.holds(2, &mount));
    assert!(
        granted(drain(&mut to_bob)).is_empty(),
        "an admin's grant pays none"
    );

    let (_, slot) = held(&f, HAT);
    let request = Deconstruct {
        operation: Operation::Collect,
        items: vec![(slot, 1)],
        station: station as i64,
    };
    f.host
        .deconstruct(&mut f.store, SessionId(1), &request)
        .unwrap();
    assert_eq!(granted(drain(&mut to_alice)), wanted[1..]);
}

/// A dropped piece is its look all the way (otherwise the pick-up line, the bag and the
/// Collections each name another item).
#[test]
fn dropped_piece_shows_its_look_everywhere() {
    use crate::world::content::{PlayerBuilder, Style};
    use libretrv_content::tables::upgrade_station::DECONSTRUCTOR;
    use libretrv_content::tables::{Appearance, Equip, Gear, ItemCatalog, ItemDef, Material};
    use libretrv_content::tables::{Station, UpgradeStation, YieldRule, appearance_type};
    use libretrv_content::tables::{collection_type, item_rarity, item_type, slot_type};
    use libretrv_entity::{Change, ComponentView, EmbeddedEntity, EntityView, UpdateView, Val};
    use libretrv_world::drops::LookFrom;
    use libretrv_world::inventory::{ContainerKind, global_slot};

    const PIECE: &str = "equipment/zq_loot_hat";
    let collector = Station {
        profession: -1,
        upgrades: Some(UpgradeStation {
            kind: DECONSTRUCTOR,
            offers: Vec::new(),
        }),
        ..Station::default()
    };
    let mut content = crafting_content(collector, Vec::new());
    // A loot prefab of the hat type with its own name and model, and a style of the Legendary
    // group the pieces it carries wear.
    let hat = ItemDef {
        category: "Equipment".into(),
        name_key: "$prefabs_loot_zq_hat_name".into(),
        blueprint: Some("zq_prefab.blueprint".into()),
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
            bound: true,
        }),
        ..ItemDef::new(PIECE)
    };
    let appearance = |blueprint: &str, name: &str| Appearance {
        blueprint: blueprint.into(),
        name_key: name.into(),
        description_key: String::new(),
        appearance_type: appearance_type::HAT,
        tags: Vec::new(),
        prefab: String::new(),
    };
    let look = appearance("zq_look.blueprint", "$zq_look_name");
    let items = content.items.items.iter().cloned().chain([hat]).collect();
    content = content.with_items(ItemCatalog::from_items(items));
    let legendary = [("Legendary".to_owned(), vec![look.clone()])].into();
    content.style_groups = [(item_type::HAT, legendary)].into();
    let rule = YieldRule {
        fixed: vec![Material {
            prefab: ZQ_ORE.into(),
            count: 1,
        }],
        ..YieldRule::default()
    };
    content.deconstruct =
        (content.deconstruct).with_table(item_type::HAT, DECONSTRUCTOR, "hat", vec![rule]);
    let content = Arc::new(content);
    // Both models are styles players may own.
    let style = |appearance| Style {
        appearance,
        item_type: item_type::HAT,
        group: String::new(),
    };
    let players = PlayerBuilder::synthetic();
    let looks = players.looks().clone().with_style(style(look.clone()));
    let looks = looks.with_style(style(appearance("zq_prefab.blueprint", "")));
    let entry = Arc::new(HubEntry::synthetic_with(players.with_looks(looks), None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::clone(&content));
    let (station, mut to_alice, _) = at_station(&mut f, 1);

    // What a whole item shows: its path, model and name.
    let shows = |item: &EmbeddedEntity| {
        let body = |wire| {
            &item
                .components
                .iter()
                .find(|(at, _)| *at == wire)
                .unwrap()
                .1
        };
        let core = libretrv_content::binfab::parse_sections(body(0x00));
        let path = core.sections[0]
            .get(0)
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        let text = |wire, field| match ComponentView::parse(wire, body(wire))
            .unwrap()
            .get(0, field)
        {
            Some(Val::Str(text)) => text,
            other => panic!("{wire:#x} f{field}: {other:?}"),
        };
        (path.unwrap(), text(0x4a, 0), text(0x62, 1))
    };
    let looked = (String::new(), look.blueprint.clone(), look.name_key.clone());

    // The roll: a Legendary hat drawn outside any biome, in its rarity's style.
    let def = content.items.get(PIECE).unwrap();
    let from = LookFrom::Fell {
        drawn: item_rarity::LEGENDARY,
        biome: None,
    };
    let piece = libretrv_world::drops::piece(&content, def, (item_rarity::LEGENDARY, 0), from, 1);
    let piece = piece.unwrap();
    assert_eq!(piece.data.look(), Some(&look));
    // It falls at Alice's feet and waits: its cube carries it whole.
    let at = [f.spawn[0] + 40.0, f.spawn[1], f.spawn[2]];
    let drop = libretrv_world::LootDrop {
        owner: SessionId(1),
        at: libretrv_world::Position::new(at[0], at[1], at[2]),
        items: vec![piece],
    };
    let now = Instant::now();
    let dropped = f.host.registry.drop_loot(f.hub, drop, now).unwrap();
    f.host.route(dropped.events, None);
    let told = drain(&mut to_alice);
    let spawn = told
        .iter()
        .find(|m| m.type_id == wire::WorldSpawnEntity::TYPE_ID)
        .unwrap();
    let cube =
        EntityView::parse_lenient(spawn.field(1).unwrap().value.as_bytes().unwrap()).unwrap();
    let Some(Val::Entity(inside)) = cube.component(0x00).unwrap().get(1, 6) else {
        panic!("not a cube of a whole item");
    };
    assert_eq!(shows(&inside), looked, "the cube");

    // Looted, it lands in the bag whole, and the line a moment later names the look.
    let later = now + Data::builtin().tuning().loot.pickup_after + Duration::from_millis(10);
    assert_eq!(f.host.loot(SessionId(1), 0, later), 1);
    let bag = protocol::container_wire(ContainerKind::Adventure);
    let slots = drain(&mut to_alice).into_iter().filter_map(|m| {
        let run = m.field(1)?.value.as_bytes()?.to_vec();
        let update = UpdateView::parse(&run).ok()?;
        Some(update.component(bag)?.patch(0, 0)?.entries)
    });
    let held = slots.flatten().find_map(|(_, change)| match change {
        Change::Update(Val::Obj(slot)) => match slot.get(0, 0) {
            Some(Val::Entity(item)) => Some(item.clone()),
            _ => None,
        },
        _ => None,
    });
    assert_eq!(
        shows(&held.expect("no whole item in the bag")),
        looked,
        "the bag"
    );
    let noticed = later + Data::builtin().tuning().loot.notice_every + Duration::from_millis(10);
    f.host.think(&mut f.store, noticed);
    let line = protocol::queued_text(41, &[(look.name_key.clone(), 1, false)]);
    assert!(
        drain(&mut to_alice).contains(&line),
        "no line naming the look"
    );

    // At the Loot Collector it gives the look's style.
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    let (kind, at, _) = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == PIECE)
        .unwrap();
    let request = Deconstruct {
        operation: Operation::Collect,
        items: vec![(global_slot(kind, at).unwrap(), 1)],
        station: station as i64,
    };
    f.host
        .deconstruct(&mut f.store, SessionId(1), &request)
        .unwrap();
    let collected = &f.host.members[&SessionId(1)].collected;
    let owns = |key| collected.holds(collection_type::EQUIPMENT_APPEARANCE, key);
    assert!(owns("zq_look.blueprint") && !owns("zq_prefab.blueprint"));
}

/// A fish at the Loot Collector pays its `_ver1` rule (and a trophy's warp seeds) and joins the
/// Fish collection, 0x1BC field 13. It pays the Fish source's mastery the first time its species
/// comes. An admin's fish is a fresh one, and the radiant shardine pays its Radiant Shard.
#[test]
fn loot_collector_fish_pays_mastery() {
    use crate::world::content::PlayerBuilder;
    use libretrv_content::tables::{Fish, ItemCatalog, ItemDef, MasteryTable, Material};
    use libretrv_content::tables::{Station, UpgradeStation, YieldRule};
    use libretrv_content::tables::{collection_type, item_type, upgrade_station};
    use libretrv_entity::{ComponentView, Val};
    use libretrv_world::inventory::{FishData, ItemData, global_slot};

    const COMMON: &str = "item/fish/water/common_01";
    const UNCOMMON: &str = "item/fish/water/uncommon_bottle";
    // Its rules pay Radiant Shards.
    const SHARDINE: &str = "item/fish/water/uncommon_radiantshardine";
    const PASTE: &str = "item/crafting/fish_paste_common";
    const PASTE_UNCOMMON: &str = "item/crafting/fish_paste_uncommon";
    const SEEDS: &str = "item/crafting/warpseed";
    const SHARD: &str = "item/crafting/radiantshard";
    let collector = Station {
        profession: -1,
        upgrades: Some(UpgradeStation {
            kind: upgrade_station::DECONSTRUCTOR,
            offers: Vec::new(),
        }),
        ..Station::default()
    };
    let mut content = crafting_content(collector, Vec::new());
    let fish = |path: &str, rarity, tag: &str| ItemDef {
        category: "Items".into(),
        item_type: item_type::FISH,
        rarity,
        tags: vec![tag.into()],
        components: vec![0x26e],
        stackable: true,
        ..ItemDef::new(path)
    };
    let material = |path: &str| ItemDef {
        category: "Crafting".into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let defs = [
        fish(COMMON, 0, "common_01"),
        fish(UNCOMMON, 1, "uncommonfish"),
        fish(SHARDINE, 1, "radiantfish"),
        material(PASTE),
        material(PASTE_UNCOMMON),
        material(SEEDS),
        material(SHARD),
    ];
    let items: Vec<ItemDef> = content.items.items.iter().cloned().chain(defs).collect();
    content = content.with_items(ItemCatalog::from_items(items));
    // The 103-457 `deconstruct_fish` rules these fish meet, and two they must not: the
    // rarity's own empty rule, the "Fermented" one and a basic trophy's.
    let rule = |tag: &str, prefab: &str, count| YieldRule {
        tags: vec![tag.into()],
        fixed: vec![Material {
            prefab: prefab.into(),
            count,
        }],
        ..YieldRule::default()
    };
    let rules = vec![
        rule("Common", "", 0),
        rule("common_01_ver0", SEEDS, 3),
        rule("common_01_ver1", PASTE, 3),
        rule("uncommonfish_ver1", PASTE_UNCOMMON, 2),
        rule("radiantfish_ver1", SHARD, 1),
        rule("Common_Basic", SEEDS, 75),
        rule("Uncommon_Gold", SEEDS, 600),
    ];
    let kind = upgrade_station::DECONSTRUCTOR;
    content.deconstruct = (content.deconstruct).with_table(item_type::FISH, kind, "fish", rules);
    content.mastery = MasteryTable {
        deltas: vec![0, 0, 1_000],
        level_rewards: vec![Vec::new(); 3],
        points: BTreeMap::from([(18, 25)]),
        ..MasteryTable::default()
    };
    let common = Fish {
        rarity: 0,
        tags: vec!["common_01".into()],
        ..Fish::default()
    };
    content.fishing.fish.insert(COMMON.into(), common);
    content.fishing.weights.insert(0, [1.0, 20.0]);
    let fished = [COMMON, UNCOMMON, SHARDINE].map(String::from).to_vec();
    let players = PlayerBuilder::synthetic().with_owned_only(collection_type::FISH, fished);
    let entry = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content));
    let (station, mut to_alice, _) = at_station(&mut f, 1);
    let alice = f.account("Alice");
    let caught = |weight, size| {
        ItemData::Fish(FishData {
            weight,
            size,
            version: 1,
        })
    };
    let stacks = [
        libretrv_world::ItemStack::new(COMMON, 1),
        libretrv_world::ItemStack::new(COMMON, 1).with_data(caught(640, 0)),
        libretrv_world::ItemStack::new(UNCOMMON, 1).with_data(caught(3_000, 3)),
        libretrv_world::ItemStack::new(SHARDINE, 1).with_data(caught(900, 0)),
    ];
    f.host
        .grant_items(
            &mut f.store,
            Actor::server(),
            "test",
            alice,
            &stacks,
            "test",
        )
        .unwrap();
    let inventory = |f: &Fixture| f.host.registry.inventory(SessionId(1)).unwrap().clone();
    let held: Vec<ItemData> = (inventory(&f).items())
        .filter(|(.., slot)| slot.item.prefab == COMMON)
        .map(|(.., slot)| slot.item.data.clone())
        .collect();
    assert_eq!(
        held,
        [caught(1_050, 0), caught(640, 0)],
        "the admin's fish fresh, at its band's middle; two stacks"
    );
    // A craft takes fish across their single stacks.
    let items = f.host.registry.content().items.clone();
    let mut tried = inventory(&f);
    tried.take_prefab(COMMON, 2, &items).unwrap();
    assert_eq!(tried.count_of(COMMON), 0);
    drain(&mut to_alice);

    let fish_listed = |messages: &[RawMessage]| -> Option<Vec<Val>> {
        let updates = messages.iter();
        let updates = updates.filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
        let mut collections = updates.flat_map(update_components);
        let (_, body) = collections.rfind(|(wire, _)| *wire == 0x1bc)?;
        let Some(Val::Obj(fish)) = ComponentView::parse(0x1bc, &body).unwrap().get(0, 13) else {
            panic!("field 13 is an object");
        };
        let Some(Val::List(keys)) = fish.get(0, 0) else {
            panic!("its field 0 is a list");
        };
        Some(keys.clone())
    };
    let mut collect = |f: &mut Fixture, prefab: &str| {
        let slot = (f.host.registry.inventory(SessionId(1)).unwrap().items())
            .find(|(.., slot)| slot.item.prefab == prefab)
            .map(|(kind, at, _)| global_slot(kind, at).unwrap())
            .unwrap();
        let request = Deconstruct {
            operation: Operation::Collect,
            items: vec![(slot, 1)],
            station: station as i64,
        };
        f.host
            .deconstruct(&mut f.store, SessionId(1), &request)
            .unwrap();
        drain(&mut to_alice)
    };
    let mastery = f.host.registry.content().mastery.clone();
    let paid = |prefab| {
        vec![mastery_grant(
            &mastery,
            (18, 1),
            collection_type::FISH,
            prefab,
        )]
    };

    let own = collect(&mut f, COMMON);
    assert_eq!(inventory(&f).count_of(PASTE), 3, "common_01_ver1");
    assert_eq!(inventory(&f).count_of(SEEDS), 0, "not ver0, not a trophy");
    assert_eq!(fish_listed(&own), Some(vec![Val::Str(COMMON.into())]));
    assert_eq!(mastery_granted(&own), paid(COMMON));
    let stored = f.host.stored_collected(&mut f.store, alice);
    assert!(stored.holds(collection_type::FISH, COMMON));

    let own = collect(&mut f, COMMON);
    assert_eq!(inventory(&f).count_of(PASTE), 6, "it yields again");
    assert_eq!(fish_listed(&own), None, "the species was held");
    assert!(mastery_granted(&own).is_empty());

    let own = collect(&mut f, UNCOMMON);
    assert_eq!(inventory(&f).count_of(PASTE_UNCOMMON), 2);
    assert_eq!(inventory(&f).count_of(SEEDS), 600, "Uncommon_Gold");
    assert_eq!(mastery_granted(&own), paid(UNCOMMON));

    let own = collect(&mut f, SHARDINE);
    assert_eq!(inventory(&f).count_of(SHARDINE), 0);
    assert_eq!(inventory(&f).count_of(SHARD), 1, "radiantfish_ver1");
    assert_eq!(mastery_granted(&own), paid(SHARDINE));
}

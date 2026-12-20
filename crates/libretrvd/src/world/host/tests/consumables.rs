//! The double experience potion, lures and pureforged items.

use super::*;

/// The install's Double Experience Potion doubles a kill's experience for an hour.
#[test]
fn double_xp_potion_lasts_hour() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use crate::world::shop::Bought;
    use libretrv_content::tables::{ItemCatalog, Prefab, Prefabs, item_def};
    use libretrv_store::Currency;

    const POTION: &str = "item/consumable/xp_double";
    const BOOST: &str = "effects/effect_xp_boost";
    const PACK: &[u8] = b"TROVE_EXPERIENCE_POTION_5";
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let root = std::path::PathBuf::from(root);
    if !root.join("manifest.txt").is_file() {
        eprintln!("no TRV install at {}: skipped", root.display());
        return;
    }
    let install = libretrv_content::Install::open(&root).expect("the install opens");
    let read = |path: &str| install.read(&format!("prefabs/{path}.binfab")).unwrap();
    let potion = item_def(POTION, &read(POTION)).unwrap();
    let boost = Prefab::read(BOOST, &read(BOOST)).unwrap();
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([boost]));
    let content = content.with_items(ItemCatalog::from_items(vec![potion]));
    let content = Arc::new(content.with_prefabs(prefabs));
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, content);
    let classes = class_page();
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let granted = f
        .store
        .wallets()
        .grant(admin, alice, Currency::Credits, 1500);
    granted.unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    let buy = |f: &mut Fixture| {
        let at = Instant::now();
        f.host.buy(&mut f.store, SessionId(1), (PACK, b"TWC"), at)
    };
    let bought = buy(&mut f).unwrap().1;
    assert!(
        matches!(bought, Bought::Paid { paid: 750, .. }),
        "{bought:?}"
    );
    // The experience of a kill of a fae beside her.
    let kill = |f: &mut Fixture, to: &mut OutboxReader| -> i64 {
        let mob = fae_beside(f, alice);
        f.moved(1, [mob[0] - 1.0, mob[1], mob[2]]);
        drain(to);
        for _ in 0..10 {
            let (strike, now) = (Strike::Ability, Instant::now());
            f.host.strike(&mut f.store, SessionId(1), strike, None, now);
            for message in drain(to) {
                let Ok(event) = wire::WorldNetEvent::from_raw(&message) else {
                    continue;
                };
                let params = net_event::parse_params(&event.params.bytes).unwrap();
                if let ("GrantExperience", [Param::Int(amount)]) =
                    (event.event_name.as_str(), &params[..])
                {
                    return *amount;
                }
            }
        }
        panic!("no kill within ten abilities");
    };
    let plain = kill(&mut f, &mut to_alice);

    let held = |f: &Fixture| {
        f.host
            .registry
            .inventory(SessionId(1))
            .unwrap()
            .count_of(POTION)
    };
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    let potion = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == POTION);
    let item = potion.unwrap().2.item.id.0 as i64;
    assert_eq!(held(&f), 5);
    drain(&mut to_alice);
    let used_at = Instant::now();
    f.host.use_box(&mut f.store, SessionId(1), item, 7);
    let own = drain(&mut to_alice);
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    assert_eq!(
        names(&own)[..3],
        ["ReceiveItemRPC", &update, "CooldownComplete"]
    );
    let reply = wire::WorldNetEvent::from_raw(&own[0]).unwrap();
    let params = net_event::parse_params(&reply.params.bytes).unwrap();
    let consumed = [
        Param::Int64(item),
        Param::text("OnConsumed"),
        Param::Int(398),
    ];
    assert_eq!(params[..3], consumed);
    assert_eq!(held(&f), 4);
    let (added, _) = f1_changes(&own, 41);
    let [(effect, path, ..)] = added.as_slice() else {
        panic!("{} effects added", added.len());
    };
    assert_eq!(path, BOOST);
    assert_eq!(kill(&mut f, &mut to_alice), plain * 2);

    // The refusal's reason, its answer's f3 (`shop::refusal`).
    let refused = buy(&mut f).unwrap_err();
    assert_eq!(refused as i64, 12, "{refused:?}");
    assert_eq!(held(&f), 4);

    let hour = Duration::from_secs(3600);
    drain(&mut to_alice);
    f.host
        .think(&mut f.store, used_at + hour - Duration::from_secs(1));
    assert!(f1_changes(&drain(&mut to_alice), 41).1.is_empty());
    f.host
        .think(&mut f.store, used_at + hour + Duration::from_secs(1));
    assert_eq!(f1_changes(&drain(&mut to_alice), 41).1, [*effect]);
}

/// A Lure used from the bag puts its bait on, with all its uses. A second replaces it once
/// its client's question is answered Yes (a No cancels it). The bait stays through a world
/// change of the same login. Every player owns the Basic Fishing Pole, which stands on the
/// bar's slot 27. The store's MORE tab sells the Lure.
#[test]
fn lure_applies_bait() {
    use crate::world::content::{
        COLLECTION_KINDS, Catalog, Equippable, PlayerBuilder, PlayerProfile, SYNTHETIC_MARK,
        StoreData,
    };
    use libretrv_content::tables::{
        BAIT_COMPONENT, Bait, Effect, EffectBase, EffectDetail, ItemCatalog, ItemDef, Prefab,
        Prefabs, Unlocks,
    };
    use libretrv_entity::{ComponentView, Val};

    const LURE: &str = "item/fishing/lure";
    const BAIT: &str = "effects/fishingbait/bait_default";
    const POLE: &str = "collections/fishing/basic_pole";
    const LOGIN: Duration = Duration::from_secs(1_800_000_000);
    // The install's Lure and its bait (103-457): 7,200 s and 100 uses.
    let lure = ItemDef {
        category: "Items".into(),
        stackable: true,
        spawns: vec![BAIT.into()],
        replaces: vec!["fishingbait".into()],
        ..ItemDef::new(LURE)
    };
    let base = EffectBase {
        world_check: true,
        duration: 7_200.0,
        player_factor: 1.0,
        unique: false,
        immunity: Vec::new(),
        removable: false,
        factor: 1.0,
    };
    let bait = Prefab {
        path: BAIT.into(),
        kind: 0x36,
        components: vec![BAIT_COMPONENT, 0xD4],
        tags: vec!["fishingbait".into()],
        effect: Some(Effect {
            component: BAIT_COMPONENT,
            base,
            detail: EffectDetail::Other,
        }),
        ..Prefab::default()
    };
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([bait]));
    let items: Vec<ItemDef> = content.items.items.iter().cloned().chain([lure]).collect();
    let mut content = content
        .with_items(ItemCatalog::from_items(items))
        .with_prefabs(prefabs);
    let keys = Bait {
        seconds: 7_200.0,
        uses: 100,
        rarity: 0,
        trophy: 0,
        speed: 3,
    };
    content.fishing.baits.insert(BAIT.into(), keys);
    // The synthetic collectables, the Basic Fishing Pole among the poles.
    let collections = COLLECTION_KINDS.iter().map(|kind| {
        let pole = (kind.kind == 11).then(|| POLE.to_owned());
        let paths = (1..=2).map(|n| format!("{}/{SYNTHETIC_MARK}_{n}", kind.dir));
        let slot_type = Some(kind.slot_type);
        paths
            .chain(pole)
            .map(|path| Equippable { path, slot_type })
            .collect()
    });
    let players = PlayerBuilder::synthetic()
        .with_collections(collections.collect())
        .with_unlocks(&Unlocks::default());
    let new = PlayerProfile::new("Zq", 0, [0.0; 3]);
    let body = players.collections_body(&new).unwrap();
    let Some(Val::Obj(poles)) = ComponentView::parse(0x1bc, &body).unwrap().get(0, 12) else {
        panic!("0x1BC field 12 is an object");
    };
    assert_eq!(
        poles.get(0, 0),
        Some(&Val::List(vec![Val::Str(POLE.into())]))
    );
    let entry = Arc::new(HubEntry::synthetic_with(players.clone(), None).unwrap());
    let mut f = Fixture::start_with_content(None, entry, None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let content = f.host.registry().content();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    let alice = f.account("Alice");
    // A join of the login that began at `started`, as a client's carries it.
    let join = |f: &mut Fixture, started: Duration| {
        let (outbox, reader) = outbox();
        let join = Join {
            world: f.hub,
            session: SessionId(1),
            account: alice,
            entity: EntityId(41),
            outbox,
            map: None,
            seat: Seat::Client,
            embedded: (1..=f.host.entry.embedded_entities() as u64)
                .map(|n| 41_000 + n)
                .collect(),
            shown_name: None,
            clock: None,
            started: Some(std::time::SystemTime::UNIX_EPOCH + started),
        };
        let direct = f.host.join(&mut f.store, join).unwrap();
        f.host.client_loaded(&mut f.store, SessionId(1));
        (reader, direct)
    };
    let (mut to_alice, _) = join(&mut f, LOGIN);
    assert_eq!(f.host.bar_slot_type(SessionId(1), POLE), Some(27));

    let stack = [libretrv_world::ItemStack::new(LURE, 2)];
    let granted = f
        .host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test");
    granted.unwrap();
    let held = |f: &Fixture| {
        f.host
            .registry
            .inventory(SessionId(1))
            .unwrap()
            .count_of(LURE)
    };
    let lure_id = |f: &Fixture| {
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        let lure = inventory
            .items()
            .find(|(.., slot)| slot.item.prefab == LURE);
        lure.unwrap().2.item.id.0 as i64
    };
    let uses_left = |f: &Fixture| {
        let bait = f.host.registry.held_bait(SessionId(1), Instant::now());
        bait.map(|bait| (bait.effect, bait.uses_left))
    };
    drain(&mut to_alice);
    let item = lure_id(&f);
    f.host.use_box(&mut f.store, SessionId(1), item, 7);
    let own = drain(&mut to_alice);
    assert_eq!(held(&f), 1);
    let (added, removed) = f1_changes(&own, 41);
    let [(first, path, ..)] = added.as_slice() else {
        panic!("{} effects added", added.len());
    };
    assert_eq!((path.as_str(), removed.len()), (BAIT, 0));
    assert_eq!(uses_left(&f), Some((BAIT.into(), 100)));

    // A second waits for the question its 0x31C makes the client ask: a No cancels it, a Yes
    // uses it.
    let item = lure_id(&f);
    f.host.use_box(&mut f.store, SessionId(1), item, 8);
    assert!(drain(&mut to_alice).is_empty(), "the use waits");
    f.host.answer_use(&mut f.store, SessionId(1), item, false);
    assert_eq!(drain(&mut to_alice), [protocol::cancel_interaction(41, 8)]);
    assert_eq!(held(&f), 1);
    f.host.answer_use(&mut f.store, SessionId(1), item, true);
    assert!(drain(&mut to_alice).is_empty(), "no use waits");
    f.host.use_box(&mut f.store, SessionId(1), item, 9);
    f.host.answer_use(&mut f.store, SessionId(1), item, true);
    let own = drain(&mut to_alice);
    assert_eq!(held(&f), 0);
    let (added, removed) = f1_changes(&own, 41);
    assert_eq!(
        (added.len(), removed),
        (1, vec![*first]),
        "replaced, not stacked"
    );
    assert_eq!(uses_left(&f), Some((BAIT.into(), 100)));

    // A world change keeps it; a new login does not.
    f.host.leave(&mut f.store, SessionId(1));
    let (_, direct) = join(&mut f, LOGIN);
    let (added, _) = f1_changes(&direct, 41);
    assert!(added.iter().any(|(_, path, ..)| path == BAIT), "put back");
    assert_eq!(uses_left(&f), Some((BAIT.into(), 100)));
    f.host.leave(&mut f.store, SessionId(1));
    join(&mut f, LOGIN + Duration::from_secs(60));
    assert_eq!(uses_left(&f), None, "a bait lasts until disconnect");

    // The store's MORE tab sells it for credits or cubits.
    let book = catalog.book(b"MORE", alice, 0);
    let doc = libretrv_content::binfab::parse_sections(&book);
    let products = doc.root().unwrap().items(1).unwrap();
    let mut listed = products.iter().filter_map(|product| product.as_object());
    let lure = listed.find(|product| product.str(0) == Some("ITEM_FISHING_LURE_1"));
    let lure = lure.expect("the MORE tab lists the Lure");
    let prices = lure.items(9).into_iter().flatten().filter_map(|price| {
        let price = price.as_object()?;
        Some((price.str(0)?, price.get(1)?.as_zigzag()?))
    });
    assert_eq!(prices.collect::<Vec<_>>(), [("TWC", 10), ("TWP", 100)]);
}

/// A Pureforged item used from the bag runs its slot's vault splitter for its player as it stands.
/// A knight at Brightforge gets `OnConsumed` and the update that takes the item and adds a Radiant
/// 3 melee weapon at loot.yaml's vault stars. An ice mage, whose class wears no melee weapon, gets
/// `OnBlocked (false, "")` and keeps it.
#[test]
fn pureforged_item_gives_piece() {
    use libretrv_content::tables::{
        ApplyEffects, CONSUMABLE_COMPONENT, ClassGear, Condition, DROP_COMPONENT, EffectDetail,
        Equip, Gear, IDENTITY_COMPONENT, ItemCatalog, ItemDef, PickupDrop, Prefab, Prefabs,
        ProfessionTier, Professions, Recipe, RecipeBook, RecipeItem, Requirements, item_rarity,
        item_type, profession, slot_type,
    };
    use libretrv_world::ItemData;

    const PUREFORGED: &str = "item/consumable/gearcrafting/vault/weapon_melee";
    const SWORD: &str = "equipment/zq_sword";
    const SPLITTER: &str = "effects/gearcrafting/vault/weapon_melee_chooser_splitter";
    const LEAF: &str = "effects/zq/vault/weapon_melee/knight/radiant_3";
    // A crafted gearcraft box without 0x31C, as a 0x10E weapon's: its recipe's field 19 is the
    // splitter.
    const BOX: &str = "item/zq_gearcraft_box";
    // The splitter passes at Brightforge, Gearcrafting's fourth tier, as the install's chooser of
    // that tier; its leaf is the knight's (0), a vault one, of Radiant 3.
    let needs = |conditions| {
        Some(Requirements {
            conditions,
            of_controller: false,
        })
    };
    let brightforge = Condition::Profession {
        profession: profession::GEARCRAFTING,
        low: 4.0,
        high: 4.0,
        mode: 2,
    };
    let apply = EffectDetail::Apply(ApplyEffects {
        effects: vec![LEAF.to_owned()],
        ..ApplyEffects::default()
    });
    let splitter = Prefab {
        requirements: needs(vec![brightforge]),
        ..effect_prefab(SPLITTER, vec![0x5C], f32::MIN, apply)
    };
    let drop = EffectDetail::Drop(PickupDrop {
        table: "gearcrafting_vault_weapon_melee_knight".into(),
        item_type: "LootTable_Weapon_Melee".into(),
        ..PickupDrop::default()
    });
    let leaf = Prefab {
        tags: vec!["item_lootbox_gearcrafting_vault_weapon_melee_radiant_3".into()],
        requirements: needs(vec![Condition::ActiveClass(vec![0])]),
        ..effect_prefab(LEAF, vec![DROP_COMPONENT], f32::MIN, drop)
    };
    let pureforged = ItemDef {
        category: "Items".into(),
        components: vec![IDENTITY_COMPONENT, CONSUMABLE_COMPONENT],
        ..ItemDef::new(PUREFORGED)
    };
    let crafted = ItemDef {
        category: "Items".into(),
        components: vec![IDENTITY_COMPONENT],
        ..ItemDef::new(BOX)
    };
    let sword = ItemDef {
        category: "Equipment".into(),
        name_key: "$prefabs_loot_zq_sword".into(),
        item_type: item_type::WEAPON_MELEE,
        equip: Some(Equip {
            slot_type: slot_type::WEAPON,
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
        ..ItemDef::new(SWORD)
    };
    let wears = |kind| ClassGear {
        item_types: vec![kind],
        ..ClassGear::default()
    };
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let prefabs = content.prefabs.iter().cloned().chain([splitter, leaf]);
    let prefabs = Prefabs::from_prefabs(prefabs);
    let mut content = content
        .with_items(ItemCatalog::from_items(vec![pureforged, crafted, sword]))
        .with_prefabs(prefabs)
        .with_class_gear(BTreeMap::from([
            ("knight".into(), wears(item_type::WEAPON_MELEE)),
            ("icemage".into(), wears(item_type::WEAPON_STAFF)),
        ]));
    // Gearcrafting's tiers at 0, 50, 100, 150 and 200 (the install's).
    let tier = |skill| ProfessionTier {
        skill,
        ..ProfessionTier::default()
    };
    let mut tiers = vec![Vec::new(); 7];
    tiers[profession::GEARCRAFTING as usize] = [0, 50, 100, 150, 200].map(tier).to_vec();
    content.professions = Professions::from_tiers(tiers);
    content.recipes = RecipeBook::from_recipes([Recipe {
        id: "recipe_zq_gearcraft".into(),
        results: vec![RecipeItem {
            prefab: BOX.into(),
            count: 1,
            ..RecipeItem::default()
        }],
        completion: vec![SPLITTER.into()],
        ..Recipe::default()
    }]);
    let stars = content.data.loot().gear.vault_stars;
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.switch_class(&mut f.store, SessionId(1), 0).unwrap();
    let skill = (profession::GEARCRAFTING, 150);
    let set = f
        .host
        .set_crafting_skill(&mut f.store, Actor::server(), alice, skill);
    assert!(set.unwrap());
    // The id of her item at `path`, one granted.
    let granted = |f: &mut Fixture, path: &str| -> i64 {
        let stack = [libretrv_world::ItemStack::new(path, 1)];
        f.host
            .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
            .unwrap();
        let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
        let held = inventory
            .items()
            .find(|(.., slot)| slot.item.prefab == path);
        held.unwrap().2.item.id.0 as i64
    };
    let reply = |frame: &[RawMessage]| {
        let reply = wire::WorldNetEvent::from_raw(&frame[0]).unwrap();
        net_event::parse_params(&reply.params.bytes).unwrap()
    };

    let item = granted(&mut f, PUREFORGED);
    drain(&mut to_alice);
    f.host.use_box(&mut f.store, SessionId(1), item, 7);
    let own = drain(&mut to_alice);
    let update = format!("0x{:08X}", wire::WorldEntityUpdate::TYPE_ID);
    assert_eq!(
        names(&own)[..3],
        ["ReceiveItemRPC", &update, "CooldownComplete"]
    );
    let consumed = [
        Param::Int64(item),
        Param::text("OnConsumed"),
        Param::Int(398),
    ];
    assert_eq!(reply(&own)[..3], consumed);
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(PUREFORGED), 0);
    let made = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == SWORD);
    let Some(ItemData::Gear(piece)) = made.map(|(.., slot)| &slot.item.data) else {
        panic!("no rolled sword");
    };
    assert_eq!((piece.rarity, piece.level), (item_rarity::RADIANT3, stars));
    // The crafted box without 0x31C: the update alone.
    let swords = |f: &Fixture| {
        f.host
            .registry
            .inventory(SessionId(1))
            .unwrap()
            .count_of(SWORD)
    };
    let item = granted(&mut f, BOX);
    drain(&mut to_alice);
    f.host.use_box(&mut f.store, SessionId(1), item, 9);
    let own = names(&drain(&mut to_alice));
    assert!(
        own.contains(&update) && !own.contains(&"ReceiveItemRPC".into()),
        "{own:?}"
    );
    assert_eq!(swords(&f), 2);

    f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    let item = granted(&mut f, PUREFORGED);
    drain(&mut to_alice);
    f.host.use_box(&mut f.store, SessionId(1), item, 8);
    let own = drain(&mut to_alice);
    assert_eq!(names(&own), ["ReceiveItemRPC"]);
    let mut payload = net_event::encode_params(&[Param::Uint(0), Param::text("")]);
    payload.push(0x00);
    let blocked = [
        Param::Int64(item),
        Param::text("OnBlocked"),
        Param::Int(398),
        Param::text(payload),
    ];
    assert_eq!(reply(&own), blocked);
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(PUREFORGED), 1);
    let item = granted(&mut f, BOX);
    drain(&mut to_alice);
    f.host.use_box(&mut f.store, SessionId(1), item, 10);
    assert_eq!(names(&drain(&mut to_alice)), ["CancelInteractionRPC"]);
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!((inventory.count_of(BOX), inventory.count_of(SWORD)), (1, 2));
}

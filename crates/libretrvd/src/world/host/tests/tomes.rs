//! Tomes and leaflets.

use super::*;

/// A quest's end pays the Star Bar and charges the tome on the bar beside it by its shape, after
/// its `QuestRewardsGranted`. A room's is +2 and +410, counted a quest but no rank 1 clear. A
/// large dungeon's boss's is +10 and +2047, a rank 3 clear.
#[test]
fn quest_end_pays_tome_charge() {
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_content::tables::{Claim, Claims, ItemCatalog, ItemDef, TomeDef, player_metric};
    use libretrv_entity::{ComponentView, Val};
    use libretrv_world::dungeon_runs::{ChestRole, Prop, stand};
    use libretrv_world::dungeons::KitClass;
    use libretrv_world::kill_quests::{KillQuest, Objective, QuestRole};

    let tome = |n: u32, reward: &str| ItemDef {
        tome: Some(TomeDef {
            cap: 20_000,
            legendary: false,
            reward: reward.into(),
        }),
        ..ItemDef::new(&format!("collections/tome/{SYNTHETIC_MARK}_{n}"))
    };
    let items = ItemCatalog::from_items(vec![tome(1, "zq_tome_flux"), tome(2, "zq_tome_pinata")]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    content.claims = Claims::from_claims([("zq_tome_flux".to_owned(), Claim::default())]);
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let content = Arc::new(content);
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    // Wednesday 2026-11-04 12:00 UTC, in the week from Monday 2026-11-02 11:00 UTC.
    const WEEK: i64 = 1_793_617_200_000;
    f.host
        .registry
        .set_wall_clock(Instant::now(), 1_793_793_600_000);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, adept, Some(42));
    f.hub = hosted.unwrap().world.id;
    let (_, dungeon, _) = f
        .host
        .place_dungeon(&mut f.store, admin, f.hub, "lair", None)
        .unwrap();
    let inside = stand(dungeon.spots()[0].1);
    let alice = f.account("Alice");
    f.own_all(alice);
    let stored = serde_json::json!({
        "charge": 100, "auto": 0, "week": WEEK - 7 * 86_400_000,
        "cooling": [format!("collections/tome/{SYNTHETIC_MARK}_old")],
    });
    let mut profile = f.store.profile();
    profile.set_extras(alice, &[("tomes", &stored)]).unwrap();
    let mut readers = vec![f.join(1, alice, 41).0];
    let bob = f.account("Bob");
    f.own_all(bob);
    readers.push(f.join(2, bob, 42).0);
    let second = format!("collections/tome/{SYNTHETIC_MARK}_2");
    f.host
        .equip(&mut f.store, SessionId(2), 8, &second)
        .unwrap();
    for n in 1..=2 {
        f.moved(n, inside);
    }

    let profile = f.host.own_profile(&mut f.store, SessionId(1)).unwrap();
    let ids = OwnIds {
        entity: 41,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let entity = libretrv_entity::EntityView::parse(&blob).unwrap();
    let bars = entity.component(protocol::TOMES_COMPONENT).unwrap();
    let entered = [0, 2, 3].map(|num| bars.get(0, num));
    let wanted = [Val::Int(100), Val::I64(WEEK), Val::List(Vec::new())];
    assert_eq!(entered, wanted.map(Some));

    for reader in &mut readers {
        drain(reader);
    }
    // A kill quest of `role` ends leaving a chest of `chest`, as the world tells it to each player
    // in its dungeon: its `$Quest_Complete`, then its end.
    let end = |f: &mut Fixture, id: u64, role: QuestRole, chest: ChestRole| {
        let quest = KillQuest {
            quest: libretrv_world::EntityId(id),
            role,
            name: None,
            at: [0; 3],
            region: ([0; 3], [1; 3]),
            objective: Objective::Kill {
                boss: "npc/zq_boss".into(),
                name: "$zq_boss".into(),
                adds: Vec::new(),
                born: None,
            },
            chest: Prop::Chest(libretrv_world::worlds::Biome::Sea, KitClass::Lair),
            chest_prefab: None,
            record: [0; 3],
            portals: Vec::new(),
            traps: Vec::new(),
            ended: true,
        };
        let members: Vec<_> = (f.host.members.iter())
            .map(|(&session, member)| (session, member.entity))
            .collect();
        let events = members.into_iter().flat_map(|(session, player)| {
            let done = WorldEvent::QuestCompleted {
                player,
                name: None,
                chest: Some(chest),
            };
            let ended = WorldEvent::KillQuestEnded {
                quest: Box::new(quest.clone()),
                granted: [0.5, 0.0, -0.5],
            };
            [Outgoing::new(session, done), Outgoing::new(session, ended)]
        });
        let events = events.collect();
        f.host.route_with_progress(&mut f.store, events);
    };
    // The 0x148 and 0x66 fields of each entity update a reader was sent after the quest's
    // `QuestRewardsGranted`, none before it.
    let bars = |reader: &mut OutboxReader| -> Vec<Vec<(u64, u64, Val)>> {
        let told = drain(reader);
        let granted = told.iter().position(|m| {
            wire::WorldNetEvent::from_raw(m)
                .is_ok_and(|event| event.event_name == net_event::QUEST_REWARDS_GRANTED)
        });
        let granted = granted.expect("QuestRewardsGranted");
        let bars = |told: &[RawMessage]| -> Vec<Vec<(u64, u64, Val)>> {
            let updates = told.iter();
            let updates = updates.filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
            let bars = updates.map(|m| {
                let wanted = [protocol::STAR_BAR_COMPONENT, protocol::TOMES_COMPONENT];
                let parts = update_components(m).into_iter();
                let parts = parts.filter(|(wire, _)| wanted.contains(wire));
                let fields = parts.flat_map(|(wire, body)| {
                    let delta = ComponentView::parse_delta(wire, &body).unwrap();
                    let nums = delta.fields(0).into_iter();
                    nums.map(|num| (wire, num, delta.get(0, num).unwrap()))
                        .collect::<Vec<_>>()
                });
                fields.collect::<Vec<_>>()
            });
            bars.filter(|fields| !fields.is_empty()).collect()
        };
        assert!(
            bars(&told[..granted]).is_empty(),
            "nothing before the rewards"
        );
        bars(&told[granted..])
    };
    let counts = |f: &Fixture| {
        let tally = f.host.members[&SessionId(1)].tally.as_ref().unwrap();
        let at = |name| player_metric(name).unwrap() as usize;
        let names = [
            "QuestsCompleted",
            "DungeonsRank1Completed",
            "DungeonsRank3Completed",
        ];
        names.map(|name| tally.values()[at(name)])
    };
    let stars = |n| (protocol::STAR_BAR_COMPONENT, 0, Val::Int(n));
    let charge = |n| (protocol::TOMES_COMPONENT, 0, Val::Int(n));
    // A room's: +2, +410; a quest, no rank 1 clear.
    let before = counts(&f);
    end(&mut f, 900, QuestRole::Lesser, ChestRole::Room);
    assert_eq!(bars(&mut readers[0]), [vec![stars(2), charge(510)]]);
    assert_eq!(bars(&mut readers[1]), [vec![stars(2)]]);
    assert_eq!(counts(&f), [before[0] + 1, before[1], before[2]]);
    // A large dungeon's boss's: +10, +2047; a rank 3 clear.
    end(&mut f, 901, QuestRole::Boss, ChestRole::Large);
    assert_eq!(bars(&mut readers[0]), [vec![stars(12), charge(2_557)]]);
    assert_eq!(bars(&mut readers[1]), [vec![stars(12)]]);
    assert_eq!(counts(&f), [before[0] + 2, before[1], before[2] + 1]);
}

/// A full tome pays its claim, and a legendary one sleeps until the week turns.
#[test]
fn full_tome_pays_legendary_waits() {
    use crate::world::content::{Catalog, PlayerBuilder, SYNTHETIC_MARK, StoreData};
    use libretrv_content::tables::{Claim, Claims, ItemCatalog, ItemDef, TomeDef};
    use libretrv_entity::{Change, ObjectBuilder, UpdateView, Val};
    use libretrv_world::dungeon_runs::{ChestRole, stand};

    const COINS: &str = "item/currency/coin_bomb_legacy";
    let path = format!("collections/tome/{SYNTHETIC_MARK}_1");
    let tome = ItemDef {
        tome: Some(TomeDef {
            cap: 20_000,
            legendary: true,
            reward: "zq_tome_coin".into(),
        }),
        ..ItemDef::new(&path)
    };
    let coins = ItemDef {
        category: "Items".into(),
        stackable: true,
        ..ItemDef::new(COINS)
    };
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let claim = Claim {
        kind: "ClaimPrefab".into(),
        items: vec![(COINS.into(), 25)],
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    let items = ItemCatalog::from_items(vec![tome, coins]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    content.claims = Claims::from_claims([("zq_tome_coin".to_owned(), claim)]);
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let content = Arc::new(content);
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let classes = class_page();
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    // Wednesday 2026-11-04 12:00 UTC; the week turns on Monday 2026-11-09 at 11:00.
    const MONDAY: i64 = 1_794_222_000_000;
    f.host
        .registry
        .set_wall_clock(Instant::now(), 1_793_793_600_000);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, adept, Some(42));
    f.hub = hosted.unwrap().world.id;
    let (_, dungeon, _) = f
        .host
        .place_dungeon(&mut f.store, admin, f.hub, "lair", None)
        .unwrap();
    let inside = stand(dungeon.spots()[0].1);
    let alice = f.account("Alice");
    f.own_all(alice);
    let (mut reader, _) = f.join(1, alice, 41);
    f.moved(1, inside);
    let set = TomeSet {
        charge: Some(19_000),
        ..TomeSet::default()
    };
    f.host.set_tome(&mut f.store, admin, alice, set).unwrap();
    drain(&mut reader);
    let chest = |f: &mut Fixture| {
        quest_ended(f, ChestRole::Large);
    };
    fn parse(message: &RawMessage) -> UpdateView<'_> {
        UpdateView::parse(message.field(1).unwrap().value.as_bytes().unwrap()).unwrap()
    }
    // Alice's own frames: each one's event, its params and its field 4, then its last update's
    // 0x66 fields and the key and state of each claim it adds.
    let told = |reader: &mut OutboxReader| {
        let frames = drain_frames(reader);
        let is_own = |message: &RawMessage| {
            message.field(0).and_then(|field| field.value.as_int()) == Some(41)
        };
        let mine = frames.into_iter().filter(|frame| frame.iter().any(is_own));
        let mine = mine.map(|frame| {
            let event = wire::WorldNetEvent::from_raw(&frame[0]).unwrap();
            let params = net_event::parse_params(&event.params.bytes).unwrap();
            let last = parse(frame.last().unwrap());
            let tomes = last.component(protocol::TOMES_COMPONENT).map(|bars| {
                let nums = bars.fields(0).into_iter();
                nums.map(|num| (num, bars.get(0, num).unwrap()))
                    .collect::<Vec<_>>()
            });
            let claims = last.component(protocol::CLAIMS_COMPONENT);
            let claims = claims.and_then(|claims| claims.patch(0, 0)).into_iter();
            let claims = claims
                .flat_map(|patch| patch.entries)
                .filter_map(|(_, change)| {
                    let Change::Replace(Val::Obj(element)) = change else {
                        return None;
                    };
                    let Some(Val::Obj(claim)) = element.get(0, 1) else {
                        return None;
                    };
                    Some((claim.get(0, 10)?.clone(), claim.get(0, 2)?.clone()))
                });
            (
                event.event_name,
                params,
                event.event_constant,
                frame.len(),
                tomes,
                claims.collect(),
            )
        });
        mine.collect::<Vec<(String, Vec<Param>, Option<u32>, usize, Option<_>, Vec<_>)>>()
    };

    chest(&mut f);
    // Field 4 of both tome events: the own 0x66's, 51.
    let component = Some(51);
    let asleep = Val::List(vec![Val::Str(path)]);
    let filled = (
        "ApplyLootEffects".to_owned(),
        vec![Param::Uint(0)],
        component,
        3,
        Some(vec![(0, Val::Int(1_047)), (3, asleep)]),
        vec![(Val::Str("zq_tome_coin".into()), Val::Int(2))],
    );
    assert_eq!(told(&mut reader), [filled]);
    let held = f.store.items().load(alice).unwrap();
    let held: u32 = (held.iter().filter(|row| row.prefab == COINS))
        .map(|row| row.count)
        .sum();
    assert_eq!(held, 25);

    chest(&mut f);
    let nagged = (
        "TomeXPNag".to_owned(),
        Vec::new(),
        component,
        2,
        None,
        Vec::new(),
    );
    assert_eq!(told(&mut reader), [nagged]);

    f.host.leave(&mut f.store, SessionId(1));
    f.host
        .registry
        .set_wall_clock(Instant::now(), MONDAY + 3_600_000);
    let _ = f.join(2, alice, 42);
    let profile = f.host.own_profile(&mut f.store, SessionId(2)).unwrap();
    let ids = OwnIds {
        entity: 42,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let entity = libretrv_entity::EntityView::parse(&blob).unwrap();
    let bars = entity.component(protocol::TOMES_COMPONENT).unwrap();
    let entered = [0, 2, 3].map(|num| bars.get(0, num));
    let wanted = [Val::Int(1_047), Val::I64(MONDAY), Val::List(Vec::new())];
    assert_eq!(entered, wanted.map(Some));
}

/// A full leaflet is used up for a claim that waits a day.
#[test]
fn full_leaflet_claim_waits_day() {
    use crate::world::content::SYNTHETIC_MARK;
    use libretrv_content::tables::{
        Claim, Claims, Equip, ItemCatalog, ItemDef, TomeDef, slot_type,
    };
    use libretrv_entity::{Change, ObjectBuilder, UpdateView, Val};
    use libretrv_world::dungeon_runs::{ChestRole, stand};
    use libretrv_world::inventory::{ContainerKind, global_slot};

    let leaflet = format!("item/crafting/runecrafting/leaflets/{SYNTHETIC_MARK}_1");
    let equip = Equip {
        slot_type: slot_type::EDIBLE,
        modifiers: Vec::new(),
        power_rank_key: 0,
        class: -1,
    };
    let reward = "zq_leaflet_coral".to_owned();
    let worn = ItemDef {
        category: "Items".into(),
        stackable: true,
        equip: Some(equip),
        tome: Some(TomeDef {
            cap: 20_000,
            legendary: false,
            reward: reward.clone(),
        }),
        ..ItemDef::new(&leaflet)
    };
    let claim = Claim {
        kind: "ClaimPrefab".into(),
        items: vec![("item/crafting/zq_coral".into(), 10)],
        object: ObjectBuilder::new("claimprefab").unwrap().encode(),
        expires_in: 86_400,
        ..Claim::default()
    };
    let items = ItemCatalog::from_items(vec![worn]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    content.claims = Claims::from_claims([(reward.clone(), claim)]);
    let grounds = AdventureGrounds {
        dungeons: one_room_kits(),
        ..AdventureGrounds::blank()
    };
    let content = Arc::new(content);
    let mut f = Fixture::start_with_grounds(None, synthetic(), None, FIRST_ID, content, grounds);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let adept = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, adept, Some(42));
    f.hub = hosted.unwrap().world.id;
    let (_, dungeon, _) = f
        .host
        .place_dungeon(&mut f.store, admin, f.hub, "lair", None)
        .unwrap();
    let inside = stand(dungeon.spots()[0].1);
    let alice = f.account("Alice");
    let (mut reader, _) = f.join(1, alice, 41);
    f.moved(1, inside);
    let stacks = [libretrv_world::ItemStack::new(&leaflet, 2)];
    let granted = f
        .host
        .grant_items(&mut f.store, admin, "test", alice, &stacks, "");
    granted.unwrap();
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    let mut held = inventory
        .items()
        .filter(|(_, _, slot)| slot.item.prefab == leaflet);
    let global = held.next().and_then(|(kind, at, _)| global_slot(kind, at));
    drop(held);
    f.host
        .registry
        .equip(SessionId(1), global.unwrap())
        .unwrap();
    let set = TomeSet {
        auto: Some(19_500),
        ..TomeSet::default()
    };
    f.host.set_tome(&mut f.store, admin, alice, set).unwrap();
    drain(&mut reader);
    // Alice's own frame after a large chest.
    let chest = |f: &mut Fixture, reader: &mut OutboxReader| {
        quest_ended(f, ChestRole::Large);
        let is_own = |m: &RawMessage| m.field(0).and_then(|f| f.value.as_int()) == Some(41);
        let mut mine = drain_frames(reader).into_iter();
        let frame = mine.find(|frame| frame.iter().any(is_own)).unwrap();
        assert!(mine.next().is_none());
        frame
    };
    fn parse(message: &RawMessage) -> UpdateView<'_> {
        UpdateView::parse(message.field(1).unwrap().value.as_bytes().unwrap()).unwrap()
    }

    let frame = chest(&mut f, &mut reader);
    let [filled, slot, last] = &frame[..] else {
        panic!("three messages, not {}", frame.len());
    };
    let event = wire::WorldNetEvent::from_raw(filled).unwrap();
    let params = net_event::parse_params(&event.params.bytes).unwrap();
    let filled = (event.event_name, params, event.event_constant);
    assert_eq!(
        filled,
        ("ApplyLootEffects".into(), vec![Param::Uint(1)], Some(51))
    );
    // The food slot, one leaflet down, before the bars.
    let class = protocol::container_wire(ContainerKind::Class);
    assert!(parse(slot).component(class).is_some());
    let last = parse(last);
    let bars = last.component(protocol::TOMES_COMPONENT).unwrap();
    assert_eq!(
        (bars.fields(0), bars.get(0, 4)),
        (vec![4], Some(Val::Int(1_547)))
    );
    let added = last.component(protocol::CLAIMS_COMPONENT).unwrap();
    let added = added.patch(0, 0).unwrap().entries;
    let [(_, Change::Replace(Val::Obj(element)))] = &added[..] else {
        panic!("one claim added: {added:?}");
    };
    let Some(Val::Obj(claim)) = element.get(0, 1) else {
        panic!("no claim object");
    };
    let at = |num| match claim.get(0, num) {
        Some(Val::Obj(time)) => match time.get(0, 0) {
            Some(Val::I64(ms)) => Some(*ms),
            _ => None,
        },
        _ => None,
    };
    let ends = at(8).zip(at(9)).map(|(ends, given)| ends - given);
    let shown = (claim.get(0, 10), claim.get(0, 2), ends);
    let wanted = (
        Some(&Val::Str(reward)),
        Some(&Val::Int(0)),
        Some(86_400_000),
    );
    assert_eq!(shown, wanted);
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    assert_eq!(inventory.count_of(&leaflet), 1);
    assert!(
        f.host
            .registry
            .worn(SessionId(1), slot_type::EDIBLE)
            .is_none()
    );

    let frame = chest(&mut f, &mut reader);
    let last = parse(frame.last().unwrap());
    assert!(last.component(protocol::TOMES_COMPONENT).is_none());
}

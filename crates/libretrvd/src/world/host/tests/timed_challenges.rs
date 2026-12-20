//! Challenges.

use super::*;

/// The entity of the `challengeservice` the challenge tests' entry sends.
const CHALLENGE_SERVICE: u64 = 7;

/// 2026-11-24, a Tuesday, at 14:00 UTC: away from the 11:00 game-day roll.
const TUESDAY_14: i64 = 1_795_528_800_000;

/// The Dragon Coin and the Lesser Dragon Cache of the challenge tests' claims.
const DRAGON_COIN: &str = "item/crafting/dragoncoin";
const DRAGON_CACHE: &str = "item/lootbox/dragon/generic_lesser2";

/// The challenge tests' host: an entry whose `challengeservice` is [`CHALLENGE_SERVICE`]. Its one
/// challenge is `highlands_quest` of three tiers. Its claims are the install's (5 Dragon Coins a
/// day, then 1 coin, a cache, a cache), doubled on Fridays. Also a mastery track to level 11, a
/// store catalog, and the players in a zone-8 adventure world.
fn challenge_fixture() -> Fixture {
    challenge_fixture_with(&[])
}

/// [`challenge_fixture`] with the dungeon challenges `more`, `(key, biome path)`, in its table.
fn challenge_fixture_with(more: &[(&str, &str)]) -> Fixture {
    challenge_fixture_of(more, &[5, 40, 99])
}

/// [`challenge_fixture_with`], each challenge's levels of the `goals`.
fn challenge_fixture_of(more: &[(&str, &str)], goals: &[i64]) -> Fixture {
    use crate::protocol::challenges::{CHALLENGE_SERVICE_COMPONENT, service_body};

    use crate::world::content::{Catalog, ChallengesData, PlayerBuilder, Schedule, StoreData};
    use libretrv_content::tables::{
        Challenge, ChallengeGoal, ChallengeLevel, ChallengeShow, Challenges, Claim, Claims,
        ItemCatalog, ItemDef, MasteryTable,
    };
    use libretrv_entity::{EntityBuilder, ObjectBuilder, Val};
    let mut service = EntityBuilder::new(0x36, CHALLENGE_SERVICE.cast_signed());
    service.push_raw(CHALLENGE_SERVICE_COMPONENT, service_body(None));
    let entry = HubEntry::synthetic(None).unwrap();
    let entry = entry.with_sent_service(CHALLENGE_SERVICE, service.assemble().into());
    let levels = (goals.iter().copied())
        .zip(1..)
        .map(|(goal, level)| ChallengeLevel {
            name: "$zq_highlands".to_owned(),
            goal,
            claim: format!("challenge_level_{level}"),
            ..ChallengeLevel::default()
        });
    let levels: Vec<ChallengeLevel> = levels.collect();
    let quest = |(key, path): &(&str, &str)| Challenge {
        key: (*key).to_owned(),
        levels: levels.clone(),
        goal: ChallengeGoal::Quest {
            biomes: vec![(*path).to_owned()],
        },
        show: ChallengeShow::None,
    };
    let quests = [("highlands_quest", "biome/highlands01")]
        .iter()
        .chain(more);
    let claim = |item: &str, count| {
        let mut object = ObjectBuilder::new("claimprefab").unwrap();
        object.set_in(0, 11, Val::Bool(true)).unwrap();
        Claim {
            kind: "ClaimPrefab".into(),
            items: vec![(item.into(), count)],
            object: object.encode(),
            auto: true,
            ..Claim::default()
        }
    };
    let claims = [
        ("challenge_daily", claim(DRAGON_COIN, 5)),
        ("challenge_level_1", claim(DRAGON_COIN, 1)),
        ("challenge_level_2", claim(DRAGON_CACHE, 1)),
        ("challenge_level_3", claim(DRAGON_CACHE, 1)),
        ("challenge_level_4", claim(DRAGON_CACHE, 1)),
    ];
    let claims = Claims::from_claims(claims.map(|(key, claim)| (key.to_owned(), claim)));
    let item = |prefab: &str, name: &str| ItemDef {
        category: "Items".into(),
        stackable: true,
        name_key: name.into(),
        ..ItemDef::new(prefab)
    };
    let items = vec![
        item(DRAGON_COIN, "$zq_coin"),
        item(DRAGON_CACHE, "$zq_cache"),
    ];
    let mut content =
        Arc::unwrap_or_clone(tables::placeholder()).with_items(ItemCatalog::from_items(items));
    let names = [
        (
            libretrv_world::CHALLENGE_REWARD,
            "Challenge completed! You earned {0}: {1} ({2})",
        ),
        ("$zq_coin", "Dragon Coin"),
        ("$zq_highlands", "Medieval Highlands"),
    ];
    (content.names).extend(names.map(|(key, text)| (key.to_owned(), text.to_owned())));
    content.challenges = Challenges {
        list: quests.map(quest).collect(),
        daily: "challenge_daily".to_owned(),
        ..Challenges::default()
    };
    // Friday (4) doubles the four claims (as dailybonus.binfab's eight `claim` effects).
    let doubled = [
        "challenge_daily",
        "challenge_level_1",
        "challenge_level_2",
        "challenge_level_3",
    ];
    content.daily_bonus.claims = [(4, doubled.map(|key| (key.to_owned(), 2.0)).to_vec())].into();
    content.mastery = MasteryTable {
        deltas: vec![0; 12],
        level_rewards: vec![Vec::new(); 12],
        ..MasteryTable::default()
    };
    let schedule = Schedule::new(
        ChallengesData::builtin(),
        &content.challenges,
        &claims,
        &|_| false,
    );
    content.claims = claims;
    let content = Arc::new(content);
    let mut f = Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, content);
    f.host.set_schedule(Arc::new(schedule));
    let classes = class_page();
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let tier = ZoneLevel::new(8).unwrap();
    let world = f
        .host
        .create_tier_world(&mut f.store, admin, tier, Some(42));
    f.hub = world.unwrap().world.id;
    f
}

/// `account`'s challenge record as the store keeps it, `None` before any write.
fn stored_challenges(f: &mut Fixture, account: AccountId) -> Option<serde_json::Value> {
    let profile = f.store.profile().load(account).unwrap();
    let extra = profile.meta.and_then(|row| row.value.extra)?;
    extra.get(challenges::CHALLENGES_KEY).cloned()
}

/// `session`'s entry of its world now: the `challengeservice`'s 0x24E and its own 0x250.
fn challenge_entry(f: &mut Fixture, session: u64, account: AccountId) -> (Vec<u8>, Vec<u8>) {
    use crate::world::content::EntryContext;
    use libretrv_entity::EntityView;
    let profile = f
        .host
        .own_profile(&mut f.store, SessionId(session))
        .unwrap();
    let entity = 40 + session;
    let at = EntryContext::new(
        f.hub.0,
        "w",
        WorldKind::Adventure,
        account.0,
        9,
        entity,
        [0; 3],
    );
    let mut at = at.with_profile(profile, Vec::new());
    at.challenge = f.host.challenge_service(SessionId(session));
    let loaded = f.host.entry.player_loaded_messages(&at);
    let wire = protocol::challenges::CHALLENGE_SERVICE_COMPONENT;
    let service = wire::WorldServiceState::from_raw(&loaded[0]).unwrap();
    let service = EntityView::parse(&service.entity).unwrap();
    let service = service.component(wire).unwrap().body().to_vec();
    let own = loaded
        .iter()
        .find(|message| message.type_id == wire::WorldLocalPlayerLoaded::TYPE_ID);
    let blob = own.unwrap().field(2).unwrap().value.as_bytes().unwrap();
    let own = EntityView::parse(blob).unwrap();
    let own = own.component(protocol::challenges::CHALLENGES_COMPONENT);
    (service, own.unwrap().body().to_vec())
}

/// The frames of `reader` that update the own 0x250 or the challenge service, each as its
/// updates' `(entity, component, body)`.
fn challenge_frames(reader: &mut OutboxReader) -> Vec<Vec<(u64, u64, Vec<u8>)>> {
    let wires = [
        protocol::challenges::CHALLENGES_COMPONENT,
        protocol::challenges::CHALLENGE_SERVICE_COMPONENT,
    ];
    let updates = |frame: Vec<RawMessage>| -> Vec<(u64, u64, Vec<u8>)> {
        let updates = frame.into_iter().filter(|message| {
            message.type_id == wire::WorldEntityUpdate::TYPE_ID
                && update_components(message)
                    .iter()
                    .any(|(c, _)| wires.contains(c))
        });
        let updates = updates.flat_map(|message| {
            let entity = message.field(0).and_then(|f| f.value.as_int()).unwrap() as u64;
            let components = update_components(&message).into_iter();
            components.map(move |(component, body)| (entity, component, body))
        });
        updates.collect()
    };
    let frames = drain_frames(reader).into_iter().map(updates);
    frames.filter(|frame| !frame.is_empty()).collect()
}

/// The run a 0x24E body shows: its duration, key and id, `(-1.0, "", -1)` idle.
fn service_run(body: &[u8]) -> (f32, String, i64) {
    use libretrv_entity::{ComponentView, Val};
    let wire = protocol::challenges::CHALLENGE_SERVICE_COMPONENT;
    let view = ComponentView::parse(wire, body).unwrap();
    let Some(Val::Obj(run)) = view.get(0, 2) else {
        panic!("no f2");
    };
    match (run.get(0, 1), run.get(0, 2), run.get(0, 5)) {
        (Some(Val::F32(lasts)), Some(Val::Str(key)), Some(Val::I64(id))) => {
            (*lasts, key.clone(), *id)
        }
        other => panic!("{other:?}"),
    }
}

/// A run starts at 14:00 and ends at 14:20, told to each player in the world
/// as its entry shows it, and neither writes anything.
#[test]
fn challenge_follows_clock() {
    use libretrv_entity::{Change, ComponentView, Val};
    const KEY: &str = "highlands_quest";
    let at = |f: &mut Fixture, ms| {
        f.host.registry.set_wall_clock(Instant::now(), ms);
        f.host.think(&mut f.store, Instant::now());
    };
    let mut f = challenge_fixture();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    master(&mut f, alice, 10);
    f.host
        .registry
        .set_wall_clock(Instant::now(), TUESDAY_14 - 10_000);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    let (service, own) = challenge_entry(&mut f, 1, alice);
    assert_eq!(service_run(&service), (-1.0, String::new(), -1));
    let wire = protocol::challenges::CHALLENGES_COMPONENT;
    assert_eq!(ComponentView::parse(wire, &own).unwrap().field(3), None);
    at(&mut f, TUESDAY_14 - 5_000);
    drain(&mut to_alice);
    drain(&mut to_bob);

    // 14:00: Alice's own delta, then the service; Bob, below mastery 10, the service alone.
    at(&mut f, TUESDAY_14);
    let frames = challenge_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {frames:?}");
    };
    let [(41, 0x250, delta), (CHALLENGE_SERVICE, 0x24e, running)] = &frame[..] else {
        panic!("{frame:?}");
    };
    assert_eq!(service_run(running), (1200.0, KEY.to_owned(), TUESDAY_14));
    let delta = ComponentView::parse_delta(wire, delta).unwrap();
    assert_eq!(delta.field(3), Some(Val::Str(KEY.to_owned())));
    assert_eq!(delta.field(4), Some(Val::I64(TUESDAY_14)));
    assert_eq!(delta.patch(0, 1).unwrap().count, 2);
    let statuses = delta.patch(0, 0).unwrap();
    let [(0, Change::Update(Val::Obj(record)))] = &statuses.entries[..] else {
        panic!("{statuses:?}");
    };
    let Some(Val::Obj(status)) = record.get(0, 1) else {
        panic!("{record:?}");
    };
    let level = (status.get(0, 0), status.get(0, 2));
    assert_eq!(level, (Some(&Val::Str(KEY.to_owned())), Some(&Val::Int(1))));
    let frames = challenge_frames(&mut to_bob);
    let [frame] = &frames[..] else {
        panic!("not one frame: {frames:?}");
    };
    assert!(
        matches!(&frame[..], [(CHALLENGE_SERVICE, 0x24e, _)]),
        "{frame:?}"
    );
    assert_eq!(stored_challenges(&mut f, alice), None);

    // 14:10: a rejoin enters the run, and the world's players get no second start.
    at(&mut f, TUESDAY_14 + 600_000);
    f.host.leave(&mut f.store, SessionId(1));
    let (mut to_alice, _) = f.join(3, alice, 43);
    let (service, own) = challenge_entry(&mut f, 3, alice);
    assert_eq!(service_run(&service), (1200.0, KEY.to_owned(), TUESDAY_14));
    let own = ComponentView::parse(wire, &own).unwrap();
    assert_eq!(own.field(3), Some(Val::Str(KEY.to_owned())));
    at(&mut f, TUESDAY_14 + 601_000);
    assert!(challenge_frames(&mut to_alice).is_empty());
    assert!(challenge_frames(&mut to_bob).is_empty());

    // 14:20: the end clears what Alice played; Bob gets the idle service alone.
    at(&mut f, TUESDAY_14 + 1_200_000);
    let frames = challenge_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {frames:?}");
    };
    let [(43, 0x250, cleared), (CHALLENGE_SERVICE, 0x24e, idle)] = &frame[..] else {
        panic!("{frame:?}");
    };
    assert_eq!(service_run(idle), (-1.0, String::new(), -1));
    let cleared = ComponentView::parse_delta(wire, cleared).unwrap();
    let fields = [3, 4, 6].map(|num| cleared.field(num));
    let empty = Some(Val::Str(String::new()));
    assert_eq!(fields, [empty.clone(), Some(Val::I64(0)), empty]);
    assert_eq!(cleared.patch(0, 1).unwrap().count, 0);
    let frames = challenge_frames(&mut to_bob);
    assert!(
        matches!(&frames[..], [frame] if matches!(&frame[..], [(CHALLENGE_SERVICE, 0x24e, _)]))
    );
    assert_eq!(stored_challenges(&mut f, alice), None);
}

/// The client's first ack of a run's alert sets f6 to the run's key, stored
/// and told; the next gets nothing (`FUN_140639670`).
#[test]
fn the_alert_ack_sets_f6_once() {
    use libretrv_entity::{ComponentView, Val};
    let mut f = challenge_fixture();
    let alice = f.account("Alice");
    master(&mut f, alice, 10);
    f.host
        .registry
        .set_wall_clock(Instant::now(), TUESDAY_14 + 60_000);
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.think(&mut f.store, Instant::now());
    drain(&mut to_alice);
    f.host.challenge_alert_seen(&mut f.store, SessionId(1));
    let frames = challenge_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {frames:?}");
    };
    let [(41, 0x250, seen)] = &frame[..] else {
        panic!("{frame:?}");
    };
    let seen = ComponentView::parse_delta(protocol::challenges::CHALLENGES_COMPONENT, seen);
    let key = Some(Val::Str("highlands_quest".to_owned()));
    assert_eq!(seen.unwrap().field(6), key);
    let stored = stored_challenges(&mut f, alice).unwrap();
    assert_eq!(stored["seen"], "highlands_quest");
    f.host.challenge_alert_seen(&mut f.store, SessionId(1));
    assert!(challenge_frames(&mut to_alice).is_empty());
}

/// A lair chest of `biome` that `session`'s player broke, routed as the tick routes it.
fn challenge_chest(f: &mut Fixture, session: u64, biome: libretrv_world::worlds::Biome) {
    let broken = WorldEvent::ChestBroken {
        role: libretrv_world::dungeon_runs::ChestRole::Lair,
        at: [0.0; 3],
        biome: Some(biome),
    };
    let broken = libretrv_world::Outgoing::new(SessionId(session), broken);
    f.host.route_with_progress(&mut f.store, vec![broken]);
}

/// `session`'s player's status of its one challenge in its own 0x250 deltas of `frame`: `(level,
/// progress)`, with f5 when the delta holds it.
fn challenge_status(frame: &[RawMessage]) -> Vec<((i64, i64), Option<i64>)> {
    use libretrv_entity::{Change, ComponentView, Val};
    let wire = protocol::challenges::CHALLENGES_COMPONENT;
    let deltas = (frame.iter())
        .filter(|message| message.type_id == wire::WorldEntityUpdate::TYPE_ID)
        .flat_map(update_components)
        .filter(|(component, _)| *component == wire);
    let shown = deltas.map(|(_, body)| {
        let delta = ComponentView::parse_delta(wire, &body).unwrap();
        let statuses = delta.patch(0, 0).unwrap();
        let [(0, Change::Update(Val::Obj(record)))] = &statuses.entries[..] else {
            panic!("{statuses:?}");
        };
        let Some(Val::Obj(status)) = record.get(0, 1) else {
            panic!("{record:?}");
        };
        let int = |num| match status.get(0, num) {
            Some(Val::Int(n)) => *n,
            other => panic!("{other:?}"),
        };
        let daily = match delta.field(5) {
            Some(Val::Int(n)) => Some(n),
            _ => None,
        };
        ((int(2), int(1)), daily)
    });
    shown.collect()
}

/// The frames of `reader` that tell the own challenges: a 0x250 update or a 0x250 net event (the
/// chest's own rewards of play come in frames of their own).
fn challenge_told(reader: &mut OutboxReader) -> Vec<Vec<RawMessage>> {
    let wire = protocol::challenges::CHALLENGES_COMPONENT;
    let tells = |message: &RawMessage| match wire::WorldNetEvent::from_raw(message) {
        Ok(event) => event.event_constant == Some(net_event::CHALLENGES_COMPONENT_ID),
        Err(_) => {
            message.type_id == wire::WorldEntityUpdate::TYPE_ID
                && update_components(message).iter().any(|(c, _)| *c == wire)
        }
    };
    let frames = drain_frames(reader).into_iter();
    frames.filter(|frame| frame.iter().any(tells)).collect()
}

/// The claim keys a frame's 0x2E8 deltas add to the window.
fn receipts(frame: &[RawMessage]) -> Vec<String> {
    use libretrv_entity::{Change, UpdateView, Val};
    let updates =
        (frame.iter()).filter(|message| message.type_id == wire::WorldEntityUpdate::TYPE_ID);
    let added = updates.flat_map(|message| {
        let update =
            UpdateView::parse(message.field(1).unwrap().value.as_bytes().unwrap()).unwrap();
        let claims = update.component(protocol::CLAIMS_COMPONENT);
        let entries = claims
            .and_then(|claims| claims.patch(0, 0))
            .map(|patch| patch.entries);
        entries.into_iter().flatten().filter_map(|(_, change)| {
            let Change::Replace(Val::Obj(element)) = change else {
                return None;
            };
            match element.get(0, 1)? {
                Val::Obj(claim) => match claim.get(0, 10)? {
                    Val::Str(key) => Some(key.clone()),
                    _ => None,
                },
                _ => None,
            }
        })
    });
    added.collect()
}

/// Highlands lairs in a zone-8 world during the Highlands hour score the table's 3 points (9 in a
/// bonus class). The first tier pays its coin and the day's 5 in one frame, the next no daily
/// claim. Another biome and a chest after 14:20 score nothing.
#[test]
fn hour_biome_dungeon_pays_once() {
    use libretrv_codec::Secret;
    use libretrv_content::tables::player_metric;
    use libretrv_entity::{ComponentView, Val};
    use libretrv_world::worlds::Biome;
    const KEY: &str = "highlands_quest";
    let mut f = challenge_fixture();
    let alice = f.account("Alice");
    master(&mut f, alice, 10);
    f.host
        .registry
        .set_wall_clock(Instant::now(), TUESDAY_14 + 60_000);
    let (mut to_alice, _) = f.join(1, alice, 41);
    // The bonus classes she drew, as her entry shows them; she starts in a class not among them.
    let (_, own) = challenge_entry(&mut f, 1, alice);
    let own = ComponentView::parse(protocol::challenges::CHALLENGES_COMPONENT, &own).unwrap();
    let Some(Val::List(bonus)) = own.field(1) else {
        panic!("no bonus classes");
    };
    let bonus: Vec<i64> = (bonus.iter())
        .map(|class| match class {
            Val::Int(class) => *class,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(bonus.len(), 2);
    let class = |f: &Fixture| {
        let class = f.host.active_class(SessionId(1)).unwrap();
        f.host.classes.wire(class).unwrap()
    };
    if bonus.contains(&class(&f)) {
        let other = f
            .host
            .classes
            .iter()
            .map(|(wire, _)| wire)
            .find(|w| !bonus.contains(w));
        f.host
            .switch_class(&mut f.store, SessionId(1), other.unwrap())
            .unwrap();
    }
    f.host.think(&mut f.store, Instant::now());
    drain(&mut to_alice);
    let stored_progress = |f: &mut Fixture| {
        let stored = stored_challenges(f, alice).unwrap();
        let status = &stored["statuses"][0];
        (status["level"].as_i64(), status["progress"].as_i64())
    };

    challenge_chest(&mut f, 1, Biome::Highlands);
    let frames = challenge_told(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {}", frames.len());
    };
    assert_eq!(challenge_status(frame), [((1, 3), None)]);
    assert_eq!(stored_progress(&mut f), (Some(1), Some(3)));

    // The first tier: the event, the day's bonus told, the goods, the receipts, the status, then
    // one line a claim.
    challenge_chest(&mut f, 1, Biome::Highlands);
    let frames = challenge_told(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {}", frames.len());
    };
    let events: Vec<(String, Vec<Param>, Option<u32>)> = (frame.iter())
        .filter_map(|message| wire::WorldNetEvent::from_raw(message).ok())
        .map(|event| {
            let params = net_event::parse_params(&event.params.bytes).unwrap();
            (event.event_name, params, event.event_constant)
        })
        .collect();
    let key = Param::Text(Secret::new(KEY.as_bytes().to_vec()));
    let wanted = [
        (
            "OnLevelCompleted".to_owned(),
            vec![key, Param::Int(1)],
            Some(296),
        ),
        ("OnDailyBonusGranted".to_owned(), Vec::new(), Some(296)),
    ];
    assert_eq!(events, wanted);
    assert_eq!(receipts(frame), ["challenge_daily", "challenge_level_1"]);
    assert_eq!(challenge_status(frame), [((2, 1), Some(0))]);
    let line = |count| {
        let text =
            format!("Challenge completed! You earned Dragon Coin: {count} (Medieval Highlands)");
        protocol::world_line(&text)
    };
    assert_eq!(frame[frame.len() - 2..], [line(5), line(1)]);
    assert_eq!(
        frame.len(),
        7,
        "event, granted, goods, receipts, status, two lines"
    );
    assert_eq!(held(&mut f, alice, DRAGON_COIN), 6);
    assert_eq!(stored_progress(&mut f), (Some(2), Some(1)));
    let completed = player_metric("ChallengesCompleted").unwrap() as usize;
    let tally = |f: &Fixture| {
        f.host.members[&SessionId(1)]
            .tally
            .as_ref()
            .unwrap()
            .values()[completed]
    };
    assert_eq!(tally(&f), 1);

    // Another biome's lair scores nothing.
    challenge_chest(&mut f, 1, Biome::Tundra);
    assert!(challenge_told(&mut to_alice).is_empty());

    // In a bonus class a lair gives 9; the next tier pays its cache and no daily claim.
    f.host
        .switch_class(&mut f.store, SessionId(1), bonus[0])
        .unwrap();
    drain(&mut to_alice);
    challenge_chest(&mut f, 1, Biome::Highlands);
    let frames = challenge_told(&mut to_alice);
    assert_eq!(challenge_status(&frames.concat()), [((2, 10), None)]);
    for _ in 0..3 {
        challenge_chest(&mut f, 1, Biome::Highlands);
    }
    drain(&mut to_alice);
    challenge_chest(&mut f, 1, Biome::Highlands);
    let frames = challenge_told(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {}", frames.len());
    };
    assert_eq!(receipts(frame), ["challenge_level_2"]);
    assert_eq!(challenge_status(frame), [((3, 6), Some(0))]);
    assert_eq!(held(&mut f, alice, DRAGON_CACHE), 1);
    assert_eq!(tally(&f), 2);

    // After 14:20, nothing.
    f.host
        .registry
        .set_wall_clock(Instant::now(), TUESDAY_14 + 1_200_000);
    f.host.think(&mut f.store, Instant::now());
    drain(&mut to_alice);
    challenge_chest(&mut f, 1, Biome::Highlands);
    assert!(challenge_status(&challenge_told(&mut to_alice).concat()).is_empty());
    assert_eq!(stored_progress(&mut f), (Some(3), Some(6)));
}

/// A coin game's end with a score of 131 over thresholds of 25, 50, 100 and 130 (made up) pays its
/// four levels in one frame. The frame has `OnLevelCompleted` 1, the day's bonus and
/// `OnLevelCompleted` 2 to 4. Then comes one own update, the status before the five receipts, and
/// no chat line.
#[test]
fn coin_game_pays_four_levels() {
    use libretrv_codec::Secret;
    const KEY: &str = "highlands_quest";
    let mut f = challenge_fixture_of(&[], &[1, 1, 1, 1]);
    let alice = f.account("Alice");
    master(&mut f, alice, 10);
    f.host
        .registry
        .set_wall_clock(Instant::now(), TUESDAY_14 + 60_000);
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.think(&mut f.store, Instant::now());
    drain(&mut to_alice);

    let run = crate::world::content::Run {
        key: KEY.to_owned(),
        starts_ms: TUESDAY_14,
        ends_ms: TUESDAY_14 + 1_200_000,
    };
    let reached = crate::world::content::levels_reached(&[25.0, 50.0, 100.0, 130.0], 131);
    f.host
        .pay_minigame(&mut f.store, SessionId(1), &run, reached);
    let frames = challenge_told(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {}", frames.len());
    };
    let key = || Param::Text(Secret::new(KEY.as_bytes().to_vec()));
    let level = |n| ("OnLevelCompleted".to_owned(), vec![key(), Param::Int(n)]);
    let events: Vec<(String, Vec<Param>)> = (frame.iter())
        .filter_map(|message| wire::WorldNetEvent::from_raw(message).ok())
        .map(|event| {
            let params = net_event::parse_params(&event.params.bytes).unwrap();
            (event.event_name, params)
        })
        .collect();
    let granted = ("OnDailyBonusGranted".to_owned(), Vec::new());
    assert_eq!(events, [level(1), granted, level(2), level(3), level(4)]);
    let own = &frame[5];
    let components: Vec<u64> = update_components(own).into_iter().map(|(c, _)| c).collect();
    let wanted = [
        protocol::challenges::CHALLENGES_COMPONENT,
        protocol::CLAIMS_COMPONENT,
    ];
    assert_eq!(components, wanted);
    let levels = (1..=4).map(|n| format!("challenge_level_{n}"));
    let paid: Vec<String> = std::iter::once("challenge_daily".to_owned())
        .chain(levels)
        .collect();
    assert_eq!(receipts(std::slice::from_ref(own)), paid);
    assert_eq!(challenge_status(frame), [((5, 0), Some(0))]);
    let line = protocol::world_line("").type_id;
    assert!(
        frame.iter().all(|message| message.type_id != line),
        "{frame:?}"
    );
}

/// On a Friday each claim of the first tier is paid twice (2 + 10 Dragon Coins), three times for a
/// Patron (dailybonus.binfab's factor 2.0 and "3x for a Patron").
#[test]
fn friday_doubles_claims() {
    use crate::world::content::Cost;
    use libretrv_world::worlds::Biome;
    // 2026-11-27, a Friday, at 14:00 UTC: the game's Friday began at 11:00.
    const FRIDAY_14: i64 = TUESDAY_14 + 3 * 86_400_000;
    let mut f = challenge_fixture();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    master(&mut f, alice, 10);
    master(&mut f, bob, 10);
    f.host
        .registry
        .set_wall_clock(Instant::now(), FRIDAY_14 + 60_000);
    let (_to_alice, _) = f.join(1, alice, 41);
    let (_to_bob, _) = f.join(2, bob, 42);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let catalog = f.host.catalog.clone().unwrap();
    let pass = catalog.product("TROVE_PATRON_30").unwrap();
    f.host
        .grant_product(&mut f.store, bob, pass, Cost::Admin(admin))
        .unwrap();
    f.host.think(&mut f.store, Instant::now());
    for session in [1, 2] {
        // Two lairs reach the first tier, at 3 or 9 points, and no second.
        challenge_chest(&mut f, session, Biome::Highlands);
        challenge_chest(&mut f, session, Biome::Highlands);
    }
    let receipts = |f: &mut Fixture, account| {
        let rows = f.store.claims().list(account).unwrap();
        let count = |key: &str| {
            (rows.iter())
                .filter(|row| row.template.as_deref() == Some(key))
                .count()
        };
        (count("challenge_daily"), count("challenge_level_1"))
    };
    assert_eq!(receipts(&mut f, alice), (2, 2));
    assert_eq!(held(&mut f, alice, DRAGON_COIN), 12);
    assert_eq!(receipts(&mut f, bob), (3, 3));
    assert_eq!(held(&mut f, bob, DRAGON_COIN), 18);
}

/// At 14:30, between runs, an admin starts `candy_quest` for 5 minutes. The
/// world's players get its start at the next tick, a world made after it shows it at the entry,
/// and `challenge.show` names it; the stop ends it in both, and at 14:36 none is on.
#[test]
fn admin_starts_and_stops_challenge() {
    const KEY: &str = "candy_quest";
    const AT_1430: i64 = TUESDAY_14 + 1_800_000;
    let at = |f: &mut Fixture, ms| {
        f.host.registry.set_wall_clock(Instant::now(), ms);
        f.host.think(&mut f.store, Instant::now());
    };
    let mut f = challenge_fixture_with(&[(KEY, "biome/candy01")]);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    master(&mut f, alice, 10);
    f.host.registry.set_wall_clock(Instant::now(), AT_1430);
    let (mut to_alice, _) = f.join(1, alice, 41);
    at(&mut f, AT_1430 + 1_000);
    drain(&mut to_alice);
    assert!(f.host.challenge_report().runs.is_empty());
    let refused = f
        .host
        .start_challenge(&mut f.store, admin, "neon_quest", None);
    assert!(matches!(refused, Err(ChallengeRefusal::UnknownKey(_))));
    let refused = f.host.start_challenge(&mut f.store, admin, KEY, Some(121));
    assert_eq!(refused.unwrap_err(), ChallengeRefusal::Minutes);

    let shown = f.host.start_challenge(&mut f.store, admin, KEY, Some(5));
    let shown = shown.unwrap();
    let [run] = &shown.runs[..] else {
        panic!("{shown:?}");
    };
    // Now, as the host's wall clock runs on from 14:30:01.
    let starts = run.starts;
    assert!((AT_1430 + 1_000..AT_1430 + 2_000).contains(&starts));
    assert_eq!((run.key.as_str(), run.ends), (KEY, starts + 300_000));
    assert!(shown.forced && run.hub && run.zone_levels.len() == 16);
    at(&mut f, AT_1430 + 2_000);
    let frames = challenge_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {frames:?}");
    };
    let [(41, 0x250, _), (CHALLENGE_SERVICE, 0x24e, running)] = &frame[..] else {
        panic!("{frame:?}");
    };
    assert_eq!(service_run(running), (300.0, KEY.to_owned(), starts));

    // A world made after the start shows the run at its entry.
    let tier = ZoneLevel::new(10).unwrap();
    let later = f.host.create_tier_world(&mut f.store, admin, tier, Some(7));
    f.hub = later.unwrap().world.id;
    let (mut to_bob, _) = f.join(2, bob, 42);
    let (service, _) = challenge_entry(&mut f, 2, bob);
    assert_eq!(service_run(&service), (300.0, KEY.to_owned(), starts));
    let names: Vec<String> = f
        .host
        .challenge_report()
        .runs
        .into_iter()
        .map(|r| r.key)
        .collect();
    assert_eq!(names, [KEY]);

    // The stop ends it in both worlds at the next tick, Alice's played run with it.
    at(&mut f, AT_1430 + 3_000);
    drain(&mut to_bob);
    let stopped = f.host.stop_challenge(&mut f.store, admin);
    assert!(stopped.runs.is_empty() && !stopped.forced && stopped.stopped_until.is_none());
    at(&mut f, AT_1430 + 4_000);
    let frames = challenge_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("not one frame: {frames:?}");
    };
    let [(41, 0x250, _), (CHALLENGE_SERVICE, 0x24e, idle)] = &frame[..] else {
        panic!("{frame:?}");
    };
    assert_eq!(service_run(idle), (-1.0, String::new(), -1));
    let frames = challenge_frames(&mut to_bob);
    let [frame] = &frames[..] else {
        panic!("not one frame: {frames:?}");
    };
    let [(CHALLENGE_SERVICE, 0x24e, idle)] = &frame[..] else {
        panic!("{frame:?}");
    };
    assert_eq!(service_run(idle), (-1.0, String::new(), -1));

    at(&mut f, AT_1430 + 360_000);
    assert!(challenge_frames(&mut to_alice).is_empty());
    assert!(f.host.challenge_report().runs.is_empty());
    let audited = f.store.audit().tail(5, Some("challenge.")).unwrap();
    assert_eq!(audited.len(), 2);
}

/// A used Dragon Coin Boost of 8 coins doubles a claim's 5 coins to 10 and counts 5. It gives only
/// the 3 left of the next one and ends with them. The claim after it pays its own 5. Every receipt
/// is the template's.
#[test]
fn dragon_coin_doubler_runs_out() {
    use crate::world::content::{Catalog, Claiming, PlayerBuilder, StoreData};
    use libretrv_content::tables::{
        CLAIM_MODIFIER_COMPONENT, Claim, ClaimModifier, Claims, EffectDetail, ItemCatalog, ItemDef,
        Prefabs,
    };
    use libretrv_entity::{ObjectBuilder, Val};

    const DOUBLER: &str = "item/consumable/zq_doubler";
    const BOOST: &str = "effects/zq_doubler";
    let modifier = ClaimModifier {
        items: vec![(DRAGON_COIN.to_owned(), 2.0)],
        coins: 8,
    };
    let detail = EffectDetail::ClaimModifier(modifier);
    let boost = effect_prefab(BOOST, vec![CLAIM_MODIFIER_COMPONENT], 2_592_000.0, detail);
    let items = vec![
        ItemDef {
            category: "Items".into(),
            stackable: true,
            ..ItemDef::new(DRAGON_COIN)
        },
        ItemDef {
            category: "Items".into(),
            spawns: vec![BOOST.to_owned()],
            ..ItemDef::new(DOUBLER)
        },
    ];
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let coins = Claim {
        kind: "ClaimPrefab".into(),
        items: vec![(DRAGON_COIN.into(), 5)],
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    let content = Arc::unwrap_or_clone(tables::placeholder());
    let prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([boost]));
    let mut content = content
        .with_items(ItemCatalog::from_items(items))
        .with_prefabs(prefabs);
    content.claims = Claims::from_claims([("zq_coins".to_owned(), coins)]);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let stack = [libretrv_world::ItemStack::new(DOUBLER, 1)];
    f.host
        .grant_items(&mut f.store, Actor::server(), "test", alice, &stack, "test")
        .unwrap();
    let inventory = f.host.registry.inventory(SessionId(1)).unwrap();
    let used = inventory
        .items()
        .find(|(.., slot)| slot.item.prefab == DOUBLER);
    let used = used.unwrap().2.item.id.0 as i64;
    drain(&mut to_alice);
    f.host.use_box(&mut f.store, SessionId(1), used, 7);
    let (added, _) = f1_changes(&drain(&mut to_alice), 41);
    let [(effect, path, ..)] = added.as_slice() else {
        panic!("{} effects added", added.len());
    };
    assert_eq!(path, BOOST);

    // Each claim: the coins held after it, its receipts, and the counts told, each an effect RPC
    // of the effect on the own entity after the give's update (0x39A's index 461, the float and
    // the closing 00).
    let claim = |f: &mut Fixture, to: &mut OutboxReader| {
        let key = ["zq_coins".to_owned()];
        let gave = (f.host).give_claim(&mut f.store, alice, &key, Claiming::Items, &[]);
        f.host.tell_gave(alice, gave.unwrap());
        let told = drain(to);
        let rpcs = (told.iter().enumerate())
            .filter_map(|(at, message)| Some((at, wire::WorldNetEvent::from_raw(message).ok()?)))
            .filter(|(_, event)| event.event_name == "ReceiveEffectRPC");
        let counts: Vec<(u64, Vec<Param>)> = rpcs
            .map(|(at, event)| {
                assert!(at > 0, "the count goes after the give's update");
                assert_eq!((event.entity_id, event.event_constant), (41, Some(129)));
                let params = net_event::parse_params(&event.params.bytes).unwrap();
                let [
                    Param::Int64(effect),
                    rpc,
                    Param::Int(461),
                    Param::Text(payload),
                ] = params.as_slice()
                else {
                    panic!("{params:?}");
                };
                assert_eq!(rpc, &Param::text("SetQuantityGained"));
                let (last, list) = payload.expose().split_last().unwrap();
                assert_eq!(*last, 0x00);
                (*effect as u64, net_event::parse_params(list).unwrap())
            })
            .collect();
        let ended = f1_changes(&told, 41).1;
        (held(f, alice, DRAGON_COIN), receipts(&told), counts, ended)
    };
    let kept = |f: &mut Fixture, key: &str| {
        let profile = f.store.profile().load(alice).unwrap();
        let extra = profile.meta.and_then(|row| row.value.extra).unwrap();
        extra[key].clone()
    };
    let receipt = vec!["zq_coins".to_owned()];
    let told = |n: f32| vec![(*effect, vec![Param::F32(n)])];
    assert_eq!(
        claim(&mut f, &mut to_alice),
        (10, receipt.clone(), told(5.0), vec![])
    );
    assert_eq!(kept(&mut f, "coin_doublers"), serde_json::json!({BOOST: 5}));
    assert_eq!(
        claim(&mut f, &mut to_alice),
        (18, receipt.clone(), told(8.0), vec![*effect])
    );
    assert_eq!(kept(&mut f, "coin_doublers"), serde_json::json!({}));
    assert_eq!(kept(&mut f, "boosts"), serde_json::json!({}));
    assert_eq!(claim(&mut f, &mut to_alice), (23, receipt, vec![], vec![]));
}

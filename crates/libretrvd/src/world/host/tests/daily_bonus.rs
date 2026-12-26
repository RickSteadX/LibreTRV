//! The daily bonus.

use super::*;

/// A world entry shows the day's bonus, turning at 11:00 UTC, and a Patron gets it twice.
#[test]
fn entry_shows_daily_bonus() {
    use crate::world::content::{Catalog, Cost, EntryContext, PlayerBuilder, StoreData};
    use libretrv_content::tables::{DailyBonuses, ItemCatalog, ItemDef, Modifier};
    use libretrv_entity::{Body, Change, EntityBuilder, EntityView, Obj, UpdateView, Val};

    let row = |stat, amount| Modifier {
        stat,
        op: libretrv_world::stats::op::ADD,
        amount,
        label: String::new(),
        flags: 51,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let items = ItemCatalog::from_items(vec![ItemDef::new("item/zq_ore")]);
    let mut content = Arc::unwrap_or_clone(tables::placeholder()).with_items(items);
    let days = [(2, vec![row(33, 10.0)]), (3, vec![row(34, 50.0)])];
    content.daily_bonus = DailyBonuses {
        stats: days.into(),
        ..DailyBonuses::default()
    };
    // The captured service, on Sunday, with three Patron levels at 2.0.
    const SERVICE: u64 = 7;
    let level = Val::Obj(Obj::new().with(0, Val::F32(2.0)));
    let mut captured = Body::new(protocol::DAILY_BONUS_SERVICE).unwrap();
    captured.set(0, Val::Int(6)).unwrap();
    captured.set(4, Val::List(vec![level; 3])).unwrap();
    let mut service = EntityBuilder::new(0x36, 7);
    service.push_raw(protocol::DAILY_BONUS_SERVICE, captured.encode());
    let entry = HubEntry::synthetic(None).unwrap();
    let entry = entry.with_sent_service(SERVICE, service.assemble().into());
    let content = Arc::new(content);
    let mut f = Fixture::start_with_content(None, Arc::new(entry), None, FIRST_ID, content);
    let classes = class_page();
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog.clone()));
    // Wednesday 2026-11-04 12:00 UTC.
    const WEDNESDAY: i64 = 1_793_793_600_000;
    f.host.registry.set_wall_clock(Instant::now(), WEDNESDAY);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);

    let profile = f.host.own_profile(&mut f.store, SessionId(1)).unwrap();
    let mut at = EntryContext::new(f.hub.0, "hub", WorldKind::Hub, alice.0, 9, 41, [0; 3]);
    at = at.with_profile(profile, Vec::new());
    at.weekday = Some(f.host.weekday());
    let loaded = f.host.entry.player_loaded_messages(&at);
    let service = wire::WorldServiceState::from_raw(&loaded[0]).unwrap();
    let service = EntityView::parse(&service.entity).unwrap();
    let day = service.component(protocol::DAILY_BONUS_SERVICE).unwrap();
    assert_eq!(day.get(0, 0), Some(Val::Int(2)));
    assert!(matches!(day.get(0, 4), Some(Val::List(levels)) if levels.len() == 3));
    let own = loaded
        .iter()
        .position(|message| message.type_id == wire::WorldLocalPlayerLoaded::TYPE_ID);
    // What opens the Welcome screen on it once her client has loaded.
    let bonus = wire::WorldNetEvent::from_raw(&protocol::login_bonus(41)).unwrap();
    let bonus = (
        bonus.event_name.as_str(),
        bonus.event_constant,
        bonus.entity_id,
    );
    assert_eq!(bonus, ("OnLoginBonus", Some(109), 41));
    // The day's rows, (stat, amount), labelled `dailybonusstats`.
    let rows = |entries: Vec<Val>| -> Vec<(i64, f32)> {
        let rows = entries.into_iter().filter_map(|entry| match entry {
            Val::Obj(row) => Some(row),
            _ => None,
        });
        let rows = rows.filter(|row| row.get(0, 3) == Some(&Val::Str("dailybonusstats".into())));
        let rows = rows.filter_map(|row| match (row.get(0, 0), row.get(0, 2)) {
            (Some(Val::Int(stat)), Some(Val::F32(amount))) => Some((*stat, *amount)),
            _ => None,
        });
        rows.collect()
    };
    let blob = loaded[own.unwrap()]
        .field(2)
        .unwrap()
        .value
        .as_bytes()
        .unwrap();
    let stats = EntityView::parse(blob).unwrap();
    let Some(Val::Map(entries)) = stats.component(0x0E).unwrap().get(0, 1) else {
        panic!("no modifiers");
    };
    assert_eq!(
        rows(entries.into_iter().map(|(_, row)| row).collect()),
        [(33, 10.0)]
    );

    // Her own 0x0E's rows as her updates add them.
    let told = |reader: &mut OutboxReader| {
        let updates = drain(reader).into_iter();
        let updates = updates.filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
        let added = updates.flat_map(|message| {
            let run = message.field(1).unwrap().value.as_bytes().unwrap().to_vec();
            let view = UpdateView::parse(&run).unwrap();
            let stats = view.component(0x0E).and_then(|stats| stats.patch(0, 1));
            let entries = stats.map(|patch| patch.entries).unwrap_or_default();
            let added = entries.into_iter().filter_map(|(_, change)| match change {
                Change::Replace(row) => Some(row),
                _ => None,
            });
            added.collect::<Vec<_>>()
        });
        rows(added.collect())
    };
    let pass = catalog.product("TROVE_PATRON_30").unwrap();
    let admin = Cost::Admin(Actor::Admin { uid: 1, pid: 1 });
    f.host
        .grant_product(&mut f.store, alice, pass, admin)
        .unwrap();
    assert_eq!(told(&mut to_alice), [(33, 20.0)]);

    // Thursday 10:00 is still Wednesday's game day; 11:00 is Thursday's.
    let later = |f: &mut Fixture, hours: i64| {
        let now = Instant::now();
        f.host
            .registry
            .set_wall_clock(now, WEDNESDAY + hours * 3_600_000);
        f.host.think(&mut f.store, now);
        f.host.weekday()
    };
    assert_eq!(later(&mut f, 22), 2);
    assert_eq!(told(&mut to_alice), []);
    assert_eq!(later(&mut f, 23), 3);
    assert_eq!(told(&mut to_alice), [(34, 100.0)]);
}

/// A new player's first day waits at the entry and pays when its window opens.
#[test]
fn first_day_pays_at_window() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use libretrv_content::tables::{Claim, Claims, LoginSchedule};
    use libretrv_entity::{Change, EntityView, ObjectBuilder, UpdateView, Val};

    let mut object = ObjectBuilder::new("claimpoints").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    let day = Claim {
        kind: "ClaimPoints".into(),
        points: 1_000,
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    content.claims = Claims::from_claims([("zq_day_1".to_owned(), day)]);
    content.new_player = Some(LoginSchedule {
        enabled: true,
        id: 0,
        days: (1..=7).map(|n| format!("zq_day_{n}")).collect(),
        patron: (1..=7).map(|n| format!("zq_day_patron_{n}")).collect(),
    });
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let content = f.host.registry().content();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(classes, StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    // Wednesday 2026-11-04 12:00 UTC.
    const WEDNESDAY: i64 = 1_793_793_600_000;
    f.host.registry.set_wall_clock(Instant::now(), WEDNESDAY);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);

    // The entry's one schedule entry, fields 0 to 3: unlocked, seen, claimed, the schedule.
    let fields = |days: Option<Val>| -> Option<Vec<Val>> {
        let Some(Val::List(entries)) = days else {
            return None;
        };
        let [Val::Obj(entry)] = &entries[..] else {
            return None;
        };
        (0..4).map(|num| entry.get(0, num).cloned()).collect()
    };
    let profile = f.host.own_profile(&mut f.store, SessionId(1)).unwrap();
    let ids = OwnIds {
        entity: 41,
        embedded: Vec::new(),
    };
    let blob = f.host.entry.players().own(&profile, &ids, 7).unwrap();
    let entity = EntityView::parse(&blob).unwrap();
    let days = entity.component(protocol::LOGIN_REWARDS_COMPONENT).unwrap();
    let wanted = [0, -1, -1, 0].map(Val::Int);
    assert_eq!(fields(days.get(0, 0)), Some(wanted.to_vec()));
    assert_eq!(days.get(0, 1), Some(Val::Bool(true)));

    fn parse(message: &RawMessage) -> UpdateView<'_> {
        UpdateView::parse(message.field(1).unwrap().value.as_bytes().unwrap()).unwrap()
    }
    drain(&mut to_alice);
    f.host.login_rewards(&mut f.store, SessionId(1), true);
    let frames = drain_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("one frame, not {}", frames.len());
    };
    let [goods, last] = &frame[..] else {
        panic!("the goods and the days");
    };
    let goods = parse(goods);
    let cubits = goods.component(protocol::STORE_COMPONENT).unwrap();
    assert_eq!(cubits.get(0, 1), Some(Val::Int(1_000)));
    let last = parse(last);
    let days = last.component(protocol::LOGIN_REWARDS_COMPONENT).unwrap();
    let wanted = [0, 0, 0, 0].map(Val::Int);
    assert_eq!(fields(days.get(0, 0)), Some(wanted.to_vec()));
    let claims = last.component(protocol::CLAIMS_COMPONENT).unwrap();
    let added = claims.patch(0, 0).unwrap().entries;
    let added: Vec<_> = (added.into_iter())
        .filter_map(|(_, change)| match change {
            Change::Replace(Val::Obj(element)) => match element.get(0, 1)? {
                Val::Obj(claim) => Some((claim.get(0, 10)?.clone(), claim.get(0, 2)?.clone())),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(added, [(Val::Str("zq_day_1".into()), Val::Int(2))]);

    // Thursday 11:00 UTC: a new game day, and day 2 unlocks.
    let thursday = WEDNESDAY + 23 * 3_600_000;
    f.host.registry.set_wall_clock(Instant::now(), thursday);
    f.host.login_rewards(&mut f.store, SessionId(1), false);
    let told = drain(&mut to_alice);
    let days = told.iter().find_map(|message| {
        let update = parse(message);
        fields(
            update
                .component(protocol::LOGIN_REWARDS_COMPONENT)?
                .get(0, 0),
        )
    });
    assert_eq!(days, Some([1, 0, 0, 0].map(Val::Int).to_vec()));
}

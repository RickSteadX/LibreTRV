//! The event calendar in a world host: the week's bonuses on the Daily Bonus, the Star Bar and
//! the registry's switches, and an invasion in an Elite world.

use std::collections::BTreeSet;

use libretrv_content::tables::{DailyBonuses, Modifier};
use libretrv_entity::{Body, EntityBuilder, EntityView, Val};

use super::*;
use crate::world::content::calendar_testing::at;
use crate::world::content::{Bonus, Calendar, CalendarData, EntryContext};

const HOUR: i64 = 3_600_000;

fn row(stat: i64, amount: f32) -> Modifier {
    Modifier {
        stat,
        op: libretrv_world::stats::op::ADD,
        amount,
        label: String::new(),
        flags: 51,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    }
}

/// A Bonus Week, a Bonus XP and an Extra Jump week, as `world.bonuses` turns them on. Every
/// day's rows hold +10 Jump (and no experience row, seen tf), and the service's f3 is true.
/// The Star Bar's factor is 2.0 and an objective's experience twice. The registry's Double
/// Ore, Double Piñata and free listing are on. None without them.
#[test]
fn weekly_bonuses_apply() {
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let days = [(2, vec![row(33, 10.0)]), (3, vec![row(34, 50.0)])];
    content.daily_bonus = DailyBonuses {
        stats: days.into(),
        ..DailyBonuses::default()
    };
    // The captured Daily Bonus service, on Sunday.
    const SERVICE: u64 = 7;
    let mut captured = Body::new(protocol::DAILY_BONUS_SERVICE).unwrap();
    captured.set(0, Val::Int(6)).unwrap();
    let mut service = EntityBuilder::new(0x36, 7);
    service.push_raw(protocol::DAILY_BONUS_SERVICE, captured.encode());
    let entry = HubEntry::synthetic(None).unwrap();
    let entry = entry.with_sent_service(SERVICE, service.assemble().into());
    let bonuses = [
        Bonus::BonusWeek,
        Bonus::BonusXp,
        Bonus::ExtraJump,
        Bonus::DoubleStarBar,
        Bonus::DoubleOre,
        Bonus::DoublePinata,
        Bonus::FreeListing,
    ];
    let calendar = Calendar::new(CalendarData::builtin(), false, Vec::new(), bonuses.into());
    let grounds = AdventureGrounds {
        calendar: Arc::new(calendar),
        ..AdventureGrounds::blank()
    };
    let content = Arc::new(content);
    let mut f =
        Fixture::start_with_grounds(None, Arc::new(entry), None, FIRST_ID, content, grounds);
    // Wednesday 2026-11-04 12:00 UTC.
    f.host
        .registry
        .set_wall_clock(Instant::now(), at(2026, 11, 4) + HOUR);
    let alice = f.account("Alice");
    let _joined = f.join(1, alice, 41);

    // Every day's rows, the week's two after them, labelled `dailybonusstats`.
    let day = f.host.bonus_day();
    let rows: Vec<(i64, i64, f32)> = (f.host.daily_bonus_stats(day, false).iter())
        .map(|row| (row.stat, row.op, row.amount))
        .collect();
    assert_eq!(rows, [(33, 1, 10.0), (34, 1, 50.0), (9, 1, 10.0)]);
    // The entry's service: Wednesday, every day's bonus on.
    let profile = f.host.own_profile(&mut f.store, SessionId(1)).unwrap();
    let mut context = EntryContext::new(f.hub.0, "hub", WorldKind::Hub, alice.0, 9, 41, [0; 3]);
    context = context.with_profile(profile, Vec::new());
    context.weekday = Some(f.host.bonus_shown_day());
    let loaded = f.host.entry.player_loaded_messages(&context);
    let service = wire::WorldServiceState::from_raw(&loaded[0]).unwrap();
    let service = EntityView::parse(&service.entity).unwrap();
    let shown = service.component(protocol::DAILY_BONUS_SERVICE).unwrap();
    assert_eq!(
        (shown.get(0, 0), shown.get(0, 3)),
        (Some(Val::Int(2)), Some(Val::Bool(true)))
    );
    // The Star Bar's factor and the registry's switches.
    if let Some(bar) = f.host.star_bar_shown(SessionId(1)) {
        assert!(bar.doubled);
    }
    let doubled = protocol::StarBarShown {
        doubled: f.host.bonus_on(Bonus::DoubleStarBar),
        ..protocol::StarBarShown::default()
    };
    let body = protocol::star_bar_body(&doubled).unwrap().encode();
    let body = libretrv_entity::ComponentView::parse(protocol::STAR_BAR_COMPONENT, &body).unwrap();
    assert_eq!(body.get(0, 4), Some(Val::F32(2.0)));
    let on = f.host.registry.bonuses();
    assert!(on.double_ore && on.double_pinata && on.free_listing && on.bonus_xp);
    let gained = |f: &mut Fixture| {
        let told = f.host.registry.grant_experience(SessionId(1), 60.0);
        let told = told.iter().filter_map(|out| match &out.event {
            libretrv_world::WorldEvent::ExperienceGained { amount, .. } => Some(*amount),
            _ => None,
        });
        told.sum::<u32>()
    };
    let doubled = gained(&mut f);

    // Without them: Wednesday's own row, the captured f3.
    let plain = Calendar::new(CalendarData::builtin(), false, Vec::new(), BTreeSet::new());
    f.host.set_calendar(Arc::new(plain));
    f.host.think(&mut f.store, Instant::now());
    let rows = f.host.daily_bonus_stats(f.host.bonus_day(), false);
    assert_eq!(rows.iter().map(|row| row.stat).collect::<Vec<_>>(), [33]);
    assert_eq!(f.host.bonus_shown_day(), 2);
    assert_eq!(
        f.host.registry.bonuses(),
        libretrv_world::Bonuses::default()
    );
    let plain = gained(&mut f);
    assert!(plain > 0 && doubled == 2 * plain, "{doubled} then {plain}");
}

/// In Turkeytopia's fortnight the registry rolls November's rows (data/events.yaml `loot`) for
/// each looter of a kill or a chest. Over 40,000 looters: a Plumed Chest about 1 time in 100
/// and a Turkeytopia Mystery Box about 3 in 1,000. The day after it ends, none.
#[test]
fn turkeytopia_boxes_drop() {
    use libretrv_world::loot_tags::{LootTags, RollAt};
    let calendar = Calendar::new(CalendarData::builtin(), true, Vec::new(), BTreeSet::new());
    let grounds = AdventureGrounds {
        calendar: Arc::new(calendar),
        ..AdventureGrounds::blank()
    };
    let entry = Arc::new(HubEntry::synthetic(None).unwrap());
    let content = tables::placeholder();
    let mut f = Fixture::start_with_grounds(None, entry, None, FIRST_ID, content, grounds);
    // Tuesday 2026-11-24 12:00 UTC, a week into it.
    let start = Instant::now();
    f.host
        .registry
        .set_wall_clock(start, at(2026, 11, 24) + HOUR);
    f.host.think(&mut f.store, start);
    let rows = f.host.registry.holiday_loot().to_vec();
    let content = Arc::clone(f.host.registry.content());
    let mut got = std::collections::BTreeMap::<String, u32>::new();
    for seed in 0..40_000 {
        let drawn = LootTags::roll_each(&rows, RollAt::new(0, 8), seed, &content);
        for item in drawn.items {
            *got.entry(item.prefab).or_default() += item.count;
        }
    }
    let plumed = got.remove("item/lootbox/event/november2023").unwrap_or(0);
    let mystery = got.remove("item/lootbox/holiday/thanksgiving").unwrap_or(0);
    assert!((300..=500).contains(&plumed), "{plumed} Plumed Chests");
    assert!((80..=160).contains(&mystery), "{mystery} Mystery Boxes");
    assert!(got.is_empty(), "{got:?}");
    // Wednesday 2026-12-02: over.
    f.host
        .registry
        .set_wall_clock(start, at(2026, 12, 2) + HOUR);
    f.host.think(&mut f.store, start + Duration::from_secs(1));
    assert!(f.host.registry.holiday_loot().is_empty());
}

/// In Turkeytopia's month a joining player wears the fall's effect, and an Elite world made then
/// runs the turkey invasion. In a Fast Invasions week, every 150 s each player's world is told
/// `WillSpawnInvader` on the invasion service with a point 27 to 42 blocks from it. A turkey
/// tagged `invader` is born there 4 s later.
#[test]
fn elite_invasion_warns_players() {
    use libretrv_content::tables::{BARE_EFFECT_COMPONENT, EffectDetail, Prefabs};
    // The hub's invasion service, its 0x18A the hub's form.
    const SERVICE: u64 = 41;
    let mut service = EntityBuilder::new(0x36, SERVICE.cast_signed());
    service.push_raw(
        protocol::INVASION_COMPONENT,
        protocol::invasion_body("", 600.0),
    );
    let entry = HubEntry::synthetic(None).unwrap();
    let entry = entry.with_sent_service(SERVICE, service.assemble().into());
    let calendar = Calendar::new(
        CalendarData::builtin(),
        true,
        Vec::new(),
        [Bonus::FastInvasions].into(),
    );
    let grounds = AdventureGrounds {
        calendar: Arc::new(calendar),
        ..AdventureGrounds::blank()
    };
    let fall = "effects/seasonal_fall";
    let components = vec![BARE_EFFECT_COMPONENT, 0x2C];
    let bare = super::effect_prefab(fall, components, -1.0, EffectDetail::Bare);
    let mut content = (*tables::placeholder()).clone();
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([bare]));
    let content = Arc::new(content);
    let mut f =
        Fixture::start_with_grounds(None, Arc::new(entry), None, FIRST_ID, content, grounds);
    let start = Instant::now();
    f.host
        .registry
        .set_wall_clock(start, at(2026, 11, 26) + HOUR);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let elite = libretrv_world::worlds::ZoneLevel::new(2).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, elite, Some(42));
    f.hub = hosted.unwrap().world.id;
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.think(&mut f.store, start);
    assert!(f.host.registry.invaded(f.hub));
    let instance = f.host.registry.instance(f.hub).unwrap();
    let worn: Vec<&str> = (instance.effects().on(libretrv_world::EntityId(41)))
        .map(|effect| effect.prefab.as_str())
        .collect();
    assert_eq!(worn, [fall], "the season's effect");
    let feet = f
        .host
        .registry
        .instance(f.hub)
        .unwrap()
        .player(SessionId(1))
        .unwrap()
        .position;
    drain(&mut to_alice);

    // Nothing before its time; at 150 s the warning.
    f.host.think(&mut f.store, start + Duration::from_secs(149));
    let warned = |told: &[RawMessage]| -> Vec<(u64, Vec<Param>)> {
        let events = told
            .iter()
            .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok());
        let events = events.filter(|event| event.event_name == "WillSpawnInvader");
        let events = events.map(|event| {
            let params = net_event::parse_params(&event.params.bytes).unwrap();
            (event.entity_id, params)
        });
        events.collect()
    };
    assert!(warned(&drain(&mut to_alice)).is_empty());
    f.host.think(&mut f.store, start + Duration::from_secs(150));
    let told = warned(&drain(&mut to_alice));
    let [(actor, params)] = told.as_slice() else {
        panic!("one warning: {told:?}");
    };
    let [Param::Vec3f(point)] = params.as_slice() else {
        panic!("a point: {params:?}");
    };
    assert_eq!(*actor, SERVICE);
    let reach = (point[0] - feet.x).hypot(point[2] - feet.z);
    assert!((26.0..=43.0).contains(&reach), "{reach} blocks away");

    // 4 s later the turkey, tagged, born where it was told.
    f.host.think(&mut f.store, start + Duration::from_secs(154));
    let told = drain(&mut to_alice);
    let asset = |m: &RawMessage| wire::WorldSpawnEntity::from_raw(m).ok()?.asset_path;
    assert!(
        told.iter()
            .any(|m| asset(m).as_deref() == Some("npc/turkey"))
    );
    let invaders = |f: &Fixture| -> Vec<u64> {
        let instance = f.host.registry.instance(f.hub).unwrap();
        let tag = |tag: &String| tag == libretrv_world::invasions::INVADER_TAG;
        let invaders = instance.mobs().filter(|mob| mob.tags.iter().any(tag));
        invaders.map(|mob| mob.entity.0).collect()
    };
    let turkey = invaders(&f);
    assert_eq!(turkey.len(), 1);

    // A load test keeps invasions out: the turkey goes, and none is warned of. After it they come
    // again, 150 s on.
    f.host.hold_invasions(f.hub, true);
    assert!(invaders(&f).is_empty());
    let gone = drain(&mut to_alice);
    let gone = gone.iter().find_map(crate::reading::parse_object_despawn);
    assert_eq!(gone, Some(turkey[0]));
    for s in [160, 300, 450] {
        f.host.think(&mut f.store, start + Duration::from_secs(s));
    }
    assert!(warned(&drain(&mut to_alice)).is_empty());
    f.host.hold_invasions(f.hub, false);
    f.host.think(&mut f.store, start + Duration::from_secs(460));
    assert!(f.host.registry.invaded(f.hub));
    f.host.think(&mut f.store, start + Duration::from_secs(610));
    assert_eq!(warned(&drain(&mut to_alice)).len(), 1);
}

/// With no event's invasion on (the calendar off), an Elite world runs none, and an Uber world
/// runs the standard one. Every 300 s each living player's world is told `WillSpawnInvader` with
/// a point 27 to 42 blocks from it. A Shadow Giant tagged `invader` is born there 4 s later.
#[test]
fn uber_world_summons_shadow_giant() {
    use libretrv_world::worlds::ZoneLevel;
    const SERVICE: u64 = 41;
    const GIANT: &str = "npc/giant_shadow";
    let mut service = EntityBuilder::new(0x36, SERVICE.cast_signed());
    service.push_raw(
        protocol::INVASION_COMPONENT,
        protocol::invasion_body("", 600.0),
    );
    let entry = HubEntry::synthetic(None).unwrap();
    let entry = entry.with_sent_service(SERVICE, service.assemble().into());
    let calendar = Calendar::new(CalendarData::builtin(), false, Vec::new(), BTreeSet::new());
    let grounds = AdventureGrounds {
        calendar: Arc::new(calendar),
        ..AdventureGrounds::blank()
    };
    let content = tables::placeholder();
    let mut f =
        Fixture::start_with_grounds(None, Arc::new(entry), None, FIRST_ID, content, grounds);
    let start = Instant::now();
    f.host
        .registry
        .set_wall_clock(start, at(2026, 11, 26) + HOUR);
    let admin = Actor::Admin { uid: 1, pid: 1 };
    let elite = ZoneLevel::new(2).unwrap();
    let elite = f
        .host
        .create_tier_world(&mut f.store, admin, elite, Some(7));
    let elite = elite.unwrap().world.id;
    f.host.think(&mut f.store, start);
    assert!(
        !f.host.registry.invaded(elite),
        "no event, no Elite invasion"
    );
    let uber = ZoneLevel::new(4).unwrap();
    let hosted = f
        .host
        .create_tier_world(&mut f.store, admin, uber, Some(42));
    f.hub = hosted.unwrap().world.id;
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.think(&mut f.store, start);
    assert!(f.host.registry.invaded(f.hub));
    let feet = (f.host.registry.instance(f.hub).unwrap())
        .player(SessionId(1))
        .unwrap()
        .position;
    drain(&mut to_alice);

    let warned = |told: &[RawMessage]| -> Vec<(u64, Vec<Param>)> {
        let events = told
            .iter()
            .filter_map(|m| wire::WorldNetEvent::from_raw(m).ok());
        let events = events.filter(|event| event.event_name == "WillSpawnInvader");
        let events = events.map(|event| {
            let params = net_event::parse_params(&event.params.bytes).unwrap();
            (event.entity_id, params)
        });
        events.collect()
    };
    f.host.think(&mut f.store, start + Duration::from_secs(299));
    assert!(warned(&drain(&mut to_alice)).is_empty());
    f.host.think(&mut f.store, start + Duration::from_secs(300));
    let told = warned(&drain(&mut to_alice));
    let [(actor, params)] = told.as_slice() else {
        panic!("one warning: {told:?}");
    };
    let [Param::Vec3f(point)] = params.as_slice() else {
        panic!("a point: {params:?}");
    };
    assert_eq!(*actor, SERVICE);
    let reach = (point[0] - feet.x).hypot(point[2] - feet.z);
    assert!((26.0..=43.0).contains(&reach), "{reach} blocks away");

    f.host.think(&mut f.store, start + Duration::from_secs(304));
    let told = drain(&mut to_alice);
    let asset = |m: &RawMessage| wire::WorldSpawnEntity::from_raw(m).ok()?.asset_path;
    assert!(told.iter().any(|m| asset(m).as_deref() == Some(GIANT)));
    let instance = f.host.registry.instance(f.hub).unwrap();
    let giants: Vec<_> = (instance.mobs())
        .filter(|mob| {
            mob.tags
                .iter()
                .any(|tag| tag == libretrv_world::invasions::INVADER_TAG)
        })
        .collect();
    assert_eq!(giants.len(), 1);
}

/// Corruxion's visit (data/events.yaml `visits`) reaches a player online: at its Saturday's 11:00
/// UTC the player in the hub wears its visibility effect beside the season's, and at the next
/// day's turn it is taken off.
#[test]
fn visit_effect_toggles_at_turn() {
    use libretrv_content::tables::{BARE_EFFECT_COMPONENT, EffectDetail, Prefabs};
    let (fall, visit) = (
        "effects/seasonal_fall",
        "effects/effect_visibility_dragonchaos",
    );
    let bare = |path| {
        let components = vec![BARE_EFFECT_COMPONENT, 0x2C];
        super::effect_prefab(path, components, -1.0, EffectDetail::Bare)
    };
    let mut content = (*tables::placeholder()).clone();
    let prefabs = content
        .prefabs
        .iter()
        .cloned()
        .chain([bare(fall), bare(visit)]);
    content.prefabs = Prefabs::from_prefabs(prefabs);
    let calendar = Calendar::new(CalendarData::builtin(), true, Vec::new(), BTreeSet::new());
    let grounds = AdventureGrounds {
        calendar: Arc::new(calendar),
        ..AdventureGrounds::blank()
    };
    let entry = Arc::new(HubEntry::synthetic(None).unwrap());
    let content = Arc::new(content);
    let mut f = Fixture::start_with_grounds(None, entry, None, FIRST_ID, content, grounds);
    let start = Instant::now();
    (f.host.registry).set_wall_clock(start, at(2026, 11, 28) - HOUR);
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let worn = |f: &Fixture| -> Vec<String> {
        let instance = f.host.registry.instance(f.hub).unwrap();
        let worn = instance.effects().on(libretrv_world::EntityId(41));
        let mut worn: Vec<String> = worn.map(|effect| effect.prefab.clone()).collect();
        worn.sort();
        worn
    };
    assert_eq!(worn(&f), [fall]);
    f.host
        .think(&mut f.store, start + Duration::from_secs(3_601));
    assert_eq!(worn(&f), [visit, fall]);
    assert!(!drain(&mut to_alice).is_empty(), "the effect told");
    f.host
        .think(&mut f.store, start + Duration::from_secs(3_601 + 86_400));
    assert_eq!(worn(&f), [fall]);
}

/// With the install `TRV_INSTALL` names, the calendar's effects read as its prefabs. A player
/// joining on Saturday 2026-12-12 wears the winter's, Saturday's and the week's featured biome's
/// effects. So the titles merchants' gates show Markos Ybarra and not Stampy, as the client tests
/// them. Saturday's RenewUs quest recipe asks what it holds (Thursday's not). At Sunday's turn
/// the player, still online, wears Sunday's effect in Saturday's place.
#[test]
fn day_effects_open_merchants() {
    use libretrv_content::tables::{RecipeItem, Requirement, interaction_requirements};
    use libretrv_world::{CraftRequest, ItemStack};
    const STATION: &str = "placeable/crafting/events/community_donation_drive_station_interactable";
    const DONATION: &str = "recipe_community_donation_item_crafting_events_nov2021_turkey_coin";
    const COIN: &str = "item/crafting/events/nov2021_turkey_coin";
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
    let content = tables::from_install(&root).expect("the content loads");
    let calendar = Calendar::new(CalendarData::builtin(), true, Vec::new(), BTreeSet::new());
    let grounds = AdventureGrounds {
        calendar: Arc::new(calendar),
        ..AdventureGrounds::blank()
    };
    let entry = Arc::new(HubEntry::synthetic(None).unwrap());
    let world = Arc::clone(&content);
    let mut f = Fixture::start_with_grounds(None, entry, None, FIRST_ID, world, grounds);
    let start = Instant::now();
    (f.host.registry).set_wall_clock(start, at(2026, 12, 12) + HOUR);
    let alice = f.account("Alice");
    let _joined = f.join(1, alice, 41);
    let worn = |f: &Fixture, entity: u64| -> Vec<String> {
        let instance = f.host.registry.instance(f.hub).unwrap();
        let worn = instance.effects().on(libretrv_world::EntityId(entity));
        worn.map(|effect| effect.prefab.clone()).collect()
    };
    let saturday = worn(&f, 41);
    for path in [
        "effects/seasonal_winter",
        "effects/event_saturday",
        "effects/event_ann_fae",
    ] {
        assert!(
            saturday.iter().any(|worn| worn == path),
            "{path}: {saturday:?}"
        );
    }
    let (lacks, never) = (|_: &RecipeItem| None::<bool>, |_: &str| false);
    let meets = |f: &Fixture, session: u64, gate: &[Requirement]| {
        let tests = (&lacks as _, &never as _, &never as _);
        f.host.registry.meets(SessionId(session), gate, tests, 0)
    };
    let gate = |path: &str| interaction_requirements(&install, path).unwrap();
    assert!(meets(&f, 1, &gate("npc/merchant_hub_titles_weekend")));
    assert!(!meets(&f, 1, &gate("npc/merchant_hub_titles")));
    let asks = |id: &str| {
        vec![
            content
                .recipes
                .get(id)
                .unwrap()
                .requirement
                .clone()
                .unwrap(),
        ]
    };
    let quest = "recipe_item_crafting_events_january_renewus_quest_";
    assert!(meets(&f, 1, &asks(&format!("{quest}blocksdestroyed"))));
    assert!(!meets(&f, 1, &asks(&format!("{quest}basic"))));
    f.host
        .think(&mut f.store, start + Duration::from_secs(23 * 3_600));
    let sunday = worn(&f, 41);
    assert!(sunday.iter().any(|worn| worn == "effects/event_sunday"));
    assert!(!sunday.iter().any(|worn| worn == "effects/event_saturday"));

    // Friday 2026-11-20, in Turkeytopia.
    (f.host.registry).set_wall_clock(start, at(2026, 11, 20) + HOUR);
    let bob = f.account("Bob");
    let _joined = f.join(2, bob, 42);
    let drive = "effects/event/community_donation_drive_active";
    assert!(worn(&f, 42).iter().any(|worn| worn == drive));
    let station = content.stations.get(STATION).unwrap();
    assert!(meets(&f, 2, &Requirement::list(&station.requirement)));
    let coins = [ItemStack::new(COIN, 3)];
    let given = f
        .host
        .grant_items(&mut f.store, Actor::server(), "test", bob, &coins, "test");
    given.unwrap();
    let instance = f.host.registry.instance(f.hub).unwrap();
    let position = instance.player(SessionId(2)).unwrap().position;
    let unlocked = BTreeSet::new();
    let request = CraftRequest {
        recipe: DONATION,
        count: 1,
        station: Some((libretrv_world::EntityId(u64::MAX - 1), position, station)),
        unlocked: &unlocked,
        mastery: 0,
        lacks: &|_| None,
        completed: &|_| false,
        tagged: &|_| false,
        scheduled: &|id, _| id == "november2026_event_reward",
        host: &|_| None,
    };
    let now = Instant::now();
    assert_eq!(
        f.host.registry.begin_craft(SessionId(2), &request, now),
        Ok(1)
    );
    f.host.registry.tick(now + Duration::from_secs(2));
    let held = f.host.registry.inventory(SessionId(2)).unwrap();
    assert_eq!(held.count_of(COIN), 2);
    assert!(
        held.items()
            .all(|(.., slot)| !slot.item.prefab.contains("community_donation")),
        "a donation is used up"
    );

    // Saturday 2026-12-05, after it: the station refuses.
    (f.host.registry).set_wall_clock(start, at(2026, 12, 5) + HOUR);
    let carol = f.account("Carol");
    let _joined = f.join(3, carol, 43);
    assert!(!worn(&f, 43).iter().any(|worn| worn == drive));
    assert!(!meets(&f, 3, &Requirement::list(&station.requirement)));
}

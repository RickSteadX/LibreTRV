//! Class trials, the Class Boosts and the class list's sort through the world host (`progress`).

use super::*;
use crate::world::content::testing::{built, entry};
use libretrv_content::tables::{ExperienceCoin, ItemCatalog, ItemDef};
use libretrv_entity::{ComponentView, Val};
use libretrv_world::inventory::ContainerKind;
use libretrv_world::progress::Progress;
use libretrv_world::stats::OWNED_CLASS;

/// The Class Boost Lv 25 (FACT, 0x2E0 s1 f0 0, f4 25).
const BOOST: &str = "item/consumable/xp_level_25_set";

/// Every `GrantExperience` amount in `messages`.
fn granted(messages: &[RawMessage]) -> Vec<i64> {
    let events = messages
        .iter()
        .filter_map(|message| wire::WorldNetEvent::from_raw(message).ok());
    let grants = events.filter(|event| event.event_name == "GrantExperience");
    let amount =
        |event: wire::WorldNetEvent| match net_event::parse_params(&event.params.bytes).ok()?[..] {
            [Param::Int(amount)] => Some(amount),
            _ => None,
        };
    grants.filter_map(amount).collect()
}

/// A player owning the knight switches to the ice mage, which it does not own: a trial. Its 0x14
/// f4 leaves the ice mage unowned at level 1, the class's starter weapon comes, and its sheet
/// loses the owned class's bit. Experience takes it to level 4 and no further, the rest told as
/// `GrantExperience (0)`; a Class Boost is refused there and sets the knight to 25. The trial and
/// its level are kept over a relog, as is the class list's sort in 0x14 f13; the class granted,
/// the trial ends.
#[test]
fn a_trial_stops_at_level_4_and_a_boost_and_the_sort_are_kept() {
    let boost = ItemDef {
        category: "Items".into(),
        stackable: true,
        experience_coin: Some(ExperienceCoin {
            experience: 0,
            below_level: 25,
        }),
        ..ItemDef::new(BOOST)
    };
    let world = Arc::unwrap_or_clone(tables::placeholder())
        .with_items(ItemCatalog::from_items(vec![boost]));
    // Knights, gunslingers and ice mages; a new player owns the knight alone.
    let content = Arc::new(entry::hub(built::builder_of(&[0, 1, 6]), Some(0)));
    let mut f = Fixture::start_with_content(None, content, Some(0), FIRST_ID, Arc::new(world));
    let alice = f.account("Alice");
    let held = libretrv_store::ItemRow {
        container: ContainerKind::Adventure.index(),
        slot: 0,
        prefab: BOOST.into(),
        count: 1,
        data: None,
    };
    f.store.items().write(alice, &[held], &[]).unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let s = SessionId(1);
    let class = |f: &Fixture, wire| f.host.classes.class(wire).unwrap();
    let (knight, ice) = (class(&f, 0), class(&f, 6));
    let progress = |f: &Fixture, class| {
        let progress = f.host.registry().player_progress(s).unwrap();
        progress.get(&class).copied().unwrap_or_default()
    };
    let owned_bit = |f: &Fixture| f.host.registry().stats(s).unwrap().context() & OWNED_CLASS;
    let field = |f: &mut Fixture, n| {
        let profile = f.host.player_profile(&mut f.store, s).unwrap();
        let body = f.host.entry.class_progress(&profile).unwrap();
        ComponentView::parse(0x14, &body).unwrap().field(n)
    };
    let entry_of = |value: Option<Val>, class: usize| match value {
        Some(Val::List(entries)) => entries[class].clone(),
        other => panic!("{other:?}"),
    };
    let boost_item = |f: &Fixture| {
        let held = f.host.registry().inventory(s).unwrap();
        let found = held.items().find(|(.., slot)| slot.item.prefab == BOOST);
        found.map(|(.., slot)| slot.item.id.0 as i64)
    };
    assert_ne!(owned_bit(&f), 0);

    // The switch: a trial, at level 1, unowned in f4, the starter weapon in its slot.
    let switch = f.host.switch_class(&mut f.store, s, 6).unwrap();
    assert!(switch.changed && f.host.registry().on_trial(s));
    assert_eq!(entry_of(field(&mut f, 4), 6), Val::Int(0));
    assert_eq!(entry_of(field(&mut f, 4), 0), Val::Int(1));
    assert_eq!(entry_of(field(&mut f, 0), 6), Val::Int(1));
    assert_eq!(owned_bit(&f), 0);
    if let Some((kind, at, stack)) = f.host.starter_weapon(ice) {
        let held = f.host.registry().inventory(s).unwrap();
        let slot = held.container(kind).unwrap().get(at).unwrap();
        assert_eq!(slot.item.prefab, stack.prefab);
    }
    drain(&mut to_alice);

    // Experience stops at level 4: 180 counted, then nothing.
    let events = f.host.registry.grant_experience(s, 1.0e6);
    f.host.route_with_progress(&mut f.store, events);
    assert_eq!(progress(&f, ice), Progress::at(4, 0));
    assert_eq!(granted(&drain(&mut to_alice)), [20 + 40 + 120]);
    let events = f.host.registry.grant_experience(s, 1.0e6);
    f.host.route_with_progress(&mut f.store, events);
    assert_eq!(progress(&f, ice), Progress::at(4, 0));
    assert_eq!(granted(&drain(&mut to_alice)), [0]);

    // No Class Boost on a trial; on the knight it sets level 25.
    let item = boost_item(&f).unwrap();
    f.host.use_box(&mut f.store, s, item, 7);
    assert_eq!(drain(&mut to_alice), [protocol::cancel_interaction(41, 7)]);
    assert!(boost_item(&f).is_some());
    f.host.switch_class(&mut f.store, s, 0).unwrap();
    assert!(!f.host.registry().on_trial(s));
    assert_ne!(owned_bit(&f), 0);
    f.host.use_box(&mut f.store, s, item, 8);
    assert_eq!(progress(&f, knight), Progress::at(25, 0));
    assert!(boost_item(&f).is_none());

    // The sort and the trial, back at level 4 with no second weapon, kept over a relog.
    f.host.set_class_sort(&mut f.store, s, 1).unwrap();
    f.host.switch_class(&mut f.store, s, 6).unwrap();
    let weapons = |f: &Fixture| {
        let held = f.host.registry().inventory(s).unwrap();
        let class = held
            .items()
            .filter(|(kind, ..)| *kind == ContainerKind::Class);
        class.count()
    };
    let armed = weapons(&f);
    f.host.leave(&mut f.store, s);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    assert!(f.host.registry().on_trial(s));
    assert_eq!(f.host.active_class(s), Some(ice));
    assert_eq!(progress(&f, ice), Progress::at(4, 0));
    assert_eq!(weapons(&f), armed);
    assert_eq!(owned_bit(&f), 0);
    assert_eq!(field(&mut f, 13), Some(Val::Int(1)));
    assert_eq!(entry_of(field(&mut f, 4), 6), Val::Int(0));
    assert_eq!(entry_of(field(&mut f, 0), 6), Val::Int(4));

    // Granted, the class is owned and the trial over.
    let granted = f.host.registry.grant_class(&mut f.store, s, ice, &[]);
    let granted = granted.unwrap().expect("not owned before");
    f.host.route(granted.events, None);
    assert!(!f.host.registry().on_trial(s));
    assert_ne!(owned_bit(&f), 0);
    assert_eq!(entry_of(field(&mut f, 4), 6), Val::Int(1));
}

//! The flask and the emblems in it.

use super::*;

/// The vials of the flask tests, made up as the install's: a consuming self-cast at slot type 7
/// beside its charges (fuel 3, MaxFlasks) and a worn 0x322 of 5 s, `vial_basic` giving MaxFlasks
/// +8 and `vial_balanced` +5.
const VIAL_BASIC: &str = "collections/flask/vial_basic";
const VIAL_BALANCED: &str = "collections/flask/vial_balanced";
const FLASK_FIVE: &str = "abilities/equipment/equip_flask_cooldown_5";

/// A host whose content holds the two vials ([`VIAL_BASIC`]) and a Rejuvenation Station at
/// [`STATION`].
fn flask_fixture() -> Fixture {
    use crate::world::content::{COLLECTION_KINDS, Equippable, PlayerBuilder};
    use libretrv_content::tables::{
        AbilityUses, EffectDetail, Equip, FuelDef, FuelDefs, FuelMode, HealingParameters,
        ITEM_CHARGES_COMPONENT, ITEM_EFFECTS_USE, ItemCatalog, ItemCharges, ItemDef, ItemEffects,
        Modifier, Prefabs, Refiller, SELF_CAST_USE, SlotCooldown, Station, StationBook, UseKind,
        prefab_key,
    };
    const DRINK: &str = "abilities/equipment/use_flask_health_40";
    let vial = |path: &str| {
        let mut vial = free_cast(path, Some(7), &[DRINK]);
        vial.components = vec![SELF_CAST_USE, ITEM_CHARGES_COMPONENT, ITEM_EFFECTS_USE];
        if let UseKind::SelfCast(cast) = &mut vial.kind {
            (cast.state, cast.consumes) = ("drink".into(), true);
        }
        vial.charges = Some(ItemCharges {
            capacity: 1,
            capacity_stat: 16,
            removed_at_empty: false,
            full: String::new(),
            empty: String::new(),
            fuel: 3,
        });
        vial.worn_list = Some(ItemEffects {
            effects: vec![prefab_key(FLASK_FIVE)],
            casts: false,
        });
        vial
    };
    let mut content = (*tables::placeholder()).clone();
    let heal = EffectDetail::Heal {
        heal: HealingParameters {
            health_share: 0.4,
            ..HealingParameters::default()
        },
        resets_save: false,
    };
    let five = EffectDetail::SlotCooldown(SlotCooldown {
        seconds: 5.0,
        slots: vec![7],
    });
    let added = [
        effect_prefab(DRINK, vec![0x1D6], f32::MIN, heal),
        effect_prefab(FLASK_FIVE, vec![0x322], f32::MIN, five),
    ];
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(added));
    content.abilities = AbilityUses::from_uses([vial(VIAL_BASIC), vial(VIAL_BALANCED)])
        .with_readiness(&content.prefabs);
    assert!(content.abilities.drinkable(VIAL_BASIC) && content.abilities.drinkable(VIAL_BALANCED));
    let flask = FuelDef {
        max: 1e5,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: vec![2],
    };
    content.fuels = FuelDefs::from_defs([(3, flask)]);
    let max_flasks = |amount| Modifier {
        stat: 16,
        op: 1,
        amount,
        label: String::new(),
        flags: Modifier::DEFAULT_FLAGS,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let def = |path, amount| ItemDef {
        equip: Some(Equip {
            slot_type: 7,
            modifiers: vec![max_flasks(amount)],
            power_rank_key: 0,
            class: -1,
        }),
        ..ItemDef::new(path)
    };
    let mut items: Vec<ItemDef> = content.items.items.clone();
    items.extend([def(VIAL_BASIC, 8.0), def(VIAL_BALANCED, 5.0)]);
    content.items = Arc::new(ItemCatalog::from_items(items));
    let station = Station {
        refiller: Some(Refiller {
            slot_types: vec![7],
            health: true,
            energy: false,
        }),
        ..Station::default()
    };
    content.stations = StationBook::from_stations([(STATION.to_owned(), station)]);
    let vials = [VIAL_BASIC, VIAL_BALANCED].map(|path| Equippable {
        path: path.to_owned(),
        slot_type: Some(7),
    });
    let collections = COLLECTION_KINDS
        .iter()
        .map(|kind| {
            if kind.kind == 6 {
                vials.to_vec()
            } else {
                Vec::new()
            }
        })
        .collect();
    let players = PlayerBuilder::synthetic()
        .with_collections(collections)
        .with_charges(&content.abilities);
    let hub = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    Fixture::start_with_content(None, hub, None, FIRST_ID, Arc::new(content))
}

/// `session`'s player's Q on its basic vial at `at`, as the client sends a drink: the begin and the
/// end of `counter`, drained.
fn drink(f: &mut Fixture, session: u64, counter: i64, at: Instant) {
    use libretrv_world::abilities::AbilityInput;
    let bar = f.host.usable_bar(SessionId(session)).unwrap();
    let item = bar
        .into_iter()
        .find(|(held, _)| held == VIAL_BASIC)
        .unwrap()
        .1;
    push(f, begin(item, counter, VIAL_BASIC), at);
    let (path, until) = (VIAL_BASIC.to_owned(), None);
    push(
        f,
        AbilityInput::End {
            counter,
            path,
            until,
        },
        at,
    );
    f.host.drain_inbox(&mut f.store, SessionId(session));
}

/// Q drinks the chosen flask, quick presses each drink, the count is kept over a rejoin and a
/// station fills it; another vial's choice greys Q for its 5 s, and so does a class switch
/// ([`flask_fixture`]).
#[test]
fn flask_drinks_and_refills() {
    use libretrv_content::tables::ITEM_CHARGES_COMPONENT;
    use libretrv_entity::{Body, Change, ComponentView, Val};

    const BALANCED: &str = VIAL_BALANCED;
    let mut f = flask_fixture();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.own_all(alice);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let pool = |f: &Fixture| {
        let pools = f.host.registry().fuel(SessionId(1));
        pools
            .into_iter()
            .find(|(kind, _)| *kind == 3)
            .unwrap()
            .1
            .amount
    };
    // A new player's flask is full: MaxFlasks 8, the chosen vial's.
    assert!((pool(&f) - 8.0).abs() < f32::EPSILON);
    let charges = |shown: i64| {
        let mut body = Body::new(ITEM_CHARGES_COMPONENT).unwrap();
        body.set(0, Val::Int(shown)).unwrap();
        vec![(ITEM_CHARGES_COMPONENT, body.encode())]
    };
    let cancelled =
        |messages: &[RawMessage]| names(messages).contains(&"CancelInteractionRPC".into());
    let q = |f: &mut Fixture, counter: i64, at: Instant| drink(f, 1, counter, at);

    // Q: one charge, told to everyone with the bottle's count in the same update; not cancelled.
    let t0 = Instant::now();
    q(&mut f, 1, t0);
    let (told, seen) = (drain(&mut to_alice), drain(&mut to_bob));
    assert_eq!(fuel_told(&told), [(41, (3, 8.0, 7.0), Some(230))]);
    assert_eq!(fuel_told(&seen), [(41, (3, 8.0, 7.0), Some(230))]);
    assert_eq!(bar_patches(&told), [charges(7)]);
    assert!(!cancelled(&told) && !cancelled(&seen));
    // A second press 0.4 s later, the first's drink still playing, drinks too.
    q(&mut f, 2, t0 + Duration::from_millis(400));
    let told = drain(&mut to_alice);
    assert_eq!(fuel_told(&told), [(41, (3, 7.0, 6.0), Some(230))]);
    assert!(!cancelled(&told));

    // Out and in again: the count is kept, and Bob's view of her bottle shows it.
    f.host.leave(&mut f.store, SessionId(1));
    let (mut to_alice, _) = f.join(1, alice, 41);
    assert!((pool(&f) - 6.0).abs() < f32::EPSILON);
    let full = |m: &RawMessage| m.type_id == wire::WorldPlayerFullData::TYPE_ID;
    let arrival = drain(&mut to_bob).into_iter().find(full).unwrap();
    // The override as a prefab's carries it: its wire, its length, its body.
    let (wire, body) = charges(6).remove(0);
    let mut shown = Vec::new();
    libretrv_content::varint::write_uleb(wire, &mut shown);
    libretrv_content::varint::write_uleb(body.len() as u64, &mut shown);
    shown.extend(body);
    assert!(
        shown_blob(&arrival)
            .windows(shown.len())
            .any(|w| w == shown)
    );

    // The Rejuvenation Station fills it, not cancelled.
    f.step(1, [40.0, 0.0, 0.0]);
    let cell = [f.spawn[0] as i32 + 41, 85, f.spawn[2] as i32];
    let hub = f.hub;
    f.host
        .place_object_for_admin(&mut f.store, Actor::server(), hub, STATION_ITEM, cell, 0)
        .unwrap();
    let station = objects_in(&drain(&mut to_alice)).0[0].entity;
    drain(&mut to_bob);
    f.host
        .world_interaction(&mut f.store, SessionId(1), station as i64, 7);
    let told = drain(&mut to_alice);
    assert_eq!(fuel_told(&told), [(41, (3, 6.0, 8.0), Some(230))]);
    assert_eq!(bar_patches(&told), [charges(8)]);
    assert!(!cancelled(&told));

    // Another vial greys Q for its own 5 s, the 0x322 it wears; so does a class switch, with the
    // switch's empty strings.
    let started = |messages: &[RawMessage]| {
        let patch = |body: Vec<u8>| {
            ComponentView::parse_delta(0x112, &body)
                .ok()?
                .named_patch(0, 2)
        };
        let entries = deltas(messages, 41, 0x112).into_iter().filter_map(patch);
        let entries = entries.flat_map(|patch| patch.entries);
        let started = entries.filter_map(|(path, change)| match change {
            Change::Replace(Val::Obj(entry)) => {
                let sound = match entry.get(0, 4) {
                    Some(Val::Str(sound)) => sound.clone(),
                    _ => String::new(),
                };
                Some((path, entry.get(0, 2).cloned(), sound))
            }
            _ => None,
        });
        started.collect::<Vec<_>>()
    };
    f.host
        .equip(&mut f.store, SessionId(1), 6, BALANCED)
        .unwrap();
    let five = Some(Val::F64(5.0));
    let sound = "$SFX_COOLDOWN".to_owned();
    assert_eq!(
        started(&drain(&mut to_alice)),
        [(BALANCED.to_owned(), five.clone(), sound)]
    );
    f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    let told = started(&drain(&mut to_alice));
    assert!(
        told.contains(&(BALANCED.to_owned(), five, String::new())),
        "{told:?}"
    );
}

/// A world change keeps the flask's charges. The leave stores the count, and the next entry's own
/// entity shows it: its pool 3 in 0x1CC and its vial's 0x174 f0. The official server does the
/// same.
#[test]
fn world_change_keeps_flask_charges() {
    use crate::world::content::OwnIds;
    use libretrv_content::tables::ITEM_CHARGES_COMPONENT;
    use libretrv_entity::{Body, EntityView, Val};

    let mut f = flask_fixture();
    let alice = f.account("Alice");
    f.own_all(alice);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    // Two drinks: 8 to 6.
    let t0 = Instant::now();
    drink(&mut f, 1, 1, t0);
    drink(&mut f, 1, 2, t0 + Duration::from_millis(400));
    assert_eq!(fuel_told(&drain(&mut to_alice)).len(), 2);

    // It leaves its world: the store keeps 6.
    f.host.leave(&mut f.store, SessionId(1));
    let profile = f.store.profile().load(alice).unwrap();
    let extra = profile.meta.and_then(|row| row.value.extra).unwrap();
    assert_eq!(extra[super::super::flask::FLASK_KEY]["charges"], 6);

    // It enters the next: its own entity, as the connection builds it, shows 6 in its pool and
    // on its vial.
    f.join(2, alice, 43);
    let own = f.host.own_profile(&mut f.store, SessionId(2)).unwrap();
    let ids = OwnIds {
        entity: 43,
        embedded: f.host.own_ids(EntityId(43)).embedded,
    };
    let blob = f.host.entry.players().own(&own, &ids, 7).unwrap();
    let entity = EntityView::parse(&blob).unwrap();
    let Some(Val::Obj(pools)) = entity.component(0x1CC).and_then(|c| c.field(1)) else {
        panic!("the own entity holds no pools");
    };
    let flask = [0, 1].into_iter().find_map(|map| match pools.get(0, map) {
        Some(Val::Map(held)) => held.iter().find(|(kind, _)| *kind == 3).cloned(),
        _ => None,
    });
    let Some((_, Val::Obj(pool))) = flask else {
        panic!("no flask pool in {pools:?}");
    };
    assert_eq!(pool.get(0, 0), Some(&Val::F32(6.0)));
    // The vial's override as a prefab's carries it: its wire, its length, its body.
    let mut charges = Body::new(ITEM_CHARGES_COMPONENT).unwrap();
    charges.set(0, Val::Int(6)).unwrap();
    let charges = charges.encode();
    let mut shown = Vec::new();
    libretrv_content::varint::write_uleb(ITEM_CHARGES_COMPONENT, &mut shown);
    libretrv_content::varint::write_uleb(charges.len() as u64, &mut shown);
    shown.extend(charges);
    let bar = entity.component(0x194).unwrap().body();
    assert!(bar.windows(shown.len()).any(|w| w == shown));
}

// the emblems in the flask

/// An emblem goes into the flask by 0x22E's `Equip (key, index)`. It is kept, shown on the bar
/// and in 0x22E, and counted for power rank, and the vial greys for its 5 s. The checks refuse a
/// key in the other slot and a vial's key under the all-collections switch. One newly earned
/// fills the empty slot. `Unequip (index)` takes it out in place. A rejoin finds the pair and
/// the charges as they were.
#[test]
fn flask_emblem_kept_and_shown() {
    use super::super::flask::{FLASK_KEY, Kept};
    use crate::world::content::{
        COLLECTION_KINDS, EMBLEM_KIND, Equippable, FLASK_USER, PlayerBuilder,
    };
    use libretrv_content::tables::{
        AbilityUses, Applies, EffectDetail, Equip, FuelDef, FuelDefs, FuelMode, HealingParameters,
        ITEM_CHARGES_COMPONENT, ITEM_EFFECTS_USE, ItemCatalog, ItemCharges, ItemDef, ItemEffects,
        Modifier, PowerRankTable, Prefabs, SELF_CAST_USE, SlotCooldown, USE_TRIGGER_COMPONENT,
        UseKind, UseTrigger, prefab_key,
    };
    use libretrv_entity::{Body, Change, ComponentView, Obj, Val};
    use libretrv_world::abilities::AbilityInput;

    const BASIC: &str = "collections/flask/vial_basic";
    const CRIT: &str = "collections/flask/effect_crit";
    const NOCONSUME: &str = "collections/flask/effect_noconsume";
    const DRINK: &str = "abilities/equipment/use_flask_health_40";
    const FIVE: &str = "abilities/equipment/equip_flask_cooldown_5";
    const REFUND: &str = "abilities/equipment/use_flask_restorecharge";
    const REFUND_EFFECT: &str = "abilities/equipment/use_flask_restorecharge_effect";
    let mut vial = free_cast(BASIC, Some(7), &[DRINK]);
    vial.components = vec![SELF_CAST_USE, ITEM_CHARGES_COMPONENT, ITEM_EFFECTS_USE];
    if let UseKind::SelfCast(cast) = &mut vial.kind {
        (cast.state, cast.consumes) = ("drink".into(), true);
    }
    vial.charges = Some(ItemCharges {
        capacity: 1,
        capacity_stat: 16,
        removed_at_empty: false,
        full: String::new(),
        empty: String::new(),
        fuel: 3,
    });
    vial.worn_list = Some(ItemEffects {
        effects: vec![prefab_key(FIVE)],
        casts: false,
    });
    let emblem = |path: &str, listener: &str| {
        let mut emblem = wearing(path, &[listener, FIVE]);
        emblem.slot_type = Some(30);
        emblem
    };
    let mut content = (*tables::placeholder()).clone();
    let heal = EffectDetail::Heal {
        heal: HealingParameters {
            health_share: 0.4,
            ..HealingParameters::default()
        },
        resets_save: false,
    };
    let five = EffectDetail::SlotCooldown(SlotCooldown {
        seconds: 5.0,
        slots: vec![7],
    });
    let refund = EffectDetail::UseTrigger(UseTrigger {
        applies: Applies {
            effect: prefab_key(REFUND_EFFECT),
            by_holder: true,
            transient: false,
            removed_at_end: true,
        },
        cooldown: 0.0,
        chance: 1.0,
        on_consume: true,
        item_type: 7,
    });
    let charge_back = EffectDetail::Fuel {
        kind: 3,
        amount: 1.0,
    };
    let added = [
        effect_prefab(DRINK, vec![0x1D6], f32::MIN, heal),
        effect_prefab(FIVE, vec![0x322], f32::MIN, five),
        effect_prefab(REFUND, vec![USE_TRIGGER_COMPONENT], f32::MIN, refund),
        effect_prefab(REFUND_EFFECT, vec![0x20C], 0.0, charge_back),
    ];
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain(added));
    let uses = [
        vial,
        emblem(CRIT, "abilities/equipment/use_flask_criticalhit"),
        emblem(NOCONSUME, REFUND),
    ];
    content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
    content.fuels = FuelDefs::from_defs([(
        3,
        FuelDef {
            max: 1e5,
            mode: FuelMode::Keep,
            rate: 0.0,
            flags: vec![2],
        },
    )]);
    let max_flasks = Modifier {
        stat: 16,
        op: 1,
        amount: 8.0,
        label: String::new(),
        flags: Modifier::DEFAULT_FLAGS,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    };
    let def = |path, slot_type, modifiers: Vec<Modifier>, power_rank_key| ItemDef {
        equip: Some(Equip {
            slot_type,
            modifiers,
            power_rank_key,
            class: -1,
        }),
        ..ItemDef::new(path)
    };
    let mut items: Vec<ItemDef> = content.items.items.clone();
    items.extend([
        def(BASIC, 7, vec![max_flasks], 0),
        def(CRIT, 30, Vec::new(), 310),
        def(NOCONSUME, 30, Vec::new(), 310),
    ]);
    content.items = Arc::new(ItemCatalog::from_items(items));
    content.power_ranks = PowerRankTable {
        rows: [(310, 50)].into(),
    };
    let held = |paths: &[&str], slot_type| {
        let held = paths.iter().map(|path| Equippable {
            path: (*path).to_owned(),
            slot_type: Some(slot_type),
        });
        held.collect::<Vec<_>>()
    };
    let collections = COLLECTION_KINDS
        .iter()
        .map(|kind| match kind.kind {
            6 => held(&[BASIC], 7),
            EMBLEM_KIND => held(&[CRIT, NOCONSUME], kind.slot_type),
            _ => Vec::new(),
        })
        .collect();
    let players = PlayerBuilder::synthetic()
        .with_collections(collections)
        .with_charges(&content.abilities);
    let hub = Arc::new(HubEntry::synthetic_with(players, None).unwrap());
    let mut f = Fixture::start_with_content(None, hub, None, FIRST_ID, Arc::new(content));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.own_all(alice);
    let kept = Kept {
        charges: Some(5),
        emblems: Default::default(),
    };
    (f.host)
        .store_extra(&mut f.store, alice, FLASK_KEY, &kept)
        .unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let alice_session = SessionId(1);
    let flask_user = |pair: [&str; 2]| {
        let pair = Val::List(pair.map(|key| Val::Str(key.into())).to_vec());
        let mut body = Body::new(FLASK_USER).unwrap();
        body.set(0, Val::List(vec![Val::Obj(Obj::new().with(0, pair)); 18]))
            .unwrap();
        body.encode()
    };
    let entries = |body: &[u8], wire| {
        let view = ComponentView::parse_delta(wire, body).unwrap();
        view.patch(0, 0).unwrap().entries
    };
    let flask_effect = |f: &Fixture, label: &str| {
        let stats = f.host.registry().stats(alice_session).unwrap();
        let mods = stats.modifiers().values();
        let mods = mods.filter(|m| m.label == label && m.stat == 25);
        mods.map(|m| m.amount).sum::<f32>()
    };
    let rank = f.host.registry().power_rank(alice_session).unwrap();

    // Index 1: one update holds the slot whole with its 0x82 f0 31, the binding and 0x22E whole
    // with the key at [class].f0[1] of all 18 classes; +50 under `FlaskEffect2`; the vial's 5 s.
    f.host
        .place_emblem(&mut f.store, alice_session, 1, Some(NOCONSUME))
        .unwrap();
    let told = drain(&mut to_alice);
    let update = told
        .iter()
        .find(|m| update_components(m).iter().any(|c| c.0 == FLASK_USER));
    let components = update_components(update.expect("an update with 0x22E"));
    let wires: Vec<u64> = components.iter().map(|c| c.0).collect();
    let at = |wire| wires.iter().position(|w| *w == wire).unwrap();
    assert!(
        wires.contains(&0x194) && wires.contains(&0x84),
        "{wires:x?}"
    );
    assert!(
        !wires.contains(&0x1bc),
        "the emblem's choice is not 0x1BC's"
    );
    assert_eq!(components[at(FLASK_USER)].1, flask_user(["", NOCONSUME]));
    let mut slot_31 = Body::new(0x82).unwrap();
    slot_31.set(0, Val::Int(31)).unwrap();
    let placed = entries(&components[at(0x194)].1, 0x194);
    let [(_, Change::Update(Val::Obj(slot)))] = &placed[..] else {
        panic!("{placed:?}");
    };
    match slot.get(0, 0) {
        Some(Val::Prefab {
            path, overrides, ..
        }) => {
            assert_eq!(path, NOCONSUME);
            assert!(
                overrides.contains(&(0x82, slot_31.encode())),
                "{overrides:?}"
            );
        }
        other => panic!("{other:?}"),
    }
    let bound = entries(&components[at(0x84)].1, 0x84);
    let bar_slot =
        |(t, c): &(u64, Change)| *t == 31 && matches!(c, Change::Update(Val::Int(n)) if *n >= 0);
    assert!(bound.iter().any(bar_slot), "{bound:?}");
    assert_eq!(flask_effect(&f, "FlaskEffect2"), 50.0);
    assert_eq!(f.host.registry().power_rank(alice_session), Some(rank + 50));
    let cooled = deltas(&told, 41, 0x112).into_iter().any(|body| {
        let patch = ComponentView::parse_delta(0x112, &body)
            .ok()
            .and_then(|v| v.named_patch(0, 2));
        patch.is_some_and(|patch| {
            patch.entries.iter().any(|(path, change)| match change {
                Change::Replace(Val::Obj(entry)) => {
                    path == BASIC && entry.get(0, 2) == Some(&Val::F64(5.0))
                }
                _ => false,
            })
        })
    });
    assert!(cooled, "the vial's 5 s");
    // Bob sees the slot and its binding, not 0x22E.
    let seen = drain(&mut to_bob);
    assert!(!deltas(&seen, 41, 0x194).is_empty() && !deltas(&seen, 41, 0x84).is_empty());
    assert!(deltas(&seen, 41, FLASK_USER).is_empty());

    // Refused: the same key at index 0, an index past 1, and a vial's key, which the switch
    // owns; nothing is told.
    for (index, key) in [(0, NOCONSUME), (2, CRIT), (0, BASIC)] {
        let refused = f
            .host
            .place_emblem(&mut f.store, alice_session, index, Some(key));
        assert!(refused.is_err(), "{index} {key}");
    }
    assert!(deltas(&drain(&mut to_alice), 41, FLASK_USER).is_empty());

    // Earned, a new emblem goes into the empty slot 0.
    f.collect(alice, &[(EMBLEM_KIND, CRIT.to_owned())]);
    let told = drain(&mut to_alice);
    assert_eq!(
        deltas(&told, 41, FLASK_USER),
        [flask_user([CRIT, NOCONSUME])]
    );
    assert_eq!(flask_effect(&f, "FlaskEffect1"), 50.0);

    // `Unequip (1)` empties slot 31 in place: the binding -1, the modifier gone.
    f.host
        .place_emblem(&mut f.store, alice_session, 1, None)
        .unwrap();
    let told = drain(&mut to_alice);
    assert_eq!(deltas(&told, 41, FLASK_USER), [flask_user([CRIT, ""])]);
    let bound = deltas(&told, 41, 0x84);
    let unbound = (31, Change::Update(Val::Int(-1)));
    assert!(entries(&bound[0], 0x84).contains(&unbound));
    assert_eq!(flask_effect(&f, "FlaskEffect2"), 0.0);

    // The store kept the charges beside the pair, and a rejoin finds both.
    let stored: Kept = f.host.stored_extra(&mut f.store, alice, FLASK_KEY);
    assert_eq!(stored.charges, Some(5));
    f.host.leave(&mut f.store, alice_session);
    let (mut to_alice, _) = f.join(1, alice, 41);
    let profile = f.host.player_profile(&mut f.store, alice_session).unwrap();
    let shown = f.host.entry.players().emblems(&profile);
    assert_eq!(shown, [CRIT.to_owned(), String::new()]);
    let pools = f.host.registry().fuel(alice_session);
    let pool = pools.iter().find(|(kind, _)| *kind == 3).unwrap().1.amount;
    assert!((pool - 5.0).abs() < f32::EPSILON);
    assert_eq!(flask_effect(&f, "FlaskEffect1"), 50.0);

    // The Bountiful emblem, placed under the switch, gives its charge back on a drink past the
    // 5 s; the switch off takes it away, and the next drink, of the vial she earned, spends its
    // charge alone.
    let q = |f: &mut Fixture, to: &mut OutboxReader, counter: i64, at: Instant| {
        // A tick at `at` first, which runs the vial's 5 s out.
        f.host.think(&mut f.store, at);
        drain(to);
        let bar = f.host.usable_bar(alice_session).unwrap();
        let item = bar.into_iter().find(|(held, _)| held == BASIC).unwrap().1;
        push(f, begin(item, counter, BASIC), at);
        let (path, until) = (BASIC.to_owned(), None);
        let end = AbilityInput::End {
            counter,
            path,
            until,
        };
        push(f, end, at);
        f.host.drain_inbox(&mut f.store, alice_session);
        fuel_told(&drain(to))
    };
    f.host
        .place_emblem(&mut f.store, alice_session, 1, Some(NOCONSUME))
        .unwrap();
    let t0 = Instant::now();
    f.host.think(&mut f.store, t0);
    let spend = |from: f32| (41, (3, from, from - 1.0), Some(230));
    let back = |to: f32| (41, (3, to - 1.0, to), Some(230));
    let told = q(&mut f, &mut to_alice, 1, t0 + Duration::from_secs(6));
    assert_eq!(told, [spend(5.0), back(5.0)]);
    f.collect(alice, &[(6, BASIC.to_owned())]);
    f.host
        .switch_collections(&mut f.store, Actor::server(), alice, false)
        .unwrap();
    let told = q(&mut f, &mut to_alice, 2, t0 + Duration::from_secs(12));
    assert_eq!(told, [spend(5.0)]);
}

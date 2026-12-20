//! Entity updates: class switches, built players, crowds and mob locomotion.

use super::*;

#[test]
fn class_switch_sends_entity_update() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (_to_alice, _) = f.join(1, alice, 7);
    let (mut to_bob, _) = f.join(2, bob, 8);
    // Wire number 6 is the icemage (class enum). Bob learns of it through an update of Alice's
    // entity, never a SetClass.
    let switch = f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    assert_eq!((switch.wire, switch.key.as_str()), (6, "icemage"));
    assert!(switch.changed);
    // The new class's abilities are new entities, fresh ids in the roles of the class's
    // abilities; every other item (the generic abilities, the collectables) keeps the id it got
    // at the join, as on the official switch.
    assert_eq!(switch.ids.entity, 7);
    let embedded = f.host.entry.embedded_entities();
    assert_eq!(switch.ids.embedded.len(), embedded);
    let joined: Vec<u64> = (1..=embedded as u64).map(|n| 7_000 + n).collect();
    let roles = f.host.entry.renewed_roles(
        &PlayerProfile::new("", 0, [0.0; 3]),
        &PlayerProfile::new("", 6, [0.0; 3]),
    );
    assert_eq!(roles, [0, 1]);
    for (role, id) in switch.ids.embedded.iter().enumerate() {
        assert_eq!(roles.contains(&role), !joined.contains(id), "role {role}");
    }
    assert_eq!(switch.ids.embedded[2..], joined[2..]);
    let told = drain(&mut to_bob);
    assert_eq!(told.len(), 1);
    assert_eq!(reading::parse_class_update(&told[0]), Some((7, 6)));
    let stored = f.store.profile().load(alice).unwrap().meta.unwrap().value;
    assert_eq!(stored.active_class_id, Some(switch.class.0));
    let again = f.host.switch_class(&mut f.store, SessionId(1), 6).unwrap();
    assert!(!again.changed);
    assert!(
        drain(&mut to_bob).is_empty(),
        "nothing changed, nothing told"
    );
    // Numbers outside the class enum are refused.
    for number in [-1, 18, 20, i64::MAX] {
        assert!(matches!(
            f.host.switch_class(&mut f.store, SessionId(1), number),
            Err(ClassRefusal::UnknownNumber(n)) if n == number
        ));
    }
    assert!(matches!(
        f.host.switch_class(&mut f.store, SessionId(9), 0),
        Err(ClassRefusal::NotInWorld)
    ));
    assert!(drain(&mut to_bob).is_empty());
    // Alone, a switch tells nobody and is still a change.
    f.host.leave(&mut f.store, SessionId(2));
    let alone = f.host.switch_class(&mut f.store, SessionId(1), 0).unwrap();
    assert!(alone.changed);
}

#[test]
fn players_see_each_others_built_entity() {
    use crate::world::content::testing::{built, entry};
    use libretrv_entity::{Change, ComponentView, EntityView, Val};

    // Players trvd builds, knights or ice mages of the fixture's body; new ones start as
    // knights and own that class alone, as trvd starts the host for the binary's entry.
    let content = Arc::new(entry::hub(built::builder_of(&[0, 6]), Some(0)));
    // The counter of entity ids from 900,000 on: nothing but Alice's and Bob's starter items
    // draws from it before the purchase.
    let mut f = Fixture::with_hub_entry(Arc::clone(&content), Some(0), 900_000);
    f.host.set_player_health(1000.0);
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, direct) = f.join(2, bob, 42);
    // A new player holds its starter class's weapon alone.
    let weapons = |f: &Fixture| -> Vec<(usize, String)> {
        let held = f.host.registry().inventory(SessionId(1)).unwrap();
        let gear = held.container(ContainerKind::Class).unwrap().slots();
        let gear = gear.enumerate();
        gear.filter_map(|(at, slot)| Some((at, slot.as_ref()?.item.prefab.clone())))
            .collect()
    };
    let weapon = |at| (at, "equipment/starterweapon_zq".to_owned());
    assert_eq!(weapons(&f), [weapon(3)]);

    // Bob is shown Alice as her own entity without what only she gets: the 130 components in
    // the official order, read whole.
    assert_eq!(direct.len(), 1);
    let blob = shown_blob(&direct[0]);
    let shown = EntityView::parse(&blob).unwrap();
    assert_eq!((shown.kind(), shown.id()), (0, 41));
    let wires: Vec<u64> = OWN_COMPONENTS.iter().map(|(wire, _)| *wire).collect();
    assert_eq!(shown.wires().collect::<Vec<_>>(), wires);
    // 0x14 holds the active class alone: strangers get f2 and f6 of it, and the builder sets
    // no f6 in the own entity either.
    let class = shown.component(0x14).unwrap();
    assert_eq!(
        (class.fields(0), class.field(2)),
        (vec![2], Some(Val::Int(0)))
    );
    // 0x02 holds the current health, not the energy (f5, the owner's alone).
    let health = shown.component(0x02).unwrap();
    assert_eq!(
        (health.fields(0), health.field(22)),
        (vec![22], Some(Val::F64(1000.0)))
    );
    // The name and the social id, the local account id her own entity carries.
    let own = shown.component(0x00).unwrap();
    assert_eq!(own.get(1, 2), Some(Val::Str("Alice".into())));
    assert_eq!(own.get(1, 3), Some(Val::I64(alice.0)));
    // All of it is what the hub entry builds of Alice as the host sees her, with the ids her
    // own entity got, the items she holds and her stats sheet.
    let held = f.host.registry().inventory(SessionId(1)).unwrap().clone();
    let profile = PlayerProfile::new("Alice", 0, f.spawn)
        .with_health(Some(1000.0))
        .with_inventory(held)
        .with_stats(f.host.registry().stats(SessionId(1)).cloned())
        .with_mount(protocol::MountState::ON_FOOT);
    let ids = OwnIds {
        entity: 41,
        embedded: (1..=content.embedded_entities() as u64)
            .map(|n| 41_000 + n)
            .collect(),
    };
    assert_eq!(content.others_entity(&profile, &ids, alice.0), Some(blob));

    // The elements of a delta of the bar, by slot, and the ids of the entities they build from
    // prefabs.
    let patched = |body: &[u8]| -> Vec<(u64, Val)> {
        ComponentView::parse_delta(0x194, body)
            .unwrap()
            .patch(0, 0)
            .unwrap()
            .entries
            .into_iter()
            .map(|(slot, change)| match change {
                Change::Replace(value) | Change::Update(value) => (slot, value),
            })
            .collect()
    };
    let prefab_ids = |body: &[u8]| -> Vec<u64> {
        patched(body)
            .iter()
            .filter_map(|(_, slot)| match slot {
                Val::Obj(obj) => match obj.get(0, 0) {
                    Some(Val::Prefab { id, .. }) => u64::try_from(*id).ok(),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    };

    // Alice buys the ice mage. Its starter weapon goes in its weapon slot first, under the next
    // id from the counter; its two abilities replace the knight's, new entities with fresh ids
    // in their roles; every other item keeps its slot and id.
    drain(&mut to_alice);
    let bought = f
        .host
        .purchase_class(&mut f.store, SessionId(1), "icemage")
        .unwrap()
        .expect("granted: she owned the knight alone");
    let embedded = content.embedded_entities() as u64;
    let first = 900_000 + 2 * f.starters() + 1;
    let joined: Vec<u64> = (1..=embedded).map(|n| 41_000 + n).collect();
    let mut fresh = joined.clone();
    fresh[..2].copy_from_slice(&[first, first + 1]);
    assert_eq!(weapons(&f), [weapon(3), weapon(39)]);
    // The weapon's slot goes in the switch's own update, as the game's SetClass grants it before
    // it loads the equipment, and in no update of its own.
    let slots = |components: &[(u64, Vec<u8>)]| -> Vec<u64> {
        let (_, gear) = components.iter().find(|(wire, _)| *wire == 0x1c0).unwrap();
        let gear = ComponentView::parse_delta(0x1c0, gear).unwrap();
        gear.patch(0, 0)
            .unwrap()
            .entries
            .iter()
            .map(|(at, _)| *at)
            .collect()
    };
    assert_eq!(slots(&bought.own), [39]);
    let updates = drain(&mut to_alice);
    let mut updates = updates
        .iter()
        .filter(|m| wire::WorldEntityUpdate::from_raw(m).is_ok());
    assert!(updates.all(|m| update_components(m).iter().all(|(wire, _)| *wire != 0x1c0)));
    assert_eq!(
        (bought.wire, bought.key.as_str(), bought.changed),
        (6, "icemage", true)
    );
    assert_eq!(
        bought.ids,
        OwnIds {
            entity: 41,
            embedded: fresh.clone()
        }
    );
    // Bob gets the class switch's changes, the ability bar first and the class progression
    // after the animation, the rig and the bindings, as the official update has them; the
    // head's class (f7) and scale last.
    let told = drain(&mut to_bob);
    assert_eq!(told.len(), 1);
    assert_eq!(reading::parse_class_update(&told[0]), Some((41, 6)));
    let components = update_components(&told[0]);
    let kinds: Vec<u64> = components.iter().map(|(kind, _)| *kind).collect();
    assert_eq!(kinds, [0x194, 0x1c0, 0x52, 0x50, 0x84, 0x14, 0xdc, 0x178]);
    assert_eq!(prefab_ids(&components[0].1), fresh[..2]);
    assert_eq!(slots(&components), [39]);
    let class = ComponentView::parse(0x14, &components[5].1).unwrap();
    assert_eq!(
        (class.fields(0), class.field(2)),
        (vec![2], Some(Val::Int(6)))
    );
    // Bought again: owned, nothing changes and nobody is told.
    assert_eq!(
        f.host
            .purchase_class(&mut f.store, SessionId(1), "icemage")
            .unwrap(),
        None
    );
    assert!(drain(&mut to_bob).is_empty());
    assert_eq!(weapons(&f), [weapon(3), weapon(39)]);
    // A switch back to the knight goes the same way, with fresh ids for its abilities again.
    let switch = f.host.switch_class(&mut f.store, SessionId(1), 0).unwrap();
    let mut again = joined;
    again[..2].copy_from_slice(&[first + 2, first + 3]);
    assert_eq!(switch.ids.embedded, again);
    let told = drain(&mut to_bob);
    assert_eq!(told.len(), 1);
    assert_eq!(reading::parse_class_update(&told[0]), Some((41, 0)));
    let components = update_components(&told[0]);
    let switched: Vec<u64> = components.iter().map(|(kind, _)| *kind).collect();
    assert_eq!(switched, [0x194, 0x52, 0x50, 0x84, 0x14, 0xdc, 0x178]);
    assert_eq!(prefab_ids(&components[0].1), again[..2]);
    // A switch to the class she has changes nothing: her ids stay, nobody is told.
    let same = f.host.switch_class(&mut f.store, SessionId(1), 0).unwrap();
    assert!(!same.changed);
    assert_eq!(same.ids, switch.ids);
    assert!(drain(&mut to_bob).is_empty());

    // Alice is hurt (Bob's ability in a PvP world) and turns; a newcomer sees her current
    // health and facing, and the bodies the switch told Bob.
    f.host.face(SessionId(1), 1.25);
    let hub = f.hub;
    f.host
        .set_pvp(&mut f.store, Actor::server(), hub, true, None)
        .unwrap();
    assert_eq!(
        f.host.strike(
            &mut f.store,
            SessionId(2),
            Strike::Ability,
            None,
            Instant::now()
        ),
        1
    );
    let hurt = f.host.registry().player_health(SessionId(1)).unwrap().now;
    assert!(hurt < 1000.0, "{hurt}");
    let (_to_carol, direct) = f.join(3, carol, 43);
    let alice_shown = direct
        .iter()
        .find(|m| reading::parse_player_full_data(m).unwrap().entity == 41)
        .unwrap();
    let shown = reading::parse_player_full_data(alice_shown).unwrap();
    assert!((shown.yaw.unwrap() - 1.25).abs() < 1e-5, "{shown:?}");
    assert_eq!(shown.class, Some(0));
    let blob = shown_blob(alice_shown);
    let entity = EntityView::parse(&blob).unwrap();
    assert_eq!(
        entity.component(0x02).unwrap().field(22),
        Some(Val::F64(hurt))
    );
    for (kind, body) in &components {
        let held = entity.component(*kind).unwrap();
        match *kind {
            // Deltas: the newcomer's whole bar and bindings hold what they set.
            0x194 => {
                let Some(Val::List(slots)) = held.field(0) else {
                    panic!("the bar");
                };
                for (slot, value) in patched(body) {
                    assert_eq!(slots[slot as usize], value, "slot {slot}");
                }
            }
            0x84 => {
                let Some(Val::List(bindings)) = held.field(0) else {
                    panic!("the bindings");
                };
                let delta = ComponentView::parse_delta(0x84, body).unwrap();
                for (t, change) in delta.patch(0, 0).unwrap().entries {
                    let (Change::Replace(value) | Change::Update(value)) = change;
                    assert_eq!(bindings[t as usize], value, "slot type {t}");
                }
            }
            _ => assert_eq!(held.body(), body.as_slice(), "{kind:#x}"),
        }
    }
}

/// A crowd's push goes as a lossy `SetVelocity` and a mob's stop as a reliable one.
#[test]
fn crowd_push_lossy_stop_reliable() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    f.join(1, alice, 41);
    let (mob, pushed) = (EntityId(70_000), [1.5, 0.0, -0.5]);
    let encode = |event: &WorldEvent| {
        f.host
            .encode(event, SessionId(1), &Default::default(), None)
    };
    let push = encode(&WorldEvent::MobPushed {
        mob,
        velocity: pushed,
    });
    let stop = encode(&WorldEvent::MobVelocity {
        mob,
        velocity: [0.0; 3],
    });
    let lossy = Via::World(Delivery::Lossy);
    assert_eq!(
        push,
        [(vec![protocol::set_velocity(70_000, pushed)], lossy)]
    );
    let reliable = Via::World(Delivery::Reliable);
    assert_eq!(
        stop,
        [(vec![protocol::set_velocity(70_000, [0.0; 3])], reliable)]
    );
}

/// A mob's locomotion state (0x58) goes to each player only when it changed for that player's
/// client, and a steer of [`WorldEvent::MobSteered`] carries no transform.
#[test]
fn locomotion_sent_only_on_change() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    f.join(1, alice, 41);
    f.join(2, bob, 42);
    let (mob, at) = (EntityId(70_000), [1.5, 32.0, -0.5]);
    let told = |f: &mut Fixture, event: &WorldEvent, to: u64| {
        let size = f.host.note_told(SessionId(to), event);
        let frames = f
            .host
            .encode(event, SessionId(to), &Default::default(), size);
        let [(frame, via)] = &frames[..] else {
            panic!("{frames:?}");
        };
        assert_eq!(*via, Via::World(Delivery::Reliable));
        frame.clone()
    };
    let moved = |velocity: [f32; 3]| WorldEvent::MobMoved {
        mob,
        position: at,
        yaw: 0.0,
        look: 0.0,
        velocity,
    };
    let (run, stop) = ([0.0, 0.0, 6.8], [0.0; 3]);
    let full = |velocity| protocol::mob_motion(70_000, at, 0.0, 0.0, velocity);
    assert_eq!(told(&mut f, &moved(run), 1), full(run), "its start");
    let mut again = full([0.0, 0.0, 6.0]);
    again.remove(2);
    assert_eq!(
        told(&mut f, &moved([0.0, 0.0, 6.0]), 1),
        again,
        "the same state"
    );
    let steer = WorldEvent::MobSteered {
        mob,
        yaw: 0.1,
        look: 0.1,
        velocity: [0.6, 0.0, 6.7],
    };
    let steered = vec![
        protocol::rotation_local(70_000, 0.1),
        protocol::set_velocity(70_000, [0.6, 0.0, 6.7]),
    ];
    assert_eq!(
        told(&mut f, &steer, 1),
        steered,
        "no transform, the same state"
    );
    assert_eq!(
        told(&mut f, &moved(run), 2),
        full(run),
        "Bob's client never had it"
    );
    assert_eq!(
        told(&mut f, &moved(stop), 1),
        full(stop),
        "its stop changes it"
    );
    let gone = WorldEvent::MobRemoved { mob, position: at };
    told(&mut f, &gone, 1);
    assert_eq!(
        told(&mut f, &moved(stop), 1),
        full(stop),
        "shown again, told again"
    );
}

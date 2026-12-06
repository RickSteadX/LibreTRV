//! The client's own flags and the movement checks through the world host (`prefs`, `motion`).

use super::*;
use crate::world::content::ClientFlags;
use crate::world::host::FlagChange;
use libretrv_entity::{EntityView, Val};

/// Whether `messages` hold `body`'s bytes in one of their component runs.
fn holds(messages: &[RawMessage], body: &[u8]) -> bool {
    messages
        .iter()
        .filter_map(|message| message.field(1)?.value.as_bytes())
        .any(|bytes| bytes.windows(body.len()).any(|window| window == body))
}

/// The own entity `session`'s player enters with, parsed.
fn own_entity(f: &mut Fixture, session: SessionId, account: AccountId) -> Vec<u8> {
    let profile = f.host.own_profile(&mut f.store, session).unwrap();
    let at = crate::world::content::EntryContext::new(
        f.hub.0,
        "hub",
        libretrv_store::WorldKind::Hub,
        account.0,
        9,
        41,
        [0; 3],
    );
    let loaded = (f.host.entry).player_loaded_messages(&at.with_profile(profile, Vec::new()));
    let own = loaded
        .iter()
        .find(|m| m.type_id == wire::WorldLocalPlayerLoaded::TYPE_ID)
        .expect("the own entity");
    own.field(2).unwrap().value.as_bytes().unwrap().to_vec()
}

/// A tutorial step, a flagged achievement and the weapons shown while riding: told as the
/// official server told the tutorial's (the own 0x1FE `{0: 2}`, OBSERVED na), the weapons to the
/// others too, and kept over a relog in the own entity.
#[test]
fn the_client_flags_are_told_and_kept_over_a_relog() {
    let mut f = Fixture::new();
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_alice);
    drain(&mut to_bob);
    let s = SessionId(1);

    let tutorial = [0xfe, 0x03, 0x0a, 0x06, 2, 0, 0, 0, 0, 0, 0, 0, 0x1e];
    f.host
        .client_flag(&mut f.store, s, FlagChange::TutorialStep(1, true))
        .unwrap();
    assert!(holds(&drain(&mut to_alice), &tutorial));
    assert!(drain(&mut to_bob).is_empty());
    // The same step again changes nothing and tells nobody.
    f.host
        .client_flag(&mut f.store, s, FlagChange::TutorialStep(1, true))
        .unwrap();
    assert!(drain(&mut to_alice).is_empty());
    f.host
        .client_flag(&mut f.store, s, FlagChange::FlaggedAchievement(3))
        .unwrap();
    assert_eq!(drain(&mut to_alice).len(), 1);
    f.host
        .client_flag(&mut f.store, s, FlagChange::WeaponsVisible(true))
        .unwrap();
    assert_eq!(drain(&mut to_alice).len(), 1);
    assert_eq!(drain(&mut to_bob).len(), 1);

    f.host.leave(&mut f.store, s);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let kept = ClientFlags {
        tutorial: 2,
        flagged: 8,
        weapons_visible: true,
    };
    assert_eq!(f.host.player_profile(&mut f.store, s).unwrap().flags, kept);
    let blob = own_entity(&mut f, s, alice);
    let own = EntityView::parse(&blob).unwrap();
    let field =
        |wire: u64, section: usize, num: u64| own.component(wire).unwrap().get(section, num);
    assert_eq!(field(0x1fe, 0, 0), Some(Val::I64(2)));
    assert_eq!(field(0x00, 1, 22), Some(Val::I64(8)));
    assert_eq!(field(0xa2, 0, 3), Some(Val::Bool(true)));
}

/// A move past the speed budget is a strike, logged and counted; an impossible teleport is put
/// back once with `Correct` when the snap is on, and an excused one is not.
#[test]
fn a_far_move_strikes_and_an_impossible_teleport_is_put_back() {
    let mut f = Fixture::new();
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    let s = SessionId(1);
    let here = |f: &Fixture| {
        let world = f.host.registry().world_of(s).unwrap();
        let instance = f.host.registry().instance(world).unwrap();
        let at = instance.player(s).unwrap().position;
        [at.x - f.spawn[0], at.z - f.spawn[2]]
    };
    f.step(1, [0.0; 3]);
    f.step(1, [1.0, 0.0, 0.0]);
    assert_eq!(f.host.move_strikes(s), 0);
    // 71 blocks at once, with the snap off (the host's default): counted, the move stands.
    f.step(1, [-50.0, 0.0, -50.0]);
    assert_eq!(f.host.move_strikes(s), 1);
    assert_eq!(here(&f), [-50.0, -50.0]);
    drain(&mut to_alice);

    // With the snap on, an impossible teleport (141 blocks) is refused and corrected once.
    f.host.snap_back = true;
    f.step(1, [50.0, 0.0, 50.0]);
    assert_eq!(f.host.move_strikes(s), 2);
    assert_eq!(here(&f), [-50.0, -50.0]);
    let corrected = drain(&mut to_alice);
    let named = |name: &str| {
        corrected.iter().any(|message| {
            wire::WorldNetEvent::from_raw(message).is_ok_and(|event| event.event_name == name)
        })
    };
    assert!(named(net_event::CORRECT));
    // A client that stays there is let go.
    f.step(1, [50.0, 0.0, 50.0]);
    assert_eq!(f.host.move_strikes(s), 3);
    assert_eq!(here(&f), [50.0, 50.0]);

    // Excused (a teleport's end before it): nothing counted.
    let gate = TickGate::default();
    let far = update([f.spawn[0] - 50.0, f.spawn[1], f.spawn[2] - 50.0]);
    f.host.tick(gate.tick(s, &far).unwrap().excused(true));
    assert_eq!(f.host.move_strikes(s), 3);
    assert_eq!(here(&f), [-50.0, -50.0]);
}

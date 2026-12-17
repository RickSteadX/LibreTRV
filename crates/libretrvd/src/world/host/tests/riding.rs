//! Riding through the game actions and the world host: what a newcomer is shown of a rider, and
//! a riding ability across a mounted death.

use super::*;
use crate::world::actions::{Actions, Answer};
use crate::world::content::SYNTHETIC_MARK;
use crate::world::host::outbox::Delivery;
use libretrv_content::tables::{
    EffectDetail, IDENTITY_COMPONENT, ItemCatalog, ItemDef, MOUNT_DATA_COMPONENT, prefab_key,
};
use libretrv_entity::{EntityView, Val};

/// The riding ability of the mount below, an effect its rider holds while it rides.
const HARVESTER: &str = "abilities/zq/mount_harvester";

/// The host with Alice (session 1, entity 41) and Bob in the hub, PvP on, Alice's chosen mount
/// (the synthetic builder's first) a conveyance (0xA0) whose riding ability is [`HARVESTER`]: the
/// fixture, both outboxes and the mount's path.
fn mounted_kit() -> (Fixture, OutboxReader, OutboxReader, String) {
    let mount = format!("collections/mount/{SYNTHETIC_MARK}_1");
    let def = ItemDef {
        components: vec![IDENTITY_COMPONENT, MOUNT_DATA_COMPONENT],
        riding_abilities: vec![HARVESTER.to_owned()],
        ..ItemDef::new(&mount)
    };
    let mut content = (*tables::placeholder()).clone();
    let harvester = effect_prefab(HARVESTER, vec![0x1D2], -1.0, EffectDetail::Bare);
    let prefabs = content.prefabs.iter().cloned().chain([harvester]);
    content.prefabs = libretrv_content::tables::Prefabs::from_prefabs(prefabs);
    let items = content.items.under("").cloned().chain([def]);
    content.items = ItemCatalog::from_items(items.collect()).into();
    let (mut f, to_alice, to_bob, _) = two_players(synthetic(), None, content);
    f.host.set_player_health(1000.0);
    let hub = f.hub;
    f.host
        .set_pvp(&mut f.store, Actor::server(), hub, true, Some("test"))
        .unwrap();
    (f, to_alice, to_bob, mount)
}

/// Alice's client: its events through her game actions, the ride they change handed to the world
/// host, as the game connection's `carry_out` does.
struct Rider {
    game: Game,
    actions: Actions,
}

impl Rider {
    fn new(f: &Fixture) -> Self {
        Self {
            game: Game::new(f, Instant::now()),
            actions: Actions::default(),
        }
    }

    /// One event of Alice's client: its answer, after the world host took its ride.
    fn send(&mut self, f: &mut Fixture, event: &str, params: &[Param]) -> Answer {
        let context = self.game.context(tokio::time::Instant::now(), None);
        let answer = self.actions.on_event(&context, event, params).unwrap();
        if let Some(mask) = answer.weapon_hidden {
            f.host.hide_weapon(SessionId(1), mask);
        }
        if let Some(riding) = answer.riding {
            f.host.ride(&mut f.store, SessionId(1), riding);
        }
        answer
    }

    /// `SetClientMounted (state, 12)` alone.
    fn mounted(&mut self, f: &mut Fixture, state: u64) -> Answer {
        let params = [Param::Uint(state), Param::Int(12)];
        self.send(f, net_event::SET_CLIENT_MOUNTED, &params)
    }

    /// A press of the mount key, as the real client sends it in one frame (OBSERVED, R0 rig run
    /// 2026-12-03): the begin of the mount item `item` (counter `counter`), the hide of the weapon
    /// and the mount's state. The relays for the others, in order.
    fn press(
        &mut self,
        f: &mut Fixture,
        item: u64,
        counter: i64,
        path: &str,
        state: u64,
    ) -> Vec<Relay> {
        let begin = [
            Param::Int64(item as i64),
            Param::Int64(counter),
            Param::text(path.as_bytes().to_vec()),
        ];
        let hide = [Param::Int(0), Param::Uint(state), Param::Int(1)];
        let mut relays = self
            .send(f, net_event::BEGIN_OR_QUEUE_INTERACTION, &begin)
            .others;
        relays.extend(self.send(f, net_event::HIDE_EQUIPMENT_SLOT, &hide).others);
        relays.extend(self.mounted(f, state).others);
        relays
    }
}

type Relay = (Vec<RawMessage>, Delivery);

/// The prefabs of the effects Alice holds, sorted.
fn held(f: &Fixture) -> Vec<String> {
    let instance = f.host.registry().instance(f.hub).unwrap();
    let on = instance.effects().on(libretrv_world::EntityId(41));
    let mut held: Vec<String> = on.map(|effect| effect.prefab.clone()).collect();
    held.sort();
    held
}

/// The client dismounts a mounted player at its death and says so (FACT `FUN_140771e20`: health
/// 0 sets the mount state off, which the own client tells as `SetClientMounted (0, slot)`;
/// OBSERVED, R0 rig run 2026-12-03): the death ends the riding ability's effect, the dead
/// player's dismount is taken, and the same mount ridden after the respawn puts it on again.
#[test]
fn riding_abilities_come_back_after_a_mounted_death() {
    let (mut f, mut to_alice, mut to_bob, _) = mounted_kit();
    let mut alice = Rider::new(&f);
    let harvester = [prefab_key(HARVESTER)];
    alice.mounted(&mut f, 2);
    assert_eq!(held(&f), harvester);
    // Bob's hits kill her mounted.
    let at = [f.spawn[0] + 4.0, f.spawn[1], f.spawn[2]];
    f.moved(1, at);
    f.moved(2, [at[0] + 0.5, at[1], at[2]]);
    let mut hit = Instant::now();
    let mut seen = Vec::new();
    for _ in 0..40 {
        hit += tuning().combat.hit_window;
        f.host
            .strike(&mut f.store, SessionId(2), Strike::Ability, None, hit);
        seen.extend(drain(&mut to_bob));
        if names(&seen).iter().any(|name| name == "OnPlayerDeath") {
            break;
        }
    }
    assert!(names(&seen).iter().any(|name| name == "OnPlayerDeath"));
    // The tick after it ends every effect she holds, the harvester among them.
    f.host.think(&mut f.store, hit);
    assert!(held(&f).is_empty(), "{:?}", held(&f));
    // Her client dismounts her while she is dead; she respawns and mounts the same mount.
    alice.mounted(&mut f, 0);
    f.host
        .think(&mut f.store, hit + tuning().combat.respawn_delay);
    f.host.respawn(SessionId(1));
    assert!(held(&f).is_empty());
    alice.mounted(&mut f, 2);
    assert_eq!(held(&f), harvester);
    drain(&mut to_alice);
}

/// The copy of a rider a newcomer's client spawns holds what it rides (OBSERVED: the official
/// others' entity carried 0xA2 f0 to f2 for every player, S1), since that copy sets f0 only at its
/// spawn and toggles it at each relayed begin of the mount (FACT `FUN_1404ec3a0` skips f0 in
/// another entity's update, `FUN_140773730` toggles): a newcomer sees a riding player mounted, and
/// every later mount and dismount, each one relayed begin, shows as the rider's own.
#[test]
fn a_newcomer_sees_a_riding_player_mounted_and_later_toggles_match() {
    let (mut f, _, _, mount) = mounted_kit();
    let mut alice = Rider::new(&f);
    let item = bar_id(&f, &mount);
    let begun = protocol::begin_interaction(41, item as i64);
    // The relayed begins of one press, each a toggle on every copy of her.
    let toggles = |relays: Vec<Relay>| -> usize {
        let begins = relays.iter().filter(|(frame, _)| frame.contains(&begun));
        let begins: Vec<_> = begins.collect();
        assert!(
            begins
                .iter()
                .all(|(_, delivery)| *delivery == Delivery::Reliable)
        );
        begins.len()
    };
    // A newcomer's copy of her, as its client spawns it: 0xA2 f0, f1, f2.
    let spawned = |f: &mut Fixture, session: u64, name: &str| {
        let account = f.account(name);
        let (_, direct) = f.join(session, account, 40 + session);
        let of_alice =
            |m: &&RawMessage| reading::parse_player_full_data(m).is_some_and(|p| p.entity == 41);
        let blob = shown_blob(direct.iter().find(of_alice).unwrap());
        let entity = EntityView::parse(&blob).unwrap();
        let state = entity.component(0xA2).unwrap();
        [0, 1, 2].map(|num| state.field(num))
    };
    let mut counter = 0;
    let mut press = |f: &mut Fixture, alice: &mut Rider, state| {
        counter += 1;
        toggles(alice.press(f, item, counter, &mount, state))
    };
    assert_eq!(press(&mut f, &mut alice, 2), 1);
    // Carol arrives while she rides: mounted, on her mount, as a mount.
    let [mounted, slot, kind] = spawned(&mut f, 3, "Carol");
    assert_eq!(
        (mounted, slot, kind),
        (Some(Val::Bool(true)), Some(Val::Int(12)), Some(Val::Int(0)))
    );
    let mut carols = true;
    // Four presses: Carol's copy toggles once at each and shows what Alice rides. Dave arrives
    // between them on foot.
    let mut daves: Option<bool> = None;
    for (n, state) in [0, 2, 0, 2].into_iter().enumerate() {
        let flips = press(&mut f, &mut alice, state);
        assert_eq!(flips, 1);
        carols = !carols;
        assert_eq!(carols, state != 0, "press {n}");
        if let Some(daves) = daves.as_mut() {
            *daves = !*daves;
            assert_eq!(*daves, state != 0);
        }
        if n == 2 {
            let [mounted, _, kind] = spawned(&mut f, 4, "Dave");
            assert_eq!(
                (mounted, kind),
                (Some(Val::Bool(false)), Some(Val::Int(-1)))
            );
            daves = Some(false);
        }
    }
    assert_eq!(daves, Some(true));
}

/// D13b test 3: the boat (slot 14) of a sailing player: `SetClientMounted (2, 14)` rides the boat
/// kind with its slot, `(0, 14)` steps off it, and moves of 14.05 blocks a second between them
/// are no strike (OBSERVED, notes/water/plan.md D13b; FACT, the enum's `Boat`).
#[test]
fn a_boat_mounted_by_its_slot_sails_and_steps_off() {
    let (mut f, _, _, _) = mounted_kit();
    let mut alice = Rider::new(&f);
    let mounted = |state| [Param::Uint(state), Param::Int(14)];
    let boat = alice.send(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted(2));
    let ride = boat.riding.map(|riding| (riding.kind, riding.slot));
    assert_eq!(ride, Some((protocol::BOAT_KIND, Some(14))));
    let strikes = f.host.move_strikes(SessionId(1));
    // A peak's 0.2 s each update.
    let [x, y, z] = f.spawn;
    for n in 1..=10 {
        f.moved(1, [x + 2.81 * n as f32, y, z]);
    }
    assert_eq!(f.host.move_strikes(SessionId(1)), strikes);
    let off = alice.send(&mut f, net_event::SET_CLIENT_MOUNTED, &mounted(0));
    assert_eq!(
        off.riding.map(|riding| riding.kind),
        Some(protocol::ON_FOOT)
    );
}

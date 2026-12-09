//! The column view walked (D9): a player of a delve's world passes a group of a deltalith, a
//! controller and a mob, comes back soon and late, teleports home and leaves by a transfer.

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_store::{Store, WorldKind};

use super::column_at;
use crate::data::Data;
use crate::delves::devices::{DelveDevice, DeviceKind};
use crate::delves::events::DelveEvent;
use crate::delves::types::SpawnForm;
use crate::delves::{DelveData, DelveOrder};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::mobs::{MobSeed, TICK};
use crate::registry::Registry;
use crate::test_rig::{account, class, flat_hub, palette, registry};
use crate::{
    BlockCatalog, ClassCatalog, PlayerSeed, Position, Rotation, WorldContent, WorldFactory,
    WorldSpec,
};

/// What the view told one player, each send or removal by its form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Told {
    /// A device's awake full form.
    Awake(EntityId),
    /// A device's woken full form.
    Woken(EntityId),
    /// A `SetRotationLocal` before a woken send.
    Turn(EntityId),
    /// A mob's birth as a newcomer is shown it.
    Mob(EntityId),
    /// A removal, of a mob or a device.
    Gone(EntityId),
}

/// The view's sends and removals among `events` to session 1, in order.
fn told(events: &[Outgoing]) -> Vec<Told> {
    let alice = events.iter().filter(|out| out.to == SessionId(1));
    alice
        .filter_map(|out| match &out.event {
            WorldEvent::Delve(DelveEvent::Spawn { entity, record, .. }) => match record.form {
                SpawnForm::Awake { .. } => Some(Told::Awake(*entity)),
                SpawnForm::Full { .. } => Some(Told::Woken(*entity)),
                SpawnForm::Asset => None,
            },
            WorldEvent::Delve(DelveEvent::Turn { entity, .. }) => Some(Told::Turn(*entity)),
            WorldEvent::MobSpawned(view) => Some(Told::Mob(view.entity)),
            WorldEvent::MobRemoved { mob: id, .. } | WorldEvent::PropRemoved { entity: id, .. } => {
                Some(Told::Gone(*id))
            }
            _ => None,
        })
        .collect()
}

/// A delve's world with one player, its clock.
struct Walk {
    registry: Registry,
    world: libretrv_store::WorldId,
    t0: Instant,
    /// The ticks run.
    ticks: u32,
    /// The player's arrival column.
    home: (i64, i64),
}

impl Walk {
    fn now(&self) -> Instant {
        self.t0 + TICK * self.ticks
    }

    fn instance(&mut self) -> &mut crate::instance::Instance {
        self.registry.instance_mut(self.world).unwrap()
    }

    /// One tick: what it told session 1.
    fn tick(&mut self) -> Vec<Told> {
        self.ticks += 1;
        let now = self.now();
        told(&self.registry.tick(now))
    }

    /// Ticks up to the next pass and the tick after it: frames k and k + 1. Nothing goes between
    /// passes.
    fn pass(&mut self) -> (Vec<Told>, Vec<Told>) {
        let pass_ticks = DelveData::builtin().view.pass_ticks;
        loop {
            let told = self.tick();
            if self.ticks.is_multiple_of(pass_ticks) {
                return (told, self.tick());
            }
            assert_eq!(told, [], "nothing between passes (tick {})", self.ticks);
        }
    }

    /// Session 1's player moves to the middle of the column `(dx, dz)` from its arrival column.
    fn go(&mut self, (dx, dz): (i64, i64)) {
        let at = column_middle((self.home.0 + dx, self.home.1 + dz));
        let to = Position::new(at[0], at[1], at[2]);
        let moved = self
            .registry
            .move_player(SessionId(1), to, Rotation::default(), [0.0; 3]);
        assert!(told(&moved.unwrap()).is_empty(), "a move sends nothing");
    }

    /// Whether `first_sent` ran for `id` to session 1.
    fn first_sent(&mut self, id: EntityId) -> bool {
        let delve = self.instance().delve.as_ref().unwrap();
        delve.sent.contains(&(id, SessionId(1)))
    }
}

/// The middle of `column` on the flat ground.
fn column_middle((x, z): (i64, i64)) -> [f32; 3] {
    let middle = |c: i64| (c * 16 + 8) as f32 + 0.5;
    [middle(x), 32.0, middle(z)]
}

/// The view's rules (gap-2-9 §8) on one walk:
/// - the join shows the arrival column awake (by `show_mobs`), the rest of the view woken at the
///   next tick, a turn first for a device facing 180°;
/// - a group in a column never seen comes woken in frame k + 1 at d² 29 (turns of the deltalith and
///   the mob first, the controller unturned), and goes at d² 32: no hysteresis, on pass ticks only;
/// - back within 4 passes it comes awake in frame k, unturned; back after 12 it comes woken again;
/// - a teleport's end passes at once: the arrival column awake though asleep, the old area gone,
///   the rest woken at the next tick;
/// - `first_sent` runs once per device and client, after its first send, and never for a mob.
#[test]
fn a_player_walking_past_a_group_sees_it_by_columns_awake_and_woken() {
    let mut store = Store::open_in_memory().unwrap();
    let blocks = BlockCatalog::from_palette(&palette()).unwrap();
    let classes = ClassCatalog::from_classes(&[class("knight")]).unwrap();
    let content = Arc::new(WorldContent::new(blocks, classes));
    let flat = flat_hub(&content.blocks);
    // A delve's world on the flat adventure ground.
    let factory = move |spec: &WorldSpec<'_>| {
        let kind = match spec.kind {
            WorldKind::Delve => WorldKind::Adventure,
            kind => kind,
        };
        flat.setup(&WorldSpec { kind, ..*spec })
    };
    let mut registry = registry(Arc::clone(&content), factory);
    let alice = account(&mut store, 1);
    let order = DelveOrder::private(&DelveData::builtin().world, 23, vec![alice]);
    let world = registry
        .open_delve(&mut store, &order, 7, (0.0, 0))
        .unwrap();
    let spawn = registry.instance(world).unwrap().spawn().to_array();
    let home = column_at(spawn);
    let t0 = Instant::now();
    let mut walk = Walk {
        registry,
        world,
        t0,
        ticks: 0,
        home,
    };

    // The controller J in the arrival column, the deltalith W three columns east, and the group
    // forty east: a deltalith D, a controller C and a mob M held still.
    let far = (home.0 + 40, home.1);
    let instance = walk.instance();
    let device = |instance: &mut crate::instance::Instance, kind, yaw: Option<f32>, at| {
        let id = instance.sim.ids.next();
        let mut device = DelveDevice::new(kind, "", 1);
        if let Some(yaw) = yaw {
            device = device.facing(yaw);
        }
        instance.spawn_device(id, device, at, None);
        id
    };
    let j = device(instance, DeviceKind::Controller, None, spawn);
    let w_at = column_middle((home.0 + 3, home.1));
    let w = device(instance, DeviceKind::Deltalith, Some(180.0), w_at);
    let d = device(
        instance,
        DeviceKind::Deltalith,
        Some(180.0),
        column_middle(far),
    );
    let c = device(instance, DeviceKind::Controller, None, column_middle(far));
    let seed = MobSeed::new("fae", Data::builtin(), 1100.0).waking_after(Duration::from_secs(3600));
    let m_at = column_middle(far);
    let m_home = m_at.map(|v| v.floor() as i32);
    let view = instance.born(&seed, m_at, m_home, 1.0, t0);
    let m = view.entity;
    let born = instance.birth_told(&view, t0);
    assert!(
        born.iter().all(|out| out.to != SessionId(1)),
        "nobody sees M born"
    );

    // The join: J in the arrival column awake, W woken at the next tick, turned first.
    let seed = PlayerSeed::new(alice);
    walk.registry
        .join(&mut store, world, SessionId(1), seed)
        .unwrap();
    let shown = walk.registry.show_mobs(SessionId(1), t0).unwrap();
    assert_eq!(told(&shown), [Told::Awake(j)]);
    assert!(
        !walk.first_sent(j),
        "J's first_sent waits for the next tick"
    );
    assert_eq!(walk.tick(), [Told::Turn(w), Told::Woken(w)]);
    assert!(walk.first_sent(j) && walk.first_sent(w));

    // In view at d² 29 = 5² + 2²: the group, never seen, comes woken in frame k + 1, the turns
    // first (D and M; C faces as its prefab). J and W leave in frame k.
    walk.go((35, 2));
    assert!(!walk.first_sent(d), "D was never sent");
    let (k, next) = walk.pass();
    assert_eq!(k, [Told::Gone(j), Told::Gone(w)]);
    let woken = [
        Told::Turn(d),
        Told::Turn(m),
        Told::Woken(d),
        Told::Woken(c),
        Told::Mob(m),
    ];
    assert_eq!(next, woken);
    assert!(walk.first_sent(d) && walk.first_sent(c) && !walk.first_sent(m));
    // Out at d² 32 = 4² + 4², the same test: no hysteresis.
    walk.go((36, 4));
    let gone = [Told::Gone(d), Told::Gone(c), Told::Gone(m)];
    assert_eq!(walk.pass(), (gone.to_vec(), vec![]));

    // Back after 4 passes out of view: the column is awake, the group comes in frame k unturned.
    for _ in 0..3 {
        assert_eq!(walk.pass(), (vec![], vec![]));
    }
    walk.go((35, 2));
    let awake = [Told::Awake(d), Told::Awake(c), Told::Mob(m)];
    assert_eq!(walk.pass(), (awake.to_vec(), vec![]));

    // Back after 12 passes: asleep, woken again.
    walk.go((36, 4));
    assert_eq!(walk.pass(), (gone.to_vec(), vec![]));
    for _ in 0..11 {
        assert_eq!(walk.pass(), (vec![], vec![]));
    }
    walk.go((35, 2));
    assert_eq!(walk.pass(), (vec![], woken.to_vec()));

    // A teleport home, ended between passes: J's column, asleep, comes awake as the arrival one,
    // the group goes, and W, asleep, comes woken at the next tick.
    walk.tick();
    let home_at = Position::new(spawn[0], spawn[1], spawn[2]);
    walk.instance()
        .sim
        .players
        .get_mut(&SessionId(1))
        .unwrap()
        .position = home_at;
    let now = walk.now();
    let arrived = walk.registry.teleport_finished(SessionId(1), now).unwrap();
    let swept = [Told::Awake(j), Told::Gone(d), Told::Gone(c), Told::Gone(m)];
    assert_eq!(told(&arrived), swept);
    assert_eq!(walk.tick(), [Told::Turn(w), Told::Woken(w)]);

    // first_sent ran once for each device to the one client.
    let delve = walk.instance().delve.as_ref().unwrap();
    let sent: Vec<_> = delve.sent.iter().copied().collect();
    let mut devices = vec![(j, SessionId(1)), (w, SessionId(1)), (d, SessionId(1))];
    devices.push((c, SessionId(1)));
    devices.sort_unstable();
    assert_eq!(sent, devices);

    // Her transfer (rule 8): what she was shown goes in one frame, J and W, then her ally, then a
    // cube in flight. No pass sees for her after, and her leave tells her nothing more.
    let now = walk.now();
    let npc = Some("collections/pet/test_npc".to_owned());
    let (ally, _) = walk.registry.set_ally(SessionId(1), npc, now).unwrap();
    let ally = ally.unwrap();
    let cube = walk.instance().sim.ids.next();
    let at = Position::new(spawn[0], spawn[1], spawn[2]);
    let lands = now + Duration::from_secs(3600);
    walk.instance().loot_clock().fly(cube, at, lands);
    let left = walk.registry.depart(SessionId(1), now).unwrap();
    assert!(left.iter().all(|out| out.to == SessionId(1)));
    assert_eq!(told_gone(&left), [j, w, ally, cube]);
    assert_eq!(walk.registry.depart(SessionId(1), now).unwrap(), []);
    walk.go((35, 2));
    assert_eq!(walk.pass(), (vec![], vec![]));
    let departure = walk.registry.leave(&mut store, SessionId(1)).unwrap();
    assert_eq!(told_gone(&departure.events), []);
}

/// The ids told gone to session 1 among `events`, in order: a mob, a device, a follower, a cube.
fn told_gone(events: &[Outgoing]) -> Vec<EntityId> {
    let alice = events.iter().filter(|out| out.to == SessionId(1));
    let gone = alice.filter_map(|out| match &out.event {
        WorldEvent::MobRemoved { mob: id, .. }
        | WorldEvent::PropRemoved { entity: id, .. }
        | WorldEvent::AllyGone { ally: id, .. }
        | WorldEvent::LootGone { cube: id, .. }
        | WorldEvent::AbilityEntityGone { entity: id, .. } => Some(*id),
        _ => None,
    });
    gone.collect()
}

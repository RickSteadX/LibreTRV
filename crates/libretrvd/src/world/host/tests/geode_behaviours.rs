//! The Geode caves' host tests of G7c (plan §2 G7c): the critters' brains and their species
//! behaviours, run on the 103-475 install's own critters (their brains, paces, auras, shots and
//! converters are the prefabs', so this reads them and is gated on `TRV_INSTALL`). The world ticks
//! at the store's 40 ms; a time below is from the births.

use std::sync::OnceLock;

use libretrv_entity::{Change, ComponentView, UpdateView, Val, wires as wire_ids};
use libretrv_world::geode::behaviours::{CritterEvent, critter_of};
use libretrv_world::geode::explorer::ExplorerEvent;
use libretrv_world::geode::spawners::bear_in;
use libretrv_world::mobs::{Idle, MobState, TICK};
use libretrv_world::{Block, WorldContent, WorldEvent};

use super::*;
use crate::world::host::geode::world::ARRIVAL;

const ALICE: SessionId = SessionId(1);

/// The install's content, read once; `None` without `TRV_INSTALL`.
fn content() -> Option<Arc<WorldContent>> {
    static CONTENT: OnceLock<Option<Arc<WorldContent>>> = OnceLock::new();
    let read = || {
        let root = std::env::var_os("TRV_INSTALL")?;
        let install = libretrv_content::Install::open(root).expect("the install opens");
        let content = WorldContent::from_install_with(&install, "en", Vec::new());
        Some(Arc::new(content.expect("the content loads")))
    };
    CONTENT.get_or_init(read).clone()
}

/// The arrival moved by `x`, `z`, on its floor.
fn spot(x: f32, z: f32) -> [f32; 3] {
    [ARRIVAL[0] + x, ARRIVAL[1].floor() + 0.001, ARRIVAL[2] + z]
}

/// The update of `frame` (one message), its component runs.
fn update_of(frame: &[RawMessage]) -> Vec<u8> {
    let [message] = frame else {
        panic!("one update: {frame:?}");
    };
    let update = wire::WorldEntityUpdate::from_raw(message).unwrap();
    update.state.to_vec()
}

/// The 0x21A body and the `npcmovement` share of the state update `run`.
fn told_state(run: &[u8]) -> (Vec<u8>, Option<f32>) {
    let run = UpdateView::parse(run).unwrap();
    let states = run.component(wire_ids::WANDER_BEHAVIOUR).unwrap();
    let state = states.body().to_vec();
    let stats = run.component(wire_ids::STATS).unwrap();
    let stats = ComponentView::parse_delta(wire_ids::STATS, stats.body()).unwrap();
    let paces = stats.patch(0, 1).unwrap().entries.into_iter();
    let mut paces = paces.filter_map(|(_, change)| match change {
        Change::Replace(Val::Obj(entry)) | Change::Update(Val::Obj(entry)) => {
            match (entry.get(0, 2), entry.get(0, 3)) {
                (Some(Val::F32(pace)), Some(Val::Str(label))) if label == "npcmovement" => {
                    Some(*pace)
                }
                _ => None,
            }
        }
        _ => None,
    });
    (state, paces.next())
}

/// A froleek, a qubrik, a jelotl, a gleemur, a cragglepod and a howlug born about Alice at the
/// cave's arrival; she walks up to the froleek at 3 s and back home at 4 s, then stands among the
/// rest for 30 s.
///
/// - The brains' numbers are the prefabs': the froleek runs at 2.5, the qubrik at 0.5, the jelotl
///   wanders by {8, 0.25, 0}.
/// - The froleek runs (state 9 on 0x21A, `npcmovement` 2.5) and stops again (state 1, 0.3); its
///   death sends no dying state.
/// - The jelotl wanders on 0x21A at its walking pace, never taking a target.
/// - The gleemur's knock aoe hits her for nothing: the frame `OnDamageDealt` (0),
///   `AddExternalVelocityLocal` (0.5 along the ground away from it, 2.5 up), `CancelFishing`,
///   with the knock's vfx on her.
/// - The cragglepod's shot puts milk under her, which the converter takes back 10 s later.
/// - The qubrik's aura puts anti-gravity cells (kind 174) about it, held by itself, back 8 s later.
/// - No critter ever hurts her.
#[test]
fn critters_flee_wander_knock_shoot_milk_and_lift_and_never_hurt() {
    let Some(content) = content() else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    // The brains read from the prefabs: the escapes' run paces, the jelotl's idlewander.
    let brain = |species: &str| {
        let prefab = content
            .prefabs
            .get(&format!("npc/discovery/critter_{species}"));
        critter_of(prefab.expect("the critter's prefab"))
    };
    let run = |species: &str| brain(species).escape.map(|escape| escape.run);
    assert_eq!(
        (run("froleek"), run("qubrik"), run("jelotl")),
        (Some(2.5), Some(0.5), None)
    );
    let Idle {
        radius,
        walks,
        turns,
        ..
    } = brain("jelotl").idle;
    assert_eq!([radius, walks, turns], [8.0, 0.25, 0.0]);
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, content);
    let cave = f.host.registry.open_cave(&mut f.store, 'a', 7).unwrap();
    let (hub, alice) = (f.hub, f.account("Alice"));
    f.hub = cave;
    let _joined = f.join(1, alice, 41);
    f.hub = hub;
    f.moved_at(1, ARRIVAL, [0.0; 3]);
    let t0 = Instant::now() + Duration::from_secs(5);
    // Each a hungry one, which moves (a stunned need stands, and holds back its knock), among
    // the first 40 born there (the cave's seed fixes its draws).
    let bear = |f: &mut Fixture, species: &str, at: [f32; 3]| {
        let prefab = format!("npc/discovery/critter_{species}");
        for _ in 0..40 {
            let (id, _) = bear_in(&mut f.host.registry, cave, &prefab, (at, 0.0), 1, t0);
            let id = id.expect("a critter is born");
            let instance = f.host.registry().instance(cave).unwrap();
            let critter = instance.geode().unwrap().spawners.critter(id).unwrap();
            if critter.need().is_some_and(|need| need.ends_with("_hungry")) {
                return id;
            }
        }
        panic!("no hungry {species} in 40 births");
    };
    let froleek = bear(&mut f, "froleek", spot(8.0, 0.0));
    let _qubrik = bear(&mut f, "qubrik", spot(-8.0, 4.0));
    let jelotl = bear(&mut f, "jelotl", spot(-12.0, -12.0));
    let gleemur = bear(&mut f, "gleemur", spot(3.0, 4.0));
    let _cragglepod = bear(&mut f, "cragglepod", spot(-3.0, 4.0));
    let _howlug = bear(&mut f, "howlug", spot(4.0, -6.0));

    let mut told = Vec::new();
    let mut tick = t0;
    while tick < t0 + Duration::from_secs(30) {
        tick += TICK;
        let ms = u64::try_from((tick - t0).as_millis()).unwrap();
        if ms == 3000 {
            f.moved_at(1, spot(6.5, 0.0), [0.0; 3]);
        }
        if ms == 4000 {
            f.moved_at(1, ARRIVAL, [0.0; 3]);
        }
        let events = f.host.registry.tick(tick);
        let own = events.into_iter().filter(|out| out.to == ALICE);
        told.extend(own.map(|out| (ms, out.event)));
    }
    let states = |mob: EntityId| -> Vec<(u64, MobState)> {
        let of = |(ms, event): &(u64, WorldEvent)| match event {
            WorldEvent::MobState { mob: on, state } if *on == mob => Some((*ms, *state)),
            _ => None,
        };
        told.iter().filter_map(of).collect()
    };

    // The froleek runs and stops, told on 0x21A with its paces.
    let ran = states(froleek);
    let escape = MobState::Escape { pace: 2.5 };
    let calm = MobState::Calm { pace: 0.3 };
    assert!(
        matches!(ran[..], [(run, e), (stop, c), ..] if e == escape && c == calm
            && (3000..3200).contains(&run) && stop > run),
        "{ran:?}"
    );
    let wire = |state| {
        let event = WorldEvent::MobState {
            mob: froleek,
            state,
        };
        let frames = f.host.encode(&event, ALICE, &Default::default(), None);
        told_state(&update_of(&frames[0].0))
    };
    // The escape's 0x21A is the capture's own bytes (gap-1-9 §5): state 9, entry 9 touched.
    let escaped = hex::decode("00121e4eae039401ae011e1e081e").unwrap();
    assert_eq!(wire(escape), (escaped, Some(2.5)));
    let (calmed, pace) = wire(calm);
    assert_eq!((&calmed[..2], pace), (&[0x00, 0x02][..], Some(0.3)));
    // Its death sends no dying state on 0x21A (gap-1-9 §5).
    let dead = WorldEvent::MobState {
        mob: froleek,
        state: MobState::Dead,
    };
    let frames = f.host.encode(&dead, ALICE, &Default::default(), None);
    let died = update_of(&frames[0].0);
    let died = UpdateView::parse(&died).unwrap();
    assert!(died.component(wire_ids::WANDER_BEHAVIOUR).is_none());

    // The jelotl wanders on 0x21A at its pace and takes no target.
    assert_eq!(
        f.host.states_wire(ALICE, jelotl),
        wire_ids::WANDER_BEHAVIOUR
    );
    assert_eq!(states(jelotl), []);
    let pace = f.host.registry.content().data.tuning().ai.chase_speed() * 0.3;
    let walks = told.iter().any(|(_, event)| {
        matches!(event, WorldEvent::MobMoved { mob, velocity, .. }
            if *mob == jelotl && (velocity[0].hypot(velocity[2]) - pace).abs() < 0.01)
    });
    assert!(walks, "the jelotl walks at {pace}");

    // The gleemur's knock: its frame and its vfx on her.
    let knocks: Vec<(u64, CritterEvent)> = (told.iter())
        .filter_map(|(ms, event)| match event {
            WorldEvent::Critter(grazed @ CritterEvent::Grazed { critter, .. })
                if *critter == gleemur =>
            {
                Some((*ms, *grazed))
            }
            _ => None,
        })
        .collect();
    let Some(&(at, knock)) = knocks.first() else {
        panic!("no knock: {:?}", states(gleemur));
    };
    let CritterEvent::Grazed { push, victim, .. } = knock;
    let push = push.expect("a push");
    assert_eq!(victim, EntityId(41));
    let flat = push[0].hypot(push[2]);
    assert!(
        (flat - 0.5).abs() < 1e-3 && (push[1] - 2.5).abs() < 1e-3,
        "{push:?}"
    );
    let vfx = told.iter().any(|(ms, event)| {
        matches!(event, WorldEvent::EffectAdded { holder, prefab, .. }
            if *ms == at && *holder == EntityId(41) && prefab.ends_with("gleemur_knockback_vfx"))
    });
    assert!(vfx, "the knock's vfx at {at}");
    let knocked = WorldEvent::Critter(knock);
    let frames = f.host.encode(&knocked, ALICE, &Default::default(), None);
    let names: Vec<String> = frames.iter().flat_map(|(frame, _)| names(frame)).collect();
    assert_eq!(
        names,
        ["OnDamageDealt", "AddExternalVelocityLocal", "CancelFishing"]
    );

    // The cragglepod's milk, back 10 s later.
    let blocks = &f.host.registry.content().blocks;
    let path_of = |block: &Block| match block {
        Block::Palette(id) => blocks.get(*id).map(|entry| entry.key.path.clone()),
        _ => None,
    };
    let is = |block: &Block, end: &str| path_of(block).is_some_and(|path| path.ends_with(end));
    let changes: Vec<_> = (told.iter())
        .filter_map(|(ms, event)| match event {
            WorldEvent::BlocksChanged(changes) => Some((*ms, changes)),
            _ => None,
        })
        .collect();
    let milk = changes.iter().find_map(|(ms, changes)| {
        let put: Vec<_> = (changes.iter())
            .filter(|change| is(&change.block, "gameplay/milk"))
            .map(|change| change.pos)
            .collect();
        (!put.is_empty()).then_some((*ms, put))
    });
    let (put_at, cells) = milk.expect("the cragglepod's milk");
    let back = changes.iter().find_map(|(ms, changes)| {
        let restores = (changes.iter())
            .any(|change| cells.contains(&change.pos) && !is(&change.block, "gameplay/milk"));
        (*ms > put_at && restores).then_some(*ms)
    });
    let back = back.expect("the milk restored");
    assert!(
        (9_960..=10_080).contains(&(back - put_at)),
        "{put_at} {back}"
    );

    // The qubrik's anti-gravity: the 3 × 3 columns about its feet, held by itself, back 8 s later.
    // (Its first act goes with its birth; the next follow its aura's fires.)
    let home = spot(-8.0, 4.0);
    let lift = changes
        .iter()
        .filter(|(ms, _)| *ms > 1000)
        .find_map(|(ms, changes)| {
            let put: Vec<_> = (changes.iter())
                .filter(|change| is(&change.block, "anti_gravity_up"))
                .map(|change| change.pos)
                .collect();
            (!put.is_empty()).then_some((*ms, put))
        });
    let (lifted_at, lifted) = lift.expect("the qubrik's anti-gravity cells");
    let about = |pos: &libretrv_world::BlockPos| {
        (pos.x as f32 + 0.5 - home[0]).abs() <= 1.0 && (pos.z as f32 + 0.5 - home[2]).abs() <= 1.0
    };
    assert!(lifted.iter().all(about), "{lifted:?}");
    let held = told.iter().any(|(ms, event)| {
        matches!(event, WorldEvent::EffectAdded { holder, prefab, .. }
            if *ms == lifted_at && *holder != EntityId(41)
                && prefab.ends_with("qubrik_spawn_antigravity"))
    });
    assert!(held, "the qubrik holds its converter at {lifted_at}");
    let dropped = changes.iter().find_map(|(ms, changes)| {
        let restores = (changes.iter())
            .any(|change| lifted.contains(&change.pos) && !is(&change.block, "anti_gravity_up"));
        (*ms > lifted_at && restores).then_some(*ms)
    });
    let dropped = dropped.expect("the anti-gravity restored");
    assert!(
        (7_960..=8_080).contains(&(dropped - lifted_at)),
        "{lifted_at} {dropped}"
    );

    // Never hurt: no hit on her but the drain's.
    let hurt = told.iter().find_map(|(ms, event)| match event {
        WorldEvent::PlayerHurt { .. } => Some((*ms, "PlayerHurt")),
        WorldEvent::Explorer(ExplorerEvent::Hit { drained: false, .. }) => Some((*ms, "Hit")),
        _ => None,
    });
    assert_eq!(hurt, None);
}

//! The kinds on made-up prefabs built through libretrv-content's structs, in a hub of the
//! registry with made-up players and mobs: the stun on mobs and
//! players, a root, the damage over time's start hit, ticks and end hit, damage type 4, the hits
//! that take nothing, a player's hit window, and the shield on every hit path. Every number is
//! made up.

use crate::data::Data;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{
    ClassGear, DamageInfo, DamageOverTime, DamageParameters, EffectBase, EffectDetail, FuelDef,
    FuelDefs, FuelMode, FuelTiers, HitOverride, Modifier, Prefab, Prefabs, Pulse, Shield,
    SpawnPrefabs, StatEffect, Stun, prefab_key,
};
use libretrv_store::{Store, WorldId};

use crate::combat::{HitForm, HitKind};
use crate::effects::dot::DotPart;
use crate::effects::{Application, EffectMap, EffectStore, Outcome, SpawnRequest, Via};
use crate::events::{EntityId, GrownHit, Outgoing, SessionId, WorldEvent};
use crate::instance::{Hit, Instance, Rolls};
use crate::mobs::sheet::MobModifier;
use crate::mobs::{MobAttack, MobSeed, firefly_attack, firefly_bullet};
use crate::registry::Registry;
use crate::stats::{MAX_HEALTH, op};
use crate::test_rig::*;
use crate::{
    BlockCatalog, ClassCatalog, EngineMelee, PlayerSeed, Position, Rotation, Strike, WorldContent,
};

// made-up prefabs

const STUN: &str = "abilities/test/stun";
const LONG_STUN: &str = "abilities/test/long_stun";
const ROOT: &str = "abilities/test/root";
const DOT: &str = "abilities/test/burn";
const BOOST: &str = "abilities/test/boost";
const WARD: &str = "abilities/test/ward";
const WEAKEN: &str = "abilities/test/weaken";
const MARK: &str = "abilities/test/mark";
const BUFFED: &str = "abilities/test/buffed";
const BUFFED_TIERS: &str = "abilities/test/buffed_tiers";
const THIRD: &str = "abilities/test/third";
/// The fuel type the buffed swing's tiers follow and its hit spends.
const POOL: u32 = 9;

/// A stun (0x1E4) of `duration`, × `player_factor` on a player.
fn stun(path: &str, duration: f32, player_factor: f32) -> Prefab {
    prefab(
        path,
        0x1E4,
        EffectBase {
            player_factor,
            ..base(duration)
        },
        EffectDetail::Stun(Stun {
            freezes_animation: true,
            field_3: false,
        }),
    )
}

/// A stat effect (0x110) of `duration` with `modifiers`, the effect their source.
fn stats(path: &str, duration: f32, modifiers: Vec<Modifier>) -> Prefab {
    prefab(
        path,
        0x110,
        base(duration),
        EffectDetail::Stats(StatEffect {
            modifiers,
            holder_is_source: false,
        }),
    )
}

/// A root: MovementSpeed × 0 for `duration`.
fn root(path: &str, duration: f32) -> Prefab {
    stats(
        path,
        duration,
        vec![modifier(8, op::MULTIPLY, 0.0, "testroot")],
    )
}

/// A hit of `flat` + `factor` × the stat of `damage_type`, putting `on_hit` on its target.
fn hit(flat: i64, damage_type: i64, factor: f32, on_hit: &str) -> DamageParameters {
    DamageParameters {
        hit: DamageInfo {
            flat,
            damage_type,
            factor,
            ..DamageInfo::DEFAULT
        },
        on_hit: if on_hit.is_empty() {
            String::new()
        } else {
            prefab_key(on_hit)
        },
        second_effect: String::new(),
    }
}

/// A damage over time (0x138) of `duration` ticking every `interval`.
fn dot(
    path: &str,
    duration: f32,
    interval: f64,
    start: DamageParameters,
    tick: DamageParameters,
    end: DamageParameters,
) -> Prefab {
    prefab(
        path,
        0x138,
        base(duration),
        EffectDetail::Damage(Box::new(DamageOverTime {
            start,
            end,
            tick,
            interval,
            modifiers: Vec::new(),
            growth: 0.0,
            pvp_only: false,
        })),
    )
}

/// A shield that clamps every hit of at least `threshold` of the holder's maximum to nothing,
/// counting `uses` (negative: no limit), going after them when `consumed`.
fn shield(uses: i64, threshold: f32, consumed: bool) -> Shield {
    Shield {
        uses,
        threshold,
        field_6: String::new(),
        field_7: -1.0,
        consumed,
        field_11: false,
        clamp_min: 0.0,
        clamp_max: 0.0,
        min_distance: 0,
        max_distance: 0,
    }
}

/// A PvP hub of the one prefab `ward` where Alice (session 1) holds it from the start and Bob
/// (session 2) stands by: the rig, Alice and Bob.
fn warded_duel(ward: Prefab) -> (Rig, EntityId, EntityId) {
    let mut rig = Rig::new([ward], Some(1));
    let alice = rig.join(1);
    let bob = rig.join(2);
    rig.pvp();
    rig.apply(alice, alice, WARD, Via::Applier, 0);
    (rig, alice, bob)
}

fn ward(path: &str, duration: f32, mods: Vec<Modifier>, shield: Shield) -> Prefab {
    prefab(
        path,
        0x106,
        base(duration),
        EffectDetail::Shield {
            stats: StatEffect {
                modifiers: mods,
                holder_is_source: false,
            },
            shield,
        },
    )
}

/// The ward's halving: IncomingDamageMod (stat 11) Add −0.5.
fn halving() -> Vec<Modifier> {
    vec![modifier(11, op::ADD, -0.5, "testward")]
}

/// A hit of `flat` alone.
fn flat(flat: i64) -> DamageInfo {
    DamageInfo {
        flat,
        damage_type: -1,
        ..DamageInfo::DEFAULT
    }
}

// the rig

/// The made-up players' stats: physical damage 100, spell damage 200, maximum health 10,000.
const PHYSICAL: f32 = 100.0;
const SPELL: f32 = 200.0;
const PLAYER_HEALTH: f64 = 10_000.0;

/// A hub with the effects `prefabs` and the firefly's bullet, its one class preferring
/// `preferred` (f18).
struct Rig {
    store: Store,
    registry: Registry,
    world: WorldId,
    t0: Instant,
}

impl Rig {
    fn new(prefabs: impl IntoIterator<Item = Prefab>, preferred: Option<i64>) -> Self {
        let mut store = Store::open_in_memory().unwrap();
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let gear = BTreeMap::from([(
            "knight".to_owned(),
            ClassGear {
                preferred_damage_type: preferred,
                ..ClassGear::default()
            },
        )]);
        let pool = FuelDef {
            max: 100.0,
            mode: FuelMode::Keep,
            rate: 0.0,
            flags: Vec::new(),
        };
        let content = Arc::new(
            WorldContent::new(
                blocks,
                ClassCatalog::from_classes(&[class("knight")]).unwrap(),
            )
            .with_prefabs(Prefabs::from_prefabs(
                prefabs.into_iter().chain([firefly_bullet()]),
            ))
            .with_class_gear(gear)
            .with_fuels(FuelDefs::from_defs([(POOL, pool)])),
        );
        let factory = flat_hub(&content.blocks);
        let mut registry = registry(content, factory);
        let world = registry.ensure_hub(&mut store).unwrap();
        Self {
            store,
            registry,
            world,
            t0: Instant::now(),
        }
    }

    /// The player of `session`, a made-up account with the made-up stats, in the hub: its
    /// entity.
    fn join(&mut self, session: u64) -> EntityId {
        self.join_seeded(session, |seed| seed)
    }

    /// [`Rig::join`] with the seed as `seeded` makes it.
    fn join_seeded(
        &mut self,
        session: u64,
        seeded: impl FnOnce(PlayerSeed) -> PlayerSeed,
    ) -> EntityId {
        let mut seed = PlayerSeed::new(account(&mut self.store, session));
        seed.base_stats[crate::combat::PHYSICAL_DAMAGE] = PHYSICAL;
        seed.base_stats[crate::combat::SPELL_DAMAGE] = SPELL;
        seed.base_stats[MAX_HEALTH] = PLAYER_HEALTH as f32;
        self.registry
            .join_hub(&mut self.store, SessionId(session), seeded(seed))
            .unwrap();
        self.registry.player(SessionId(session)).unwrap().entity
    }

    /// `count` mobs of `seed` beside `session`'s player, born at the rig's start.
    fn mobs(&mut self, session: u64, seed: MobSeed, count: usize) -> Vec<EntityId> {
        spawn(&mut self.registry, session, seed, count, self.t0)
    }

    /// One melee mob of `health` beside `session`'s player.
    fn mob(&mut self, session: u64, health: f64) -> EntityId {
        self.mobs(session, MobSeed::new("testmob", Data::builtin(), health), 1)[0]
    }

    /// One shooting mob beside `session`'s player.
    fn fly(&mut self, session: u64) -> EntityId {
        let seed = MobSeed::new("testfly", Data::builtin(), 1e9)
            .with_attack(MobAttack::Ranged(firefly_attack()));
        self.mobs(session, seed, 1)[0]
    }

    fn at(&self, ms: u64) -> Instant {
        self.t0 + Duration::from_millis(ms)
    }

    fn instance(&mut self) -> &mut Instance {
        self.registry.instance_mut(self.world).unwrap()
    }

    fn view(&self) -> &Instance {
        self.registry.instance(self.world).unwrap()
    }

    fn effects(&self) -> &EffectStore {
        self.view().effects()
    }

    fn apply(
        &mut self,
        holder: EntityId,
        caster: EntityId,
        prefab: &str,
        via: Via,
        ms: u64,
    ) -> Application {
        let now = self.at(ms);
        self.instance()
            .sim
            .apply((holder, caster, None), prefab, via, now)
    }

    /// The registry's ticks after `from` up to `to`, on the 40 ms grid from the rig's start: each
    /// event with its tick's time.
    fn run(&mut self, from: u64, to: u64) -> Vec<(u64, Outgoing)> {
        let mut events = Vec::new();
        let mut ms = (from / 40 + 1) * 40;
        while ms <= to {
            let now = self.at(ms);
            events.extend(self.registry.tick(now).into_iter().map(|out| (ms, out)));
            ms += 40;
        }
        events
    }

    /// `session`'s player steps by `dx` and `dz` from where it stands.
    fn step(&mut self, session: u64, dx: f32, dz: f32) {
        let here = self.view().player(SessionId(session)).unwrap().position;
        self.registry
            .move_player(
                SessionId(session),
                Position::new(here.x + dx, here.y, here.z + dz),
                Rotation::default(),
                [0.0; 3],
            )
            .unwrap();
    }

    /// `session`'s player stands at `x`, `z`, at its height.
    fn place(&mut self, session: u64, x: f32, z: f32) {
        let here = self.view().player(SessionId(session)).unwrap().position;
        self.registry
            .move_player(
                SessionId(session),
                Position::new(x, here.y, z),
                Rotation::default(),
                [0.0; 3],
            )
            .unwrap();
    }

    fn pvp(&mut self) {
        pvp(&mut self.registry, &mut self.store, self.world);
    }

    fn strike(
        &mut self,
        session: u64,
        strike: Strike,
        damage: DamageInfo,
        ms: u64,
    ) -> Vec<Outgoing> {
        let now = self.at(ms);
        self.registry
            .strike(SessionId(session), strike, Some(&damage), now, &|_| true)
            .unwrap()
            .events
    }

    fn movement_factor(&self, mob: EntityId) -> f32 {
        self.view().mob_sheet(mob).unwrap().movement_factor()
    }
}

/// The timed events of `events` to `session`.
fn timed(events: &[(u64, Outgoing)], session: u64) -> Vec<(u64, &WorldEvent)> {
    events
        .iter()
        .filter(|(_, out)| out.to == SessionId(session))
        .map(|(ms, out)| (*ms, &out.event))
        .collect()
}

/// How many swings `mob` made in `events` to session 1.
fn swings(events: &[(u64, Outgoing)], mob: EntityId) -> usize {
    timed(events, 1)
        .into_iter()
        .filter(|(_, event)| matches!(event, WorldEvent::MobAttack { mob: who, .. } if *who == mob))
        .count()
}

/// How many bullets `mob` shot in `events` to session 1.
fn shots(events: &[(u64, Outgoing)], mob: EntityId) -> usize {
    timed(events, 1)
        .into_iter()
        .filter(
            |(_, event)| matches!(event, WorldEvent::BulletFired { owner, .. } if *owner == mob),
        )
        .count()
}

/// The velocities `mob` was told to move at in `events` to session 1.
fn moves(events: &[(u64, Outgoing)], mob: EntityId) -> Vec<[f32; 3]> {
    timed(events, 1)
        .into_iter()
        .filter_map(|(_, event)| match event {
            WorldEvent::MobMoved {
                mob: who, velocity, ..
            } if *who == mob => Some(*velocity),
            _ => None,
        })
        .collect()
}

/// The position and velocity of `mob`'s last move in `events` to session 1.
fn last_move(events: &[(u64, Outgoing)], mob: EntityId) -> Option<([f32; 3], [f32; 3])> {
    timed(events, 1)
        .into_iter()
        .rev()
        .find_map(|(_, event)| match event {
            WorldEvent::MobMoved {
                mob: who,
                position,
                velocity,
                ..
            } if *who == mob => Some((*position, *velocity)),
            _ => None,
        })
}

/// The hits `attacker` made on players in `events` to session 1: victim, amount, form.
fn hurts(events: &[(u64, Outgoing)], attacker: EntityId) -> Vec<(EntityId, f64, HitForm)> {
    timed(events, 1)
        .into_iter()
        .filter_map(|(_, event)| match event {
            WorldEvent::PlayerHurt {
                victim,
                attacker: who,
                amount,
                form,
                ..
            } if *who == attacker => Some((*victim, *amount, *form)),
            _ => None,
        })
        .collect()
}

/// The hits on `mob` in `events` to `session`: when, amount, form, kind.
fn mob_hits(
    events: &[(u64, Outgoing)],
    session: u64,
    mob: EntityId,
) -> Vec<(u64, f64, HitForm, HitKind)> {
    timed(events, session)
        .into_iter()
        .filter_map(|(ms, event)| match event {
            WorldEvent::MobHit {
                mob: hit,
                amount,
                form,
                kind,
                ..
            } if *hit == mob => Some((ms, *amount, *form, *kind)),
            _ => None,
        })
        .collect()
}

/// The hits that took nothing in `events` to `session`: when, attacker, target.
fn nothing(events: &[(u64, Outgoing)], session: u64) -> Vec<(u64, EntityId, EntityId)> {
    timed(events, session)
        .into_iter()
        .filter_map(|(ms, event)| match event {
            WorldEvent::NothingDealt { attacker, target } => Some((ms, *attacker, *target)),
            _ => None,
        })
        .collect()
}

/// `events` as they come at one moment, timed with it.
fn now(events: Vec<Outgoing>, ms: u64) -> Vec<(u64, Outgoing)> {
    events.into_iter().map(|out| (ms, out)).collect()
}

const EFFECT: HitForm = HitForm::Effect {
    names_holder: false,
    flags: 1,
};

// the stun

#[test]
fn a_stunned_mob_neither_moves_nor_swings_for_its_duration_and_then_does_again() {
    let mut rig = Rig::new([stun(STUN, 2.0, 1.0)], Some(1));
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    // It wakes, runs to Alice and swings at her.
    let before = rig.run(0, 3_000);
    assert!(swings(&before, mob) > 0);
    rig.apply(mob, alice, STUN, Via::Hit, 3_000);
    // Alice circles it within its reach where it stands swinging at her: a mob that was only
    // rooted would turn to her and swing.
    let ([x, _, z], velocity) = last_move(&before, mob).expect("a MobMoved before the stun");
    assert_eq!(velocity, [0.0; 3]);
    let mut during = Vec::new();
    for (step, ms) in (3_000..5_000).step_by(200).enumerate() {
        let angle = step as f32 * std::f32::consts::FRAC_PI_2;
        rig.place(1, x + 1.2 * angle.cos(), z + 1.2 * angle.sin());
        during.extend(rig.run(ms, ms + 200));
    }
    assert_eq!(swings(&during, mob), 0, "{during:?}");
    assert!(hurts(&during, mob).is_empty());
    assert!(
        moves(&during, mob)
            .iter()
            .all(|velocity| *velocity == [0.0; 3]),
        "{:?}",
        moves(&during, mob)
    );
    assert!(moves(&during, mob).len() <= 1);
    assert!(!timed(&during, 1).iter().any(|(_, event)| matches!(
        event,
        WorldEvent::MobTurned { mob: who, .. } | WorldEvent::MobPosition { mob: who, .. }
            | WorldEvent::MobState { mob: who, .. } if *who == mob
    )));
    // The stun ends at the first tick past 5 s, and Alice steps away: the mob runs after her and
    // swings again.
    rig.step(1, -8.0, 0.0);
    let after = rig.run(5_000, 8_000);
    let running = moves(&after, mob);
    assert!(
        running
            .iter()
            .any(|velocity| (velocity[0].hypot(velocity[2]) - chase_speed()).abs() < 1e-3),
        "{running:?}"
    );
    assert!(swings(&after, mob) > 0);
}

#[test]
fn a_stunned_shooter_shoots_nothing_for_its_duration_and_then_shoots_again() {
    let mut rig = Rig::new([stun(STUN, 3.0, 1.0)], Some(1));
    let alice = rig.join(1);
    let fly = rig.fly(1);
    let before = rig.run(0, 3_000);
    assert!(shots(&before, fly) > 0);
    rig.apply(fly, alice, STUN, Via::Hit, 3_000);
    let during = rig.run(3_000, 6_000);
    assert_eq!((shots(&during, fly), swings(&during, fly)), (0, 0));
    let after = rig.run(6_000, 10_000);
    assert!(shots(&after, fly) > 0);
}

#[test]
fn a_stun_puts_stuneffect_on_the_mobs_sheet_and_its_ai_bit_until_its_last_stun_ends() {
    let mut rig = Rig::new([stun(STUN, 1.0, 1.0), stun(LONG_STUN, 2.0, 1.0)], Some(1));
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1, 1e9);
    let applied = rig.apply(mob, alice, STUN, Via::Hit, 100);
    let id = added(applied.outcome());
    let [
        WorldEvent::EffectAdded { effect, .. },
        WorldEvent::MobSheetChanged { change, .. },
        WorldEvent::MobAiFlags {
            mob: flagged,
            flags,
        },
    ] = to(&applied.events, 2)[..]
    else {
        panic!("{:?}", applied.events);
    };
    assert_eq!((*effect, *flagged, *flags), (id, mob, 2));
    // `stuneffect`: MovementSpeed op 4 × 0, the stun its source.
    let (key, entry) = &change.added[0];
    assert_eq!(
        (
            entry.modifier.stat,
            entry.modifier.op,
            entry.modifier.amount,
            entry.modifier.label.as_str(),
            entry.source
        ),
        (8, op::MULTIPLY, 0.0, "stuneffect", id.0 as i64)
    );
    assert!(rig.effects().get(id).unwrap().state.stunned);
    assert_eq!(rig.movement_factor(mob), 0.0);
    // A second stun while the first holds sets no bit again.
    let longer = rig.apply(mob, alice, LONG_STUN, Via::Hit, 200);
    assert!(
        !to(&longer.events, 1)
            .iter()
            .any(|event| matches!(event, WorldEvent::MobAiFlags { .. }))
    );
    // A later arrival is shown the bit.
    rig.join(3);
    let shown = rig.registry.show_mobs(SessionId(3), rig.at(300)).unwrap();
    assert!(to(&shown, 3).contains(&&WorldEvent::MobAiFlags { mob, flags: 2 }));
    // The first's end takes its `stuneffect` off, not the bit, which goes with the second's.
    let first = rig.run(300, 1_200);
    let told = timed(&first, 2);
    assert!(told.iter().any(|(ms, event)| *ms == 1_120
        && matches!(event, WorldEvent::MobSheetChanged { change, .. } if change.removed == [*key])));
    assert!(
        !told
            .iter()
            .any(|(_, event)| matches!(event, WorldEvent::MobAiFlags { .. }))
    );
    let second = rig.run(1_200, 2_400);
    assert!(timed(&second, 2).contains(&(2_240, &WorldEvent::MobAiFlags { mob, flags: 0 })));
    assert_eq!(rig.movement_factor(mob), 1.0);
}

#[test]
fn a_stun_on_a_player_holds_for_its_duration_times_f7_with_stuneffect_on_its_stats() {
    let mut rig = Rig::new([stun(STUN, 2.0, 0.7)], Some(1));
    let alice = rig.join(1);
    rig.join(2);
    let applied = rig.apply(alice, alice, STUN, Via::Hit, 0);
    let id = added(applied.outcome());
    assert!(rig.effects().get(id).unwrap().state.stunned);
    let [
        WorldEvent::EffectAdded { .. },
        WorldEvent::EffectStatsChanged {
            player,
            effect,
            source,
            change,
        },
    ] = to(&applied.events, 2)[..]
    else {
        panic!("{:?}", applied.events);
    };
    assert_eq!((*player, *effect, *source), (alice, id, id));
    let stuneffect = &change.added[0].1;
    assert_eq!(
        (
            stuneffect.stat,
            stuneffect.op,
            stuneffect.amount,
            stuneffect.label.as_str()
        ),
        (8, op::MULTIPLY, 0.0, "stuneffect")
    );
    // 2 s × 0.7: held at 1.36 s, gone by 1.44 s with its mods.
    let held = rig.run(0, 1_360);
    assert!(rig.effects().get(id).is_some(), "{held:?}");
    let ended = rig.run(1_360, 1_440);
    assert!(rig.effects().get(id).is_none());
    assert!(timed(&ended, 1).iter().any(|(_, event)| matches!(
        event,
        WorldEvent::EffectStatsChanged { effect, change, .. } if *effect == id && change.removed.len() == 1
    )));
}

#[test]
fn a_rooted_mob_sends_no_mob_moved_while_rooted_and_walks_its_course_after() {
    let mut rig = Rig::new([root(ROOT, 1.0)], Some(1));
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    // Alice stands 11 blocks off: the mob wakes and runs after her, along −x.
    rig.step(1, -8.0, 0.0);
    let running = |velocity: &[f32; 3]| {
        velocity[0] < 0.0 && (velocity[0].hypot(velocity[2]) - chase_speed()).abs() < 1e-3
    };
    let chase = rig.run(0, 400);
    assert!(
        moves(&chase, mob).iter().any(running),
        "{:?}",
        moves(&chase, mob)
    );
    rig.apply(mob, alice, ROOT, Via::Hit, 400);
    // Rooted: one stop where it stands, and nothing more until the root's end.
    let rooted = rig.run(400, 1_400);
    assert_eq!(moves(&rooted, mob), [[0.0; 3]]);
    assert!(!timed(&rooted, 1).iter().any(|(_, event)| matches!(
        event,
        WorldEvent::MobPosition { mob: who, .. } if *who == mob
    )));
    // The root ends at the first tick past 1.4 s: it runs on the course it meant.
    let after = rig.run(1_400, 1_480);
    let [velocity] = moves(&after, mob)[..] else {
        panic!("{:?}", moves(&after, mob));
    };
    assert!(running(&velocity), "{velocity:?}");
}

// the damage over time

#[test]
fn a_damage_over_time_gives_its_start_hit_its_ticks_on_its_grid_and_its_end() {
    let burn = dot(
        DOT,
        3.5,
        0.5,
        hit(10, 1, 1.0, STUN),
        hit(0, 4, 0.5, ""),
        hit(0, 4, 0.0, ""),
    );
    let mut rig = Rig::new([burn, stun(STUN, 1.0, 1.0)], Some(1));
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1, 1e9);
    let applied = rig.apply(mob, alice, DOT, Via::Applier, 20);
    let id = added(applied.outcome());
    let told = to(&applied.events, 2);
    // Its add carries its first tick, the start + s1.f5.
    assert!(matches!(
        told[0],
        WorldEvent::EffectAdded { effect, map: EffectMap::F1, next_tick: Some(next), .. }
            if *effect == id && *next == rig.at(520)
    ));
    // The start hit in the effect form, 10 + 1.0 × spell damage, then the stun its f16 puts in
    // map f0.
    let start = now(applied.events.clone(), 20);
    assert_eq!(
        mob_hits(&start, 2, mob),
        [(20, 210.0, EFFECT, HitKind::Ability)]
    );
    assert!(told.iter().any(|event| matches!(
        event,
        WorldEvent::EffectAdded { prefab, map: EffectMap::F0, .. } if *prefab == prefab_key(STUN)
    )));
    assert!(told.contains(&&WorldEvent::MobAiFlags { mob, flags: 2 }));
    // The ticks, type 4 resolved to spell damage, 0.5 × 200, on the grid from 20 ms: each at the
    // first tick at or past its point, a late one (1.04 s for 1.02 s) moving none after it, and
    // none on the point of its end.
    let later = rig.run(20, 4_000);
    let ticks: Vec<(u64, f64)> = mob_hits(&later, 2, mob)
        .into_iter()
        .map(|(ms, amount, form, kind)| {
            assert_eq!((form, kind), (EFFECT, HitKind::Ability));
            (ms, amount)
        })
        .collect();
    assert_eq!(
        ticks,
        [520, 1_040, 1_520, 2_040, 2_520, 3_040].map(|ms| (ms, 100.0))
    );
    // The end at the first tick past 3.52 s: its hit takes nothing, which tells Alice alone.
    assert_eq!(nothing(&later, 1), [(3_560, alice, mob)]);
    assert!(nothing(&later, 2).is_empty());
    assert!(timed(&later, 2).iter().any(|(ms, event)| *ms == 3_560
        && matches!(event, WorldEvent::EffectRemoved { effect, .. } if *effect == id)));
}

#[test]
fn a_damage_over_times_ticks_read_its_casters_stats_as_they_are_at_each_tick() {
    let burn = dot(
        DOT,
        5.0,
        0.5,
        hit(0, -1, 0.0, ""),
        hit(0, 4, 0.5, ""),
        hit(0, -1, 0.0, ""),
    );
    let boost = stats(BOOST, 10.0, vec![modifier(1, op::ADD, 100.0, "testboost")]);
    let mut rig = Rig::new([burn, boost], Some(1));
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    rig.apply(mob, alice, DOT, Via::Applier, 0);
    let before = rig.run(0, 1_100);
    let amounts = |events: &[(u64, Outgoing)]| -> Vec<f64> {
        mob_hits(events, 1, mob)
            .into_iter()
            .map(|(_, amount, ..)| amount)
            .collect()
    };
    assert_eq!(amounts(&before), [100.0, 100.0]);
    // Alice's spell damage rises by 100: the next ticks take 0.5 × 300.
    rig.apply(alice, alice, BOOST, Via::Applier, 1_100);
    let after = rig.run(1_100, 2_100);
    assert_eq!(amounts(&after), [150.0, 150.0]);
}

#[test]
fn a_damage_over_times_end_hit_is_skipped_when_its_holder_died() {
    let burn = dot(
        DOT,
        2.0,
        0.5,
        hit(0, -1, 0.0, ""),
        hit(400, -1, 0.0, ""),
        hit(7, -1, 0.0, ""),
    );
    let mut rig = Rig::new([burn], Some(1));
    let alice = rig.join(1);
    let frail = rig.mob(1, 1_000.0);
    let whole = rig.mob(1, 1e9);
    rig.apply(frail, alice, DOT, Via::Applier, 20);
    rig.apply(whole, alice, DOT, Via::Applier, 20);
    let events = rig.run(20, 3_000);
    let amounts = |mob| -> Vec<(u64, f64)> {
        mob_hits(&events, 1, mob)
            .into_iter()
            .map(|(ms, amount, ..)| (ms, amount))
            .collect()
    };
    // The living holder's end hit lands at the first tick past its end, 2.02 s.
    assert_eq!(
        amounts(whole),
        [(520, 400.0), (1_040, 400.0), (1_520, 400.0), (2_040, 7.0)]
    );
    // The third tick kills the frail one, whose end gives no hit; its caster gains the kill.
    assert_eq!(
        amounts(frail),
        [(520, 400.0), (1_040, 400.0), (1_520, 400.0)]
    );
    assert!(timed(&events, 1).iter().any(|(ms, event)| *ms == 1_520
        && matches!(event, WorldEvent::ExperienceGained { player, .. } if *player == alice)));
}

#[test]
fn with_deaths_off_an_effects_hit_knocks_its_player_out_between_ticks_and_in_a_world_opened_after()
{
    let burn = || {
        dot(
            DOT,
            2.0,
            0.5,
            hit(1_000_000, -1, 0.0, ""),
            hit(0, -1, 0.0, ""),
            hit(0, -1, 0.0, ""),
        )
    };
    let knocked_out = |rig: &mut Rig| {
        let alice = rig.join(1);
        let bob = rig.join(2);
        let carol = rig.join(3);
        // The first start hit is saved, the second, past its hit window, knocks him out.
        rig.apply(bob, carol, DOT, Via::Applier, 10);
        let applied = now(rig.apply(bob, alice, DOT, Via::Applier, 310).events, 310);
        let told = timed(&applied, 2);
        assert!(
            told.iter().any(|(_, event)| matches!(
                event,
                WorldEvent::PlayerHurt { victim, .. } if *victim == bob
            )),
            "{told:?}"
        );
        assert!(told.iter().any(
            |(_, event)| matches!(event, WorldEvent::Knockout { victim, .. } if *victim == bob)
        ));
        assert!(!rig.registry.is_dead(SessionId(2)));
    };
    // Switched off while the hub is open, with no tick since: the start hit at the apply reads it.
    let mut rig = Rig::new([burn()], Some(1));
    rig.registry.set_player_death(false);
    knocked_out(&mut rig);
    // Switched off before the hub opens again: the new instance takes it.
    let mut rig = Rig::new([burn()], Some(1));
    rig.registry.set_player_death(false);
    assert!(rig.registry.unload(&mut rig.store, rig.world).unwrap());
    rig.registry.load(&mut rig.store, rig.world).unwrap();
    knocked_out(&mut rig);
    // With deaths on, the same second hit kills.
    let mut rig = Rig::new([burn()], Some(1));
    let alice = rig.join(1);
    let bob = rig.join(2);
    let carol = rig.join(3);
    rig.apply(bob, carol, DOT, Via::Applier, 10);
    rig.apply(bob, alice, DOT, Via::Applier, 310);
    assert!(rig.registry.is_dead(SessionId(2)));
}

#[test]
fn a_dead_players_damage_over_time_ends_with_no_end_hit_waiting_and_a_living_ones_with_one() {
    let burn = dot(
        DOT,
        5.0,
        0.5,
        hit(0, -1, 0.0, ""),
        hit(0, -1, 0.0, ""),
        hit(7, -1, 0.0, ""),
    );
    let mut rig = Rig::new([burn], Some(1));
    let alice = rig.join(1);
    let bob = rig.join(2);
    let carol = rig.join(3);
    rig.pvp();
    rig.apply(bob, alice, DOT, Via::Applier, 0);
    let carols = added(rig.apply(carol, alice, DOT, Via::Applier, 0).outcome());
    // Carol steps out of reach; Alice's second strike, past the first's hit window, kills Bob,
    // her first being saved.
    rig.step(3, 20.0, 0.0);
    rig.strike(1, Strike::Ability, flat(1_000_000), 50);
    let killed = rig.strike(1, Strike::Ability, flat(1_000_000), 350);
    assert!(
        to(&killed, 1)
            .iter()
            .any(|event| matches!(event, WorldEvent::PlayerDied { victim, .. } if *victim == bob))
    );
    assert!(rig.effects().hits.is_empty());
    // His ends with the dead's, told, and leaves no end hit waiting.
    let soon = rig.at(380);
    let ended = rig.instance().sim.tick_effects(soon);
    assert!(
        to(&ended, 1).iter().any(
            |event| matches!(event, WorldEvent::EffectRemoved { holder, .. } if *holder == bob)
        )
    );
    assert!(rig.effects().hits.is_empty());
    // Carol's, at its expiry, leaves hers, after the nine ticks of its grid it still owed (no
    // tick of the damage over time ran in between).
    let expiry = rig.at(5_040);
    rig.instance().sim.tick_effects(expiry);
    let waiting: Vec<(DotPart, EntityId, EntityId)> = rig
        .effects()
        .hits
        .iter()
        .map(|hit| (hit.part, hit.holder, hit.effect))
        .collect();
    let mut owed = vec![(DotPart::Tick, carol, carols); 9];
    owed.push((DotPart::End, carol, carols));
    assert_eq!(waiting, owed);
}

#[test]
fn a_damage_over_time_that_expires_after_a_stall_gives_the_ticks_it_owed_before_its_end() {
    let burn = dot(
        DOT,
        3.5,
        0.5,
        hit(0, -1, 0.0, ""),
        hit(100, -1, 0.0, ""),
        hit(7, -1, 0.0, ""),
    );
    let mut rig = Rig::new([burn], Some(1));
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    rig.apply(mob, alice, DOT, Via::Applier, 0);
    let amounts = |events: Vec<Outgoing>, ms| -> Vec<f64> {
        mob_hits(&now(events, ms), 1, mob)
            .into_iter()
            .map(|(_, amount, ..)| amount)
            .collect()
    };
    // Ticks at 2.99 s and, after a stall, at 3.6 s, past the end at 3.5 s: the point at 3.0 s
    // still lands, before the end hit.
    let early = rig.registry.tick(rig.at(2_990));
    assert_eq!(amounts(early, 2_990), [100.0; 5]);
    let late = rig.registry.tick(rig.at(3_600));
    assert_eq!(amounts(late, 3_600), [100.0, 7.0]);
}

#[test]
fn the_spawns_an_effect_hits_f16_asks_for_go_out_with_its_landing() {
    const BLAST: &str = "abilities/test/spawner";
    let spawner = prefab(
        BLAST,
        0x11A,
        base(-1.0),
        EffectDetail::Spawn(SpawnPrefabs {
            spawn_type: 0,
            rank: 0,
            place: "Basic".to_owned(),
            random: None,
            ring: None,
            prefabs: vec![prefab_key("abilities/test/blast")],
            stats: vec![1],
            field_14: Vec::new(),
            flags: [true, true, true, false, false, false],
            ..SpawnPrefabs::default()
        }),
    );
    let burn = dot(
        DOT,
        1.0,
        0.5,
        hit(10, -1, 0.0, BLAST),
        hit(10, -1, 0.0, BLAST),
        hit(0, -1, 0.0, ""),
    );
    let mut rig = Rig::new([burn, spawner], Some(1));
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    // The start hit's, in the apply's spawns.
    let applied = rig.apply(mob, alice, DOT, Via::Applier, 0);
    let spawned = |spawns: &[SpawnRequest]| -> Vec<(String, EntityId, EntityId)> {
        spawns
            .iter()
            .map(|spawn| (spawn.prefab.clone(), spawn.holder, spawn.caster))
            .collect()
    };
    assert_eq!(spawned(&applied.spawns), [(prefab_key(BLAST), mob, alice)]);
    // A tick's, in the tick's landing.
    let soon = rig.at(520);
    let landed = rig.instance().sim.tick_damage(soon);
    assert_eq!(spawned(&landed.spawns), [(prefab_key(BLAST), mob, alice)]);
}

/// A player's damage over time slows its holder while held and grows at each refresh.
#[test]
fn a_players_damage_over_time_slows_its_holder_while_held_and_grows_at_each_refresh() {
    let mut burn = dot(
        DOT,
        2.0,
        0.5,
        hit(0, -1, 0.0, ""),
        hit(10, -1, 0.0, ""),
        hit(0, -1, 0.0, ""),
    );
    let Some(EffectDetail::Damage(damage)) = burn.effect.as_mut().map(|e| &mut e.detail) else {
        unreachable!("a damage over time");
    };
    damage.modifiers = vec![modifier(8, op::MULTIPLY, 0.5, "testslow")];
    damage.growth = 0.1;
    // Refreshable (f6), as a refresh needs.
    burn.refreshes.refreshable = true;
    let mut rig = Rig::new([burn], Some(1));
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1, 1e9);
    let applied = rig.apply(mob, alice, DOT, Via::Applier, 20);
    let id = added(applied.outcome());
    let slowed = to(&applied.events, 2).into_iter().any(|event| match event {
        WorldEvent::MobSheetChanged { mob: who, change } => {
            let slow = |(_, entry): &(u64, MobModifier)| {
                let modifier = &entry.modifier;
                (modifier.stat, modifier.op, modifier.amount) == (8, op::MULTIPLY, 0.5)
            };
            *who == mob && change.added.iter().any(slow)
        }
        _ => false,
    });
    assert!(slowed, "{:?}", applied.events);
    let mut events = rig.run(20, 1_100);
    let refreshed = rig.apply(mob, alice, DOT, Via::Applier, 1_100);
    assert_eq!(refreshed.outcome(), Some(&Outcome::Refreshed(id)));
    let grown = vec![GrownHit {
        hit: 3,
        factor: None,
        flat: Some(11),
    }];
    assert!(to(&refreshed.events, 2).iter().any(|event| matches!(
        event,
        WorldEvent::EffectRefreshed { effect, grown: told, .. } if *effect == id && *told == grown
    )));
    events.extend(rig.run(1_100, 3_200));
    let ticks: Vec<(u64, f64)> = (mob_hits(&events, 2, mob).into_iter())
        .map(|(ms, amount, ..)| (ms, amount))
        .collect();
    let want = [(520, 10.0), (1_040, 10.0)]
        .into_iter()
        .chain([1_520, 2_040, 2_520, 3_040].map(|ms| (ms, 11.0)));
    assert!(ticks.iter().copied().eq(want), "{ticks:?}");
    // Its end at the first tick past 3.1 s takes the slow off.
    let ended = timed(&events, 2).into_iter().any(|(ms, event)| {
        ms == 3_120
            && matches!(event, WorldEvent::MobSheetChanged { mob: who, change }
                if *who == mob && !change.removed.is_empty())
    });
    assert!(ended, "{events:?}");
}

#[test]
fn a_missing_casters_damage_over_time_ticks_no_more() {
    let burn = dot(
        DOT,
        3.0,
        0.5,
        hit(0, -1, 0.0, ""),
        hit(100, -1, 0.0, ""),
        hit(7, -1, 0.0, ""),
    );
    let mut rig = Rig::new([burn], Some(1));
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1, 1e9);
    let id = added(rig.apply(mob, alice, DOT, Via::Applier, 20).outcome());
    let before = rig.run(20, 1_100);
    assert_eq!(mob_hits(&before, 2, mob).len(), 2);
    // Alice leaves: at the next point of its grid the ticks stop for good.
    rig.registry.leave(&mut rig.store, SessionId(1)).unwrap();
    let left = rig.run(1_100, 1_600);
    assert!(mob_hits(&left, 2, mob).is_empty(), "{left:?}");
    assert_eq!(rig.effects().get(id).unwrap().state.next_tick, None);
    // The effect ends at its time, its end giving no hit.
    let after = rig.run(1_600, 3_200);
    assert!(mob_hits(&after, 2, mob).is_empty(), "{after:?}");
    assert!(timed(&after, 2).iter().any(|(ms, event)| *ms == 3_040
        && matches!(event, WorldEvent::EffectRemoved { effect, .. } if *effect == id)));
}

#[test]
fn an_effects_hit_on_its_own_caster_names_its_attacker() {
    let burn = dot(
        DOT,
        1.0,
        0.5,
        hit(10, -1, 0.0, ""),
        hit(0, -1, 0.0, ""),
        hit(0, -1, 0.0, ""),
    );
    let mut rig = Rig::new([burn], Some(1));
    let alice = rig.join(1);
    let applied = rig.apply(alice, alice, DOT, Via::Applier, 0);
    assert_eq!(
        hurts(&now(applied.events, 0), alice),
        [(
            alice,
            10.0,
            HitForm::Effect {
                names_holder: true,
                flags: 1,
            }
        )]
    );
}

// damage type 4 and the hits that take nothing

#[test]
fn an_effects_type_4_hit_takes_its_casters_classs_type_and_from_a_mob_lands_nothing() {
    // A start hit of 10 + 1.0 × the class's stat, with the stun as its f16.
    let burn = || {
        dot(
            DOT,
            1.0,
            0.5,
            hit(10, 4, 1.0, STUN),
            hit(0, -1, 0.0, ""),
            hit(0, -1, 0.0, ""),
        )
    };
    // Spell damage, physical damage, and a class without f18 keeping type 4, which adds none.
    for (class, taken) in [
        (Some(1), 10.0 + f64::from(SPELL)),
        (Some(0), 10.0 + f64::from(PHYSICAL)),
        (None, 10.0),
    ] {
        let mut rig = Rig::new([burn(), stun(STUN, 1.0, 1.0)], class);
        let alice = rig.join(1);
        let mob = rig.mob(1, 1e9);
        let applied = rig.apply(mob, alice, DOT, Via::Applier, 0);
        assert_eq!(
            mob_hits(&now(applied.events, 0), 1, mob),
            [(0, taken, EFFECT, HitKind::Ability)],
            "{class:?}"
        );
    }
    // A mob's: nothing at all, no hit, no word to anyone and no f16.
    let mut rig = Rig::new([burn(), stun(STUN, 1.0, 1.0)], Some(1));
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    let applied = rig.apply(alice, mob, DOT, Via::Applier, 0);
    let told = now(applied.events, 0);
    assert!(hurts(&told, mob).is_empty() && nothing(&told, 1).is_empty());
    assert!(
        !rig.effects()
            .on(alice)
            .any(|effect| effect.prefab == prefab_key(STUN))
    );
}

#[test]
fn todays_type_4_strikes_and_mob_swings_keep_their_type_as_it_is() {
    // A player's type-4 strike adds no stat, whatever its class prefers: today's path.
    let preferred = DamageInfo {
        flat: 10,
        damage_type: 4,
        factor: 1.0,
        ..DamageInfo::DEFAULT
    };
    for class in [Some(1), Some(0), None] {
        let mut rig = Rig::new([], class);
        rig.join(1);
        let mob = rig.mob(1, 1e9);
        let struck = now(rig.strike(1, Strike::Ability, preferred, 10), 10);
        assert_eq!(
            mob_hits(&struck, 1, mob),
            [(10, 10.0, HitForm::Direct, HitKind::Ability)],
            "{class:?}"
        );
    }
    // A mob's type-4 swing lands as one of no type does, each in a hub of its own, so that
    // neither falls in the hit window the other opens.
    let first = |damage_type| {
        let mut rig = Rig::new([], Some(1));
        rig.join(1);
        let swing = DamageInfo {
            flat: 50,
            damage_type,
            factor: 1.0,
            ..DamageInfo::DEFAULT
        };
        let seed = MobSeed {
            swing,
            ..MobSeed::new("testmob", Data::builtin(), 1e9)
        };
        let mob = rig.mobs(1, seed, 1)[0];
        let fight = rig.run(0, 5_000);
        assert!(nothing(&fight, 1).is_empty());
        hurts(&fight, mob).first().map(|(_, amount, _)| *amount)
    };
    assert!(first(-1).is_some());
    assert_eq!(first(4), first(-1));
}

#[test]
fn todays_strike_that_takes_nothing_lands_as_a_hit_of_0_and_provokes_its_mob() {
    let mut rig = Rig::new([], Some(1));
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1, 1e9);
    let struck = now(rig.strike(1, Strike::Ability, flat(0), 10), 10);
    for session in [1, 2] {
        assert_eq!(
            mob_hits(&struck, session, mob),
            [(10, 0.0, HitForm::Direct, HitKind::Ability)]
        );
        assert!(nothing(&struck, session).is_empty());
    }
    assert!(timed(&struck, 1).iter().any(|(_, event)| matches!(
        event,
        WorldEvent::MobHit { mob: hit, attacker, provoked: true, .. } if *hit == mob && *attacker == alice
    )));
}

#[test]
fn an_effects_hit_that_takes_nothing_tells_its_attacker_alone_and_leaves_the_mob_unprovoked() {
    let burn = dot(
        DOT,
        1.0,
        0.5,
        hit(0, -1, 0.0, ""),
        hit(0, -1, 0.0, ""),
        hit(0, -1, 0.0, ""),
    );
    let mut rig = Rig::new([burn], Some(1));
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1, 1e9);
    let applied = rig.apply(mob, alice, DOT, Via::Applier, 10);
    let told = now(applied.events, 10);
    assert_eq!(nothing(&told, 1), [(10, alice, mob)]);
    assert!(nothing(&told, 2).is_empty());
    assert!(mob_hits(&told, 1, mob).is_empty() && mob_hits(&told, 2, mob).is_empty());
}

#[test]
fn an_effects_hit_carries_its_flags_with_the_effect_paths_1_in_its_form() {
    let flagged = DamageParameters {
        hit: DamageInfo {
            flags: 2,
            ..flat(10)
        },
        ..hit(0, -1, 0.0, "")
    };
    let burn = dot(
        DOT,
        1.0,
        0.5,
        flagged,
        hit(0, -1, 0.0, ""),
        hit(0, -1, 0.0, ""),
    );
    let mut rig = Rig::new([burn], Some(1));
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    let applied = rig.apply(mob, alice, DOT, Via::Applier, 0);
    assert_eq!(
        mob_hits(&now(applied.events, 0), 1, mob),
        [(
            0,
            10.0,
            HitForm::Effect {
                names_holder: false,
                flags: 3
            },
            HitKind::Ability
        )]
    );
}

// the hit window

#[test]
fn a_player_takes_nothing_for_its_hit_window_after_a_hit_and_a_mob_has_none() {
    let mut rig = Rig::new([], Some(1));
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    // The health its target has after each of `attacker`'s blows of 100 at `times`, when told.
    let blows = |rig: &mut Rig, attacker, target, times: &[u64]| -> Vec<f64> {
        let mut after = Vec::new();
        for &ms in times {
            let now = rig.at(ms);
            let sim = &mut rig.instance().sim;
            let dealer = sim.dealer_of(attacker, None, now).unwrap();
            let blow = Hit {
                dealer,
                damage: flat(100),
                form: HitForm::Direct,
                tags: &[],
                spike: false,
            };
            let landing = sim.land(target, &blow, now, Rolls::Never).unwrap();
            after.extend(to(&landing.events, 1).into_iter().filter_map(|e| match e {
                WorldEvent::PlayerHurt { health_after, .. }
                | WorldEvent::MobHit { health_after, .. } => Some(*health_after),
                _ => None,
            }));
        }
        after
    };
    // The mob's second blow, 0.2 s on, lands in her window; a third at 0.3 s lands again.
    let hurt = blows(&mut rig, mob, alice, &[0, 200, 300]);
    let left = rig.registry.player_health(SessionId(1)).unwrap().now;
    assert!(
        hurt.len() == 2 && hurt[1] == left && left < hurt[0],
        "{hurt:?}"
    );
    // Her blows 0.04 s apart both land on the mob.
    let struck = blows(&mut rig, alice, mob, &[400, 440]);
    assert!(struck.len() == 2 && struck[1] < struck[0], "{struck:?}");
}

/// A melee strike's weakening halves a mob's own numbers while held and leaves its share.
#[test]
fn a_melee_strikes_weakening_halves_a_mobs_own_numbers_while_held_and_leaves_its_share() {
    let weakening = vec![modifier(12, op::MULTIPLY_SUM, -0.5, "testweaken")];
    let mut weaken = stats(WEAKEN, 3.0, weakening);
    weaken.effect.as_mut().unwrap().base.unique = true;
    let melee = hit(1, 0, 0.0, WEAKEN);
    // A mob of `seed` beside Alice, struck at 2 s and 2.3 s: its hits on her by when, and the
    // adds and refreshes of a weakening Bob is told.
    let fight = |seed: MobSeed| {
        let mut rig = Rig::new([weaken.clone()], Some(1));
        rig.join(1);
        rig.join(2);
        let mob = rig.mobs(1, seed, 1)[0];
        let mut events = rig.run(0, 2_000);
        for (from, to) in [(2_000, 2_300), (2_300, 9_000)] {
            let own = EngineMelee {
                hit: &melee,
                slot_type: Some(17),
                tags: &[],
            };
            let blow = (Some(&melee.hit), Some(own));
            let at = rig.at(from);
            let struck =
                (rig.registry).strike_with(SessionId(1), Strike::Ability, blow, at, &|_| true);
            events.extend(now(struck.unwrap().events, from));
            events.extend(rig.run(from, to));
        }
        let hurt = timed(&events, 1)
            .into_iter()
            .filter_map(|(ms, event)| match event {
                WorldEvent::PlayerHurt {
                    attacker, amount, ..
                } if *attacker == mob => Some((ms, *amount)),
                _ => None,
            });
        let told = timed(&events, 2)
            .into_iter()
            .filter(|(_, event)| match event {
                WorldEvent::EffectAdded { holder, prefab, .. } => {
                    *holder == mob && *prefab == prefab_key(WEAKEN)
                }
                WorldEvent::EffectRefreshed { holder, .. } => *holder == mob,
                _ => false,
            });
        (hurt.collect::<Vec<_>>(), told.count())
    };
    let own = MobSeed {
        swing: flat(100),
        ..MobSeed::new("testmob", Data::builtin(), 1e9)
    };
    let (hurt, told) = fight(own);
    assert_eq!(told, 1);
    let held = |ms: &u64| (2_000..5_000).contains(ms);
    let (weakened, whole): (Vec<_>, Vec<_>) = hurt.iter().partition(|(ms, _)| held(ms));
    assert!(whole.iter().any(|(ms, _)| *ms > 5_000), "{hurt:?}");
    assert!(!weakened.is_empty() && weakened.iter().all(|(_, amount)| *amount == 50.0));
    assert!(whole.iter().all(|(_, amount)| *amount == 100.0), "{hurt:?}");
    // A swing of a share alone (an attack's DamageInfo f5): 3 % of her most, whether it holds
    // the weakening or not.
    let share = MobSeed {
        swing: DamageInfo {
            health_share: 0.03,
            ..crate::mobs::mob_swing()
        },
        ..MobSeed::new("testmob", Data::builtin(), 1e9)
    };
    let (hurt, told) = fight(share);
    assert_eq!(told, 1);
    assert!(hurt.iter().any(|(ms, _)| held(ms)), "{hurt:?}");
    assert!(
        hurt.iter()
            .all(|(_, amount)| *amount == PLAYER_HEALTH * 0.03)
    );
}

/// A hit override deals its hit on every target of one swing, whose landings spend its pool.
#[test]
fn a_hit_override_deals_its_hit_on_every_target_of_one_swing_whose_landings_spend_its_pool() {
    let over = |path: &str, slot_type, duration, hit| {
        let detail = EffectDetail::HitOverride(Box::new(HitOverride { slot_type, hit }));
        prefab(path, 0x276, base(duration), detail)
    };
    let mut buffed = hit(0, 0, 2.0, "");
    (buffed.hit.fuel_type, buffed.hit.fuel_amount) = (POOL, -99.0);
    let tiers = EffectDetail::FuelTiers(FuelTiers {
        kind: POOL,
        tiers: vec![(1.0, vec![prefab_key(BUFFED)])],
        cumulative: false,
        holds_begins: false,
        ends_tiers: true,
    });
    let prefabs = [
        over(BUFFED, 17, f32::MIN, buffed),
        over(THIRD, 19, 0.5, hit(50, 4, 4.5, "")),
        prefab(BUFFED_TIERS, 0x1CE, base(f32::MIN), tiers),
        prefab(MARK, 0x1D2, base(30.0), EffectDetail::Bare),
    ];
    let mut rig = Rig::new(prefabs, Some(1));
    let alice = rig.join(1);
    rig.join(2);
    rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1e9), 2);
    rig.apply(alice, alice, BUFFED_TIERS, Via::Applier, 0);
    rig.run(0, 2_000);
    let (marking, plain) = (hit(0, 0, 1.0, MARK), hit(0, 0, 1.0, ""));
    // A strike at `ms` of the melee `hit` of `slot_type`: what Bob is told of its hits, of the
    // pools and of effects added or refreshed (the marks).
    let swing = |rig: &mut Rig, ms: u64, slot_type: i64, hit: &DamageParameters| {
        let melee = Some(EngineMelee {
            hit,
            slot_type: Some(slot_type),
            tags: &[],
        });
        let (at, damage) = (rig.at(ms), (Some(&hit.hit), melee));
        let struck =
            (rig.registry).strike_with(SessionId(1), Strike::Ability, damage, at, &|_| true);
        let (mut amounts, mut fuel, mut marks) = (Vec::new(), Vec::new(), 0);
        for event in to(&struck.unwrap().events, 2) {
            match event {
                WorldEvent::MobHit { amount, .. } => amounts.push(*amount),
                WorldEvent::FuelChanged { old, new, .. } => fuel.push((*old, *new)),
                WorldEvent::EffectAdded { .. } | WorldEvent::EffectRefreshed { .. } => marks += 1,
                _ => {}
            }
        }
        (amounts, fuel, marks)
    };
    let own = vec![f64::from(PHYSICAL); 2];
    assert_eq!(
        swing(&mut rig, 2_000, 17, &marking),
        (own.clone(), vec![], 2)
    );
    let at = rig.at(2_040);
    (rig.instance().sim).change_fuel(alice, POOL, 3.0, at);
    assert_eq!(swing(&mut rig, 2_080, 1, &plain), (own.clone(), vec![], 0));
    let here = rig.view().player(SessionId(1)).unwrap().position;
    rig.place(1, here.x + 60.0, here.z);
    assert_eq!(swing(&mut rig, 2_120, 17, &marking), (vec![], vec![], 0));
    rig.place(1, here.x, here.z);
    let (doubled, spent) = (vec![2.0 * own[0]; 2], vec![(3.0, 0.0), (0.0, 0.0)]);
    assert_eq!(swing(&mut rig, 2_160, 17, &marking), (doubled, spent, 0));
    // The override is off: the next swing is its own.
    assert_eq!(swing(&mut rig, 2_200, 17, &plain).0, own);
    // The Boomeranger's: on at 3 s, gone 0.5 s on (put on here by an applier, where its class's
    // set wears it: the override reads held effects, however worn).
    rig.apply(alice, alice, THIRD, Via::Applier, 3_000);
    let thirds = vec![4.5 * own[0] + 50.0; 2];
    assert_eq!(swing(&mut rig, 3_300, 19, &plain).0, thirds);
    rig.run(3_000, 3_600);
    assert_eq!(swing(&mut rig, 3_600, 19, &plain).0, own);
}

/// The made-up hits-taken trigger and the tiers of its pool.
const PROC: &str = "abilities/test/proc";
const FILL: &str = "abilities/test/fill";
const GLOWS: &str = "abilities/test/glows";

fn glow(tier: u32) -> String {
    format!("abilities/test/glow_{tier}")
}

/// A 0x12C of hits taken that fills pool 9 by one at most once a second, and fuel tiers on it
/// putting on `glow_1` at 1 and `glow_2` at 2.
fn taken_fills() -> [Prefab; 5] {
    let proc = trigger(PROC, FILL, |trigger| {
        trigger.on_taken = true;
        trigger.cooldown = 1.0;
    });
    let tiers = EffectDetail::FuelTiers(FuelTiers {
        kind: POOL,
        tiers: vec![
            (1.0, vec![prefab_key(&glow(1))]),
            (2.0, vec![prefab_key(&glow(2))]),
        ],
        cumulative: false,
        holds_begins: false,
        ends_tiers: true,
    });
    let one = EffectDetail::Fuel {
        kind: POOL,
        amount: 1.0,
    };
    [
        proc,
        prefab(FILL, 0x20C, base(0.0), one),
        prefab(GLOWS, 0x1CE, base(f32::MIN), tiers),
        prefab(&glow(1), 0x1D2, base(f32::MIN), EffectDetail::Bare),
        prefab(&glow(2), 0x1D2, base(f32::MIN), EffectDetail::Bare),
    ]
}

/// A hit taken fills a pool once a second, but a shielded one or a spike's does not.
#[test]
fn a_hit_taken_fills_a_pool_once_a_second_but_a_shielded_one_or_a_spikes() {
    let ward = ward(WARD, 0.3, Vec::new(), shield(-1, 0.0, false));
    let mut rig = Rig::new(taken_fills().into_iter().chain([ward]), Some(1));
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    let mob = rig.mob(1, 1e9);
    let here = rig.view().player(SessionId(1)).unwrap().position;
    rig.place(1, here.x + 60.0, here.z);
    rig.apply(alice, alice, PROC, Via::Applier, 0);
    rig.apply(alice, alice, GLOWS, Via::Applier, 0);
    // The mob's flat 100 on Alice at `ms`, as a trap's when `trap`.
    let blow = |rig: &mut Rig, ms: u64, trap: bool| {
        let now = rig.at(ms);
        let sim = &mut rig.instance().sim;
        let mut dealer = sim.dealer_of(mob, None, now).unwrap();
        if trap {
            dealer.kind = HitKind::Trap;
        }
        let damage = flat(100);
        let (form, tags) = (HitForm::Direct, &[][..]);
        let hit = Hit {
            dealer,
            damage,
            form,
            tags,
            spike: false,
        };
        sim.land(alice, &hit, now, Rolls::Never);
    };
    let glowing = |rig: &Rig| -> Vec<String> {
        let held = rig.effects().on(alice).map(|effect| effect.prefab.clone());
        held.filter(|prefab| prefab.contains("glow_")).collect()
    };
    let mut events = Vec::new();
    for (ms, to) in [(0, 200), (200, 400), (400, 1_100)] {
        blow(&mut rig, ms, false);
        events.extend(rig.run(ms, to));
    }
    assert_eq!(glowing(&rig), [prefab_key(&glow(1))]);
    blow(&mut rig, 1_100, false);
    events.extend(rig.run(1_100, 1_500));
    assert_eq!(glowing(&rig), [prefab_key(&glow(2))]);
    // Each past the cooldown a fill before it would start: a hit the ward takes whole, a spike's,
    // a trap's.
    events.extend(rig.run(1_500, 2_200));
    rig.apply(alice, alice, WARD, Via::Applier, 2_200);
    blow(&mut rig, 2_250, false);
    events.extend(rig.run(2_250, 3_400));
    let now = rig.at(3_400);
    let spiked = rig.instance().sim.spiked(alice, 0.01, now);
    assert!(
        to(&spiked, 1)
            .iter()
            .any(|e| matches!(e, WorldEvent::PlayerHurt { .. }))
    );
    events.extend(rig.run(3_400, 4_600));
    blow(&mut rig, 4_600, true);
    events.extend(rig.run(4_600, 4_800));
    let pool = timed(&events, 1)
        .into_iter()
        .filter_map(|(_, event)| match event {
            WorldEvent::FuelChanged { kind, old, new, .. } if *kind == POOL => Some((*old, *new)),
            _ => None,
        });
    assert_eq!(
        pool.collect::<Vec<_>>(),
        [(0.0, 1.0), (1.0, 2.0), (2.0, 3.0)]
    );
}

/// The made-up triggers, and the marks they put on.
const FELL: &str = "abilities/test/fell";
const SECOND: &str = "abilities/test/second";
const FELL_MARK: &str = "abilities/test/fell_mark";
const SECOND_MARK: &str = "abilities/test/second_mark";

/// A fall through a health share fires once a cooldown, and f23 fires every second hit taken.
#[test]
fn a_player_falling_through_a_share_fires_once_a_cooldown_and_f23_fires_every_second_hit() {
    let fell = trigger(FELL, FELL_MARK, |trigger| {
        trigger.on_fell = true;
        trigger.health_share = 0.2;
        trigger.cooldown = 45.0;
    });
    let second = trigger(SECOND, SECOND_MARK, |trigger| {
        trigger.on_taken = true;
        trigger.every = 2;
    });
    let marks =
        [FELL_MARK, SECOND_MARK].map(|path| prefab(path, 0x1D2, base(0.5), EffectDetail::Bare));
    let mut rig = Rig::new([fell, second].into_iter().chain(marks), Some(1));
    let speedy = |mut seed: PlayerSeed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    };
    let (alice, bob) = (rig.join_seeded(1, speedy), rig.join_seeded(2, speedy));
    let mob = rig.mob(1, PLAYER_HEALTH);
    for session in [1, 2] {
        let here = rig.view().player(SessionId(session)).unwrap().position;
        rig.place(session, here.x + 60.0, here.z);
    }
    rig.apply(alice, alice, FELL, Via::Applier, 0);
    let worn = rig.apply(bob, bob, SECOND, Via::Applier, 0);
    // A hit of `by` on `target` at `ms` of `share` of its most, no factor applied: the marks put
    // on in the ticks to 80 ms on, each with its tick and holder.
    let blow = |rig: &mut Rig, (by, target): (EntityId, EntityId), share: f32, ms: u64| {
        let now = rig.at(ms);
        let sim = &mut rig.instance().sim;
        let damage = DamageInfo {
            health_share: share,
            damage_type: -1,
            flags: crate::combat::NO_DAMAGE_FACTORS,
            ..DamageInfo::DEFAULT
        };
        let hit = Hit {
            dealer: sim.dealer_of(by, None, now).unwrap(),
            damage,
            form: HitForm::Direct,
            tags: &[],
            spike: false,
        };
        sim.land(target, &hit, now, Rolls::Never);
        let events = rig.run(ms, ms + 80);
        let marked = timed(&events, 1)
            .into_iter()
            .filter_map(|(ms, event)| match event {
                WorldEvent::EffectAdded { holder, prefab, .. } => {
                    Some((ms, *holder, prefab.clone()))
                }
                _ => None,
            });
        marked.collect::<Vec<_>>()
    };
    let at_half = |rig: &mut Rig| {
        let vitals = rig.instance().sim.ents.vitals.get_mut(&alice).unwrap();
        *vitals = crate::instance::Vitals::born(0.5 * vitals.max, vitals.max).unwrap();
    };
    let fell_mark = |ms: u64, holder: EntityId| vec![(ms, holder, prefab_key(FELL_MARK))];
    assert!(blow(&mut rig, (mob, alice), 0.35, 0).is_empty());
    assert!(blow(&mut rig, (mob, alice), 0.35, 1_000).is_empty());
    assert_eq!(
        blow(&mut rig, (mob, alice), 0.15, 2_000),
        fell_mark(2_040, alice)
    );
    at_half(&mut rig);
    assert!(blow(&mut rig, (mob, alice), 0.4, 12_000).is_empty());
    rig.run(12_080, 49_960);
    at_half(&mut rig);
    assert_eq!(
        blow(&mut rig, (mob, alice), 0.4, 50_000),
        fell_mark(50_040, alice)
    );
    // Bob's every second hit, his trigger's count starting again when it is put on anew.
    let mut seconds = Vec::new();
    for hit in 1..=7_u64 {
        let ms = 50_000 + 1_000 * hit;
        if hit == 6 {
            let ended = vec![added(worn.outcome())];
            rig.instance().sim.end_effects(ended, true);
            rig.apply(bob, bob, SECOND, Via::Applier, ms);
        }
        if !blow(&mut rig, (mob, bob), 0.01, ms).is_empty() {
            seconds.push(hit);
        }
    }
    assert_eq!(seconds, [2, 4, 7]);
    // A mob's own fall, as before.
    rig.apply(mob, mob, FELL, Via::Applier, 60_000);
    assert_eq!(
        blow(&mut rig, (alice, mob), 0.85, 60_000),
        fell_mark(60_040, mob)
    );
}

/// A hit taken from a brain fires f8, but a player's, no one's or a zero one does not.
#[test]
fn a_hit_taken_from_a_brain_fires_f8_but_a_players_no_ones_or_a_zero_one_does_not() {
    use crate::effects::NO_CASTER;
    use crate::instance::Dealer;
    let (brain, any) = ("abilities/test/brain", "abilities/test/any");
    let (brain_mark, any_mark) = ("abilities/test/brain_mark", "abilities/test/any_mark");
    let triggers = [
        trigger(brain, brain_mark, |trigger| {
            trigger.on_taken_by_brain = true;
            trigger.cooldown = 1.0;
        }),
        trigger(any, any_mark, |trigger| trigger.on_taken = true),
    ];
    let marks =
        [brain_mark, any_mark].map(|path| prefab(path, 0x1D2, base(0.05), EffectDetail::Bare));
    let mut rig = Rig::new(triggers.into_iter().chain(marks), Some(1));
    let speedy = |mut seed: PlayerSeed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    };
    let (alice, bob) = (rig.join_seeded(1, speedy), rig.join_seeded(2, speedy));
    let mob = rig.mob(1, 1e9);
    for session in [1, 2] {
        let here = rig.view().player(SessionId(session)).unwrap().position;
        rig.place(session, here.x + 60.0, here.z);
    }
    rig.apply(alice, alice, brain, Via::Applier, 0);
    rig.apply(alice, alice, any, Via::Applier, 0);
    // A hit of `amount` on Alice at `ms`, dealt as `dealt` makes `caster`'s (through its entity
    // `by`), the rig run up to it: the marks put on in the ticks to 80 ms on.
    type Blow = (EntityId, Option<EntityId>, fn(Dealer) -> Dealer);
    let mut clock = 0;
    let mut blow = |rig: &mut Rig, (caster, by, dealt): Blow, amount, ms| {
        rig.run(clock, ms);
        clock = ms + 80;
        let now = rig.at(ms);
        let sim = &mut rig.instance().sim;
        let hit = Hit {
            dealer: dealt(sim.dealer_of(caster, by, now).unwrap()),
            damage: flat(amount),
            form: HitForm::Direct,
            tags: &[],
            spike: false,
        };
        sim.land(alice, &hit, now, Rolls::Never);
        let events = rig.run(ms, ms + 80);
        let marked = timed(&events, 1)
            .into_iter()
            .filter_map(|(_, event)| match event {
                WorldEvent::EffectAdded { prefab, .. } => Some(prefab.clone()),
                _ => None,
            });
        marked.collect::<Vec<_>>()
    };
    let (both, any_mark) = (
        [brain_mark, any_mark].map(prefab_key),
        [prefab_key(any_mark)],
    );
    let own: fn(Dealer) -> Dealer = |dealer| dealer;
    assert_eq!(blow(&mut rig, (mob, None, own), 5, 0), both);
    assert_eq!(blow(&mut rig, (mob, None, own), 5, 500), any_mark);
    // A bullet's dealer names its mob (`Sim::dealer_of`).
    let bullet = Some(EntityId(u64::MAX));
    assert_eq!(blow(&mut rig, (mob, bullet, own), 5, 1_100), both);
    // Each past the cooldown: Bob's, no one's, the mob's 0.
    let nobody: fn(Dealer) -> Dealer = |dealer| Dealer {
        entity: NO_CASTER,
        root: NO_CASTER,
        ..dealer
    };
    assert_eq!(blow(&mut rig, (bob, None, own), 5, 2_200), any_mark);
    assert_eq!(blow(&mut rig, (mob, None, nobody), 5, 3_300), any_mark);
    assert!(blow(&mut rig, (mob, None, own), 0, 4_400).is_empty());
}

/// A rig whose player, Alice, holds the Knight's f35 trigger (f7 0.15, f4 30 s) putting a mark on
/// her, at a CooldownSpeed of 100, with a mob far off: the trigger, the mark, Alice and the mob.
fn low_health_rig() -> (Rig, &'static str, EntityId, EntityId) {
    let (low, mark) = ("abilities/test/low", "abilities/test/low_mark");
    let low = trigger(low, mark, |trigger| {
        trigger.on_low = true;
        trigger.health_share = 0.15;
        trigger.cooldown = 30.0;
    });
    let marked = prefab(mark, 0x1D2, base(0.05), EffectDetail::Bare);
    let mut rig = Rig::new([low, marked], Some(1));
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    let mob = rig.mob(1, 1e9);
    let here = rig.view().player(SessionId(1)).unwrap().position;
    rig.place(1, here.x + 60.0, here.z);
    rig.apply(alice, alice, "abilities/test/low", Via::Applier, 0);
    (rig, mark, alice, mob)
}

/// From `from` of Alice's most, the mob's hit of `share` of it at `ms`, after the ticks since
/// `since`: the ticks in the 80 ms after at which a mark goes on her ([`low_health_rig`]).
fn low_blow(
    rig: &mut Rig,
    (alice, mob): (EntityId, EntityId),
    (from, share): (f64, f32),
    (since, ms): (u64, u64),
) -> Vec<u64> {
    rig.run(since, ms);
    let now = rig.at(ms);
    let sim = &mut rig.instance().sim;
    let vitals = sim.ents.vitals.get_mut(&alice).unwrap();
    *vitals = crate::instance::Vitals::born(from * vitals.max, vitals.max).unwrap();
    let damage = DamageInfo {
        health_share: share,
        damage_type: -1,
        flags: crate::combat::NO_DAMAGE_FACTORS,
        ..DamageInfo::DEFAULT
    };
    let hit = Hit {
        dealer: sim.dealer_of(mob, None, now).unwrap(),
        damage,
        form: HitForm::Direct,
        tags: &[],
        spike: false,
    };
    sim.land(alice, &hit, now, Rolls::Never);
    let events = rig.run(ms, ms + 80);
    let marks = timed(&events, 1)
        .into_iter()
        .filter_map(|(ms, event)| match event {
            WorldEvent::EffectAdded { holder, .. } if *holder == alice => Some(ms),
            _ => None,
        });
    marks.collect()
}

/// The Knight's f35: a hit leaving its holder at or below f7 of its most fires, each such hit
/// while it stays low, f4 spacing them and keyed by the effect's path; a lethal one never.
#[test]
fn a_low_health_trigger_fires_on_each_hit_that_leaves_its_holder_low_and_alive() {
    let (mut rig, mark, alice, mob) = low_health_rig();
    let blow = |rig: &mut Rig, from: f64, share: f32, (since, ms): (u64, u64)| {
        low_blow(rig, (alice, mob), (from, share), (since, ms))
    };
    let cooling = |rig: &Rig| {
        let player = rig.registry.player(SessionId(1)).unwrap();
        player.cooldowns().remaining(&prefab_key(mark))
    };
    assert!(blow(&mut rig, 1.0, 0.5, (0, 0)).is_empty(), "left at half");
    assert_eq!(
        blow(&mut rig, 0.5, 0.4, (80, 1_000)),
        [1_040],
        "left at a tenth"
    );
    assert!(
        cooling(&rig) > 29.0,
        "its cooldown keyed by the effect's path"
    );
    assert!(
        blow(&mut rig, 0.1, 0.02, (1_080, 2_000)).is_empty(),
        "within its cooldown"
    );
    assert_eq!(
        blow(&mut rig, 0.1, 0.02, (2_080, 31_200)),
        [31_240],
        "low again, cooled"
    );
    // A lethal hit within the last save's 10 s kills, and a dead holder hears nothing.
    assert!(
        blow(&mut rig, 0.05, 0.1, (31_280, 32_000)).is_empty(),
        "saved, cooling"
    );
    assert!(
        blow(&mut rig, 0.05, 0.1, (32_080, 33_000)).is_empty(),
        "a lethal hit"
    );
    assert!(rig.registry.is_dead(SessionId(1)));
}

/// EV12: a lethal hit the death save leaves at 1 fires the Knight's shield, as it leaves its
/// holder low (OBSERVED aw: the one death save with the Knight subclass started the shield's
/// 30 s cooldown, `knight_defense_effect_statmod_tier4`, in that hit's second).
#[test]
fn a_saved_lethal_hit_fires_the_knight_shield() {
    let (mut rig, mark, alice, mob) = low_health_rig();
    let cooling = |rig: &Rig| {
        let player = rig.registry.player(SessionId(1)).unwrap();
        player.cooldowns().remaining(&prefab_key(mark))
    };
    let saved = low_blow(&mut rig, (alice, mob), (0.05, 0.1), (0, 1_000));
    assert_eq!(saved, [1_040], "saved at 1, the shield on");
    assert!(!rig.registry.is_dead(SessionId(1)));
    assert!(cooling(&rig) > 29.0, "its cooldown runs");
}

/// The Dracolyte's f26: a hit its holder deals of f27's damage type
/// fires on the victim, a type 4 taken as its dealer's class's, but not one of f30's tags.
#[test]
fn a_typed_trigger_fires_on_its_damage_type_with_type_4_as_its_dealers_class() {
    let (typed, mark) = ("abilities/test/typed", "abilities/test/typed_mark");
    let typed = trigger(typed, mark, |trigger| {
        trigger.on_dealt_type = Some(0);
        trigger.on_holder = false;
        trigger.blocked_tags = vec!["zqblocked".to_owned()];
    });
    let marked = prefab(mark, 0x1D2, base(0.05), EffectDetail::Bare);
    // The class prefers physical damage.
    let mut rig = Rig::new([typed, marked], Some(0));
    let alice = rig.join(1);
    let mob = rig.mob(1, 1e9);
    rig.apply(alice, alice, "abilities/test/typed", Via::Applier, 0);
    // Alice's hit of `damage_type` and `tags` on the mob at `ms`: whether the mob is marked in the
    // 80 ms after.
    let mut clock = 0;
    let mut blow = |rig: &mut Rig, damage_type: i64, tags: &[String], ms: u64| {
        rig.run(clock, ms);
        clock = ms + 80;
        let now = rig.at(ms);
        let sim = &mut rig.instance().sim;
        let hit = Hit {
            dealer: sim.dealer_of(alice, None, now).unwrap(),
            damage: DamageInfo {
                flat: 5,
                damage_type,
                ..DamageInfo::DEFAULT
            },
            form: HitForm::Direct,
            tags,
            spike: false,
        };
        sim.land(mob, &hit, now, Rolls::Never);
        let events = rig.run(ms, ms + 80);
        (timed(&events, 1).into_iter()).any(
            |(_, event)| matches!(event, WorldEvent::EffectAdded { holder, .. } if *holder == mob),
        )
    };
    assert!(blow(&mut rig, 0, &[], 0), "a physical hit");
    assert!(!blow(&mut rig, 1, &[], 500), "a spell hit");
    assert!(
        blow(&mut rig, 4, &[], 1_000),
        "a type 4 of a physical class"
    );
    let blocked = ["zqblocked".to_owned()];
    assert!(!blow(&mut rig, 0, &blocked, 1_500), "a blocked tag");
}

/// A damage share moves a quarter of a friend's hit to its caster, whatever her hit window.
#[test]
fn a_damage_share_moves_a_quarter_of_a_friends_hit_to_its_caster_whatever_its_hit_window() {
    use libretrv_content::tables::{Readiness, Redirect};
    let (share, energy) = ("abilities/test/share", "abilities/test/share_energy");
    let redirect = |path, energy| {
        let detail = EffectDetail::Redirect(Redirect {
            health: 0.25,
            energy,
        });
        prefab(path, 0x32C, base(12.0), detail)
    };
    let never = shield(-1, -1.0, false);
    let friend = vec![modifier(11, op::ADD, -0.25, "testfriend")];
    let wards = [
        ward(WARD, 12.0, halving(), never.clone()),
        ward("abilities/test/friend_ward", 12.0, friend, never),
    ];
    let shares = [redirect(share, 0.0), redirect(energy, 0.5)];
    let prefabs = taken_fills().into_iter().chain(wards).chain(shares);
    let mut rig = Rig::new(prefabs, Some(1));
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    let bob = rig.join(2);
    let mob = rig.mob(2, 1e9);
    let here = rig.view().player(SessionId(2)).unwrap().position;
    rig.place(1, here.x + 60.0, here.z);
    rig.place(2, here.x + 60.0, here.z + 2.0);
    for (holder, caster, path) in [
        (alice, alice, PROC),
        (alice, alice, GLOWS),
        (alice, alice, WARD),
        (bob, bob, "abilities/test/friend_ward"),
        (bob, alice, share),
    ] {
        rig.apply(holder, caster, path, Via::Applier, 0);
    }
    // The mob's flat 800 on `target` at `ms`: each player's hurt Bob is told, with who dealt it.
    let blow = |rig: &mut Rig, target, ms| {
        let now = rig.at(ms);
        let sim = &mut rig.instance().sim;
        let dealer = sim.dealer_of(mob, None, now).unwrap();
        let (form, tags) = (HitForm::Direct, &[][..]);
        let hit = Hit {
            dealer,
            damage: flat(800),
            form,
            tags,
            spike: false,
        };
        let landing = sim.land(target, &hit, now, Rolls::Never).unwrap();
        (to(&landing.events, 2).into_iter())
            .filter_map(|event| match event {
                WorldEvent::PlayerHurt {
                    victim,
                    attacker,
                    amount,
                    ..
                } => Some((*victim, *attacker, *amount)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let shared = [(alice, mob, 75.0), (bob, mob, 450.0)];
    assert_eq!(blow(&mut rig, bob, 0), shared);
    let mut events = rig.run(0, 1_200);
    let now = rig.at(1_200);
    let spiked = rig.instance().sim.spiked(alice, 0.01, now);
    let hurt = |event: &&WorldEvent| matches!(event, WorldEvent::PlayerHurt { .. });
    assert!(to(&spiked, 1).iter().any(hurt));
    assert_eq!(blow(&mut rig, bob, 1_300), shared);
    events.extend(rig.run(1_200, 1_520));
    assert_eq!(blow(&mut rig, alice, 1_520), [(alice, mob, 400.0)]);
    let pool = timed(&events, 1)
        .into_iter()
        .filter_map(|(_, event)| match event {
            WorldEvent::FuelChanged { kind, old, new, .. } if *kind == POOL => Some((*old, *new)),
            _ => None,
        });
    assert_eq!(pool.collect::<Vec<_>>(), [(0.0, 1.0), (1.0, 2.0)]);
    let held = rig.effects().on(alice).map(|effect| effect.prefab.clone());
    assert!(held.collect::<Vec<_>>().contains(&prefab_key(&glow(2))));
    // Alice holding Bob's share bounces nothing back to him.
    rig.apply(alice, bob, share, Via::Applier, 2_000);
    assert_eq!(blow(&mut rig, bob, 2_000), shared);
    rig.registry.leave(&mut rig.store, SessionId(1)).unwrap();
    assert_eq!(blow(&mut rig, bob, 3_000), [(bob, mob, 600.0)]);
    let prefabs = &rig.view().content().prefabs;
    assert!(Readiness::of_chain(share, prefabs).chain_ready());
    assert!(!Readiness::of_chain(energy, prefabs).chain_ready());
}

// the shield

#[test]
fn a_mobs_swing_and_bullet_on_a_shielded_player_take_nothing_and_tell_nobody_until_its_end() {
    let mut rig = Rig::new(
        [ward(WARD, 6.0, halving(), shield(-1, 0.0, false))],
        Some(1),
    );
    let alice = rig.join(1);
    // Level-0 mobs: a swing is its stat 0 (6) times its stat 12 (0.95), whole: 5.
    let tier = crate::mobs::TierStats::of(Data::builtin(), 0, crate::mobs::MobRole::Normal, None);
    let seed = MobSeed {
        stats: tier.stats,
        ..MobSeed::new("testmob", Data::builtin(), 1e9)
    };
    let mob = rig.mobs(1, seed, 1)[0];
    let flying = MobSeed::new("testfly", Data::builtin(), 1e9)
        .with_attack(MobAttack::Ranged(firefly_attack()));
    let flying = MobSeed {
        stats: tier.stats,
        ..flying
    };
    let fly = rig.mobs(1, flying, 1)[0];
    rig.apply(alice, alice, WARD, Via::Applier, 0);
    let warded = rig.run(0, 6_000);
    assert!(swings(&warded, mob) > 0 && shots(&warded, fly) > 0);
    assert!(hurts(&warded, mob).is_empty() && hurts(&warded, fly).is_empty());
    assert!(nothing(&warded, 1).is_empty());
    // The ward ends at the first tick past 6 s: the swings and bullets land again, whole.
    let after = rig.run(6_000, 12_000);
    let landed = |attacker| -> Vec<f64> {
        hurts(&after, attacker)
            .into_iter()
            .map(|(victim, amount, form)| {
                assert_eq!((victim, form), (alice, HitForm::Direct));
                amount
            })
            .collect()
    };
    assert!(!landed(mob).is_empty());
    assert!(!landed(fly).is_empty());
    assert!(landed(mob).iter().all(|amount| *amount == 5.0));
}

#[test]
fn a_players_hit_on_a_shielded_player_tells_its_attacker_alone_that_it_took_nothing() {
    let (mut rig, alice, bob) = warded_duel(ward(WARD, 6.0, halving(), shield(-1, 0.0, false)));
    let struck = rig.strike(2, Strike::Ability, flat(1_000), 100);
    assert_eq!(
        to(&struck, 2),
        [&WorldEvent::NothingDealt {
            attacker: bob,
            target: alice
        }]
    );
    assert!(to(&struck, 1).is_empty());
}

#[test]
fn a_hit_with_f24_passes_the_shield_halved_and_one_with_flag_bit_2_passes_whole() {
    let (mut rig, alice, bob) = warded_duel(ward(WARD, 6.0, halving(), shield(-1, 0.0, false)));
    let taken = |rig: &mut Rig, damage: DamageInfo, ms: u64| -> Vec<f64> {
        hurts(&now(rig.strike(2, Strike::Ability, damage, ms), ms), bob)
            .into_iter()
            .map(|(victim, amount, _)| {
                assert_eq!(victim, alice);
                amount
            })
            .collect()
    };
    let passing = DamageInfo {
        passes_shields: true,
        ..flat(1_000)
    };
    assert_eq!(taken(&mut rig, passing, 100), [500.0]);
    let unfactored = DamageInfo {
        flags: crate::combat::NO_DAMAGE_FACTORS,
        ..flat(1_000)
    };
    // Past the first's hit window.
    assert_eq!(taken(&mut rig, unfactored, 400), [1_000.0]);
    // After the ward's end, a plain hit lands whole.
    rig.run(400, 6_040);
    assert_eq!(taken(&mut rig, flat(1_000), 6_100), [1_000.0]);
}

#[test]
fn a_shield_stops_after_its_uses_and_goes_after_them_when_f8_is_set() {
    for consumed in [true, false] {
        let mut rig = Rig::new(
            [ward(WARD, 60.0, Vec::new(), shield(2, 0.0, consumed))],
            Some(1),
        );
        let alice = rig.join(1);
        let bob = rig.join(2);
        rig.pvp();
        let id = added(rig.apply(alice, alice, WARD, Via::Applier, 0).outcome());
        let first = rig.strike(2, Strike::Ability, flat(1_000), 100);
        assert_eq!(nothing(&now(first, 100), 2), [(100, bob, alice)]);
        let second = rig.strike(2, Strike::Ability, flat(1_000), 200);
        assert_eq!(nothing(&now(second.clone(), 200), 2), [(200, bob, alice)]);
        let removed = to(&second, 1).iter().any(
            |event| matches!(event, WorldEvent::EffectRemoved { effect, .. } if *effect == id),
        );
        assert_eq!(removed, consumed);
        assert_eq!(rig.effects().get(id).is_some(), !consumed);
        // The third hit lands, the shield spent or gone.
        let third = now(rig.strike(2, Strike::Ability, flat(1_000), 300), 300);
        assert_eq!(hurts(&third, bob), [(alice, 1_000.0, HitForm::Direct)]);
    }
}

#[test]
fn a_shields_distance_gate_and_least_share_choose_the_hits_it_clamps() {
    let gated = Shield {
        min_distance: 2,
        max_distance: 6,
        ..shield(-1, 0.0, false)
    };
    let (mut rig, _, bob) = warded_duel(ward(WARD, 60.0, Vec::new(), gated));
    // Bob shoots from 1, 4 and 8 blocks along +x, each past the last one's hit window: only the
    // hit from 4 is clamped.
    let mut away = 0.0;
    for (distance, lands, ms) in [(1.0, true, 100), (4.0, false, 400), (8.0, true, 700)] {
        rig.step(2, distance - away, 0.0);
        away = distance;
        let from = rig.view().player(SessionId(2)).unwrap().position;
        let shot = Strike::Shot {
            origin: [from.x, from.y + 1.0, from.z],
            direction: [-1.0, 0.0, 0.0],
        };
        let struck = now(rig.strike(2, shot, flat(1_000), ms), ms);
        assert_eq!(!hurts(&struck, bob).is_empty(), lands, "{distance}");
        assert_eq!(nothing(&struck, 2).is_empty(), lands, "{distance}");
    }
    // A least share of 0.5 of her 10,000: 4,000 lands, 6,000 is clamped.
    let (mut rig, alice, bob) = warded_duel(ward(WARD, 60.0, Vec::new(), shield(-1, 0.5, false)));
    let small = now(rig.strike(2, Strike::Ability, flat(4_000), 100), 100);
    assert_eq!(hurts(&small, bob), [(alice, 4_000.0, HitForm::Direct)]);
    let large = now(rig.strike(2, Strike::Ability, flat(6_000), 400), 400);
    assert_eq!(nothing(&large, 2), [(400, bob, alice)]);
}

// the periodic spawner

#[test]
fn a_periodic_spawner_hits_what_its_finder_finds_at_each_fire_on_its_own_period_however_refreshed()
{
    const AURA: &str = "abilities/test/aura";
    let pulse = Pulse {
        applies: by_holder(DOT),
        period: 0.8,
        at_holder: false,
        keeps_holder: false,
        shape: None,
        bone: String::new(),
        offset: [0.0; 3],
        delay: 0.0,
    };
    let mut aura = Prefab {
        finder: Some(Box::new(finder_of(16, 5.0, &["Hostile"], "None"))),
        ..prefab(AURA, 0x108, base(10.0), EffectDetail::Pulse(pulse))
    };
    // Refreshable (f6), as a refresh needs.
    aura.refreshes.refreshable = true;
    let nothing = || hit(0, 4, 0.0, "");
    let burn = dot(DOT, 0.1, 1.0, hit(10, 1, 1.0, ""), nothing(), nothing());
    let mut rig = Rig::new([aura, burn], Some(1));
    let alice = rig.join(1);
    let first = rig.mob(1, 1e9);
    // Its first fire comes with its add; Alice puts it on again every 0.32 s, and a second mob
    // comes at 1 s.
    let mut events = now(rig.apply(alice, alice, AURA, Via::Applier, 0).events, 0);
    let mut second = None;
    for ms in (40..=2_520).step_by(40) {
        events.extend(rig.run(ms - 40, ms));
        if ms == 1_000 {
            second = Some(rig.mob(1, 1e9));
        }
        if ms % 320 == 0 {
            let refreshed = rig.apply(alice, alice, AURA, Via::Applier, ms);
            assert!(matches!(refreshed.outcome(), Some(Outcome::Refreshed(_))));
            events.extend(now(refreshed.events, ms));
        }
    }
    // Every 0.8 s from its add, each fire's 10 + 1.0 x spell damage on what it finds then.
    let times = |mob| -> Vec<u64> {
        mob_hits(&events, 1, mob)
            .into_iter()
            .map(|(ms, amount, ..)| {
                assert_eq!(amount, 210.0);
                ms
            })
            .collect()
    };
    assert_eq!(times(first), [0, 800, 1_600, 2_400]);
    assert_eq!(times(second.unwrap()), [1_600, 2_400]);
}

/// A 0x2DA its holder holds adds its chance to the holder's hits on a target holding its target
/// tags (FACT `FUN_140696a30`, `FUN_140696820`): a sure crit on a dazed mob, none on a bare one.
#[test]
fn a_crit_on_tags_effect_adds_its_chance_on_a_target_holding_its_tags() {
    const SURE: &str = "abilities/test/sure_crit";
    const DAZED: &str = "abilities/test/dazed";
    let rule = libretrv_content::tables::CritOnTags {
        chance: 1.0,
        dealer: Vec::new(),
        target: vec!["no attack".to_owned()],
        dealer_all: false,
        target_all: false,
    };
    let component = libretrv_content::tables::CRIT_ON_TAGS_COMPONENT;
    let sure = prefab(SURE, component, base(60.0), EffectDetail::CritOnTags(rule));
    let mut dazed = bare(DAZED, 60.0);
    dazed.tags = vec!["no attack".to_owned()];
    let mut rig = Rig::new([sure, dazed], Some(1));
    let alice = rig.join(1);
    let (marked, plain) = (rig.mob(1, 1e9), rig.mob(1, 1e9));
    rig.apply(alice, alice, SURE, Via::Applier, 0);
    rig.apply(marked, marked, DAZED, Via::Applier, 0);
    let now = rig.at(100);
    let sim = &mut rig.instance().sim;
    let critical = [marked, plain].map(|mob| {
        let blow = Hit {
            dealer: sim.dealer_of(alice, None, now).unwrap(),
            damage: DamageInfo {
                critical: 1.0,
                ..flat(100)
            },
            form: HitForm::Direct,
            tags: &[],
            spike: false,
        };
        let landing = sim.land(mob, &blow, now, Rolls::Never).unwrap();
        let told = to(&landing.events, 1);
        told.into_iter().find_map(|event| match event {
            WorldEvent::MobHit { critical, .. } => Some(*critical),
            _ => None,
        })
    });
    assert_eq!(critical, [Some(true), Some(false)]);
}

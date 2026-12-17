//! The ability entities and the finder on made-up prefabs built through libretrv-content's structs,
//! in a hub of the registry with made-up players and mobs. The hub's ground, stone without a
//! plaza, tops out at y 32, its spawn at (0.5, 32, 0.5), and the mobs of a spawn stand at
//! (3.5, 32, 0.5), (3.5, 32, 2.5), (3.5, 32, −1.5), (5.5, 32, 1.5) and (5.5, 32, −0.5) beside the
//! player at the spawn. A newborn mob does nothing for its first 250 ms (tuning.yaml's
//! `ai.wake_ms`); the tests that need mobs run within it, but for those that need it awake or gone.

use crate::data::Data;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{
    AbilityUse, AbilityUses, Applies, ApplyEffects, AreaCap, AtSpawn, Beam, Behaviour, BodyCapsule,
    BrainSwing, Cells, ClassGear, ClassInfo, Clip, Condition, CooldownChange, DamageInfo,
    DamageOverTime, DamageParameters, Effect as Component, EffectBase, EffectDetail, Explosion,
    FAN_USE, FINDER_COMPONENT, Fan, Filter, Finder, GRAPH_MODE, GrowthScale, HealingParameters,
    ITEM_EFFECTS_USE, InlineEffect, Intercept, InterceptEntry, ItemEffects, KeyTimes, LAUNCHER_USE,
    Launcher, MELEE_COMPONENT, Melee, MeleeShape, MeleeVolume, Modifier, PULL_COMPONENT,
    PaletteEntry, Periodic, PickupDrop, PlayAnimation, Prefab, Prefabs, Projectile, Pulse,
    RandomEffect, Readiness, Remove, Requirements, Returner, RigidBody, Ring, SELF_CAST_USE,
    SUMMON_USE, SWAP_COMPONENT, SelfCast, Sequence, Shield, Shooter, ShotEvent, ShotTimes,
    SlotHide, SpawnPrefabs, Spawner, StatEffect, Stun, Summon, Swap, SwingPath, SwingSample,
    THROWER_USE, TextKey, ThrowPoint, Thrower, Trigger, UseKind, prefab_key,
};
use libretrv_store::{Store, WorldId};

use super::finder::{
    self, FRIENDLY, HOSTILE, HOSTILE_VALID_TARGET, HURTABLE, IS_OWNER, NONE, RANDOM,
};
use super::*;
use crate::abilities::{AbilityInput, Aim, PickedBy, Prediction};
use crate::combat::{
    DOUBLE_HIT_CHANCE, Dice, HitKind, OUTGOING_DAMAGE, PHYSICAL_DAMAGE, SPELL_DAMAGE, Strike,
};
use crate::content::WorldContent;
use crate::effects::{EffectMap, Outcome, PLAYER_TEAM, Refusal};
use crate::entities::Marked;
use crate::mobs::{MobSeed, TICK};
use crate::progress::Progress;
use crate::registry::Registry;
use crate::stats::{ENERGY_REGEN, MAX_ENERGY, Source, StatChange};
use crate::test_rig::*;
use crate::wear::BlockTool;
use crate::{
    Block, BlockCatalog, BlockId, BlockPos, ClassCatalog, Instance, PlayerSeed, Position, Rotation,
};
use contact::REST_OFFSET;
use sweep::{Body, Capsule, Shape};

// made-up prefabs

const SHOOTER: &str = "abilities/test/Shooter";
const BULLET: &str = "abilities/test/Bullet";
const CHILL: &str = "abilities/test/chill";
const ICICLE: &str = "abilities/test/icicle";
const IMPACT: &str = "abilities/test/impact";
const BLAST: &str = "abilities/test/blast";
const SMALL_BLAST: &str = "abilities/test/small_blast";
const BLAST_SPAWNER: &str = "abilities/test/blast_spawner";
const MARK: &str = "abilities/test/mark";
const OTHER: &str = "abilities/test/other";
const SHUNNED: &str = "abilities/test/shunned";
const SHARD: &str = "abilities/test/shard";
const WARD: &str = "abilities/test/ward";
const PIERCER: &str = "abilities/test/piercer";

/// The tag of [`IMPACT`]'s prefab in the birth-effects test, which [`SHUNNED`] is immune to.
const IMPACT_TAG: &str = "test_impact_tag";

/// The top of the hub's ground: a player and a mob stand at this y.
const GROUND: f32 = 32.0;

/// The rig's stone and its grass tuft.
const STONE: BlockId = BlockId(3);
const PLANT: BlockId = BlockId(4);

/// A hit of `flat` physical damage, its effect `on_hit` (none for "").
fn hit(flat: i64, on_hit: &str) -> DamageParameters {
    DamageParameters {
        hit: DamageInfo {
            flat,
            damage_type: 0,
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

/// A damage over time every second whose start, ticks and end are hits of 0.
fn over_time() -> DamageOverTime {
    DamageOverTime {
        start: hit(0, ""),
        end: hit(0, ""),
        tick: hit(0, ""),
        interval: 1.0,
        modifiers: Vec::new(),
        growth: 0.0,
        pvp_only: false,
    }
}

/// A pulse every second that applies nothing, unshaped, about its holder, with no delay.
fn still_pulse() -> Pulse {
    Pulse {
        applies: Applies::default(),
        period: 1.0,
        at_holder: false,
        keeps_holder: false,
        shape: None,
        bone: String::new(),
        offset: [0.0; 3],
        delay: 0.0,
    }
}

/// A shooter of [`BULLET`] at `speed` for `life` seconds.
fn shooter(speed: f32, life: f32) -> AbilityUse {
    AbilityUse {
        path: prefab_key(SHOOTER),
        components: vec![0xBA],
        kind: UseKind::Shooter(Shooter {
            speed,
            life,
            cost: 0,
            state: String::new(),
            bullets: vec![prefab_key(BULLET)],
            interruptible: true,
            cast_modifiers: Vec::new(),
            keep_shooting: true,
            fuel_type: 0,
            fuel_amount: 0.0,
            pierces_bodies: false,
            pierces_terrain: false,
            cooldown: 0.0,
            bone: String::new(),
            lead: 0.0,
            charges: 1,
        }),
        ..AbilityUse::default()
    }
}

/// A projectile of `mask` and `shape`, its hit `hit`, its gravity `gravity`.
fn projectile(
    path: &str,
    mask: i64,
    shape: Option<MeleeShape>,
    hit: DamageParameters,
    gravity: f32,
) -> Prefab {
    Prefab {
        path: prefab_key(path),
        components: vec![0x2E, 0xAE],
        projectile: Some(Box::new(Projectile {
            life: 9.0,
            hit,
            mask,
            shape,
            ..Projectile::default()
        })),
        gravity: Some(gravity),
        ..Prefab::default()
    }
}

/// [`BULLET`]: a straight projectile with a hit sphere of `radius`, 100 damage, its effect
/// `on_hit`.
fn bullet(radius: f32, on_hit: &str) -> Prefab {
    projectile(
        BULLET,
        0x40F,
        Some(MeleeShape::Sphere { radius }),
        hit(100, on_hit),
        0.0,
    )
}

/// [`BULLET`] with the area `area` about its body contacts, none for its ray alone, 100 damage.
fn bullet_with(area: Option<MeleeShape>) -> Prefab {
    projectile(BULLET, 0x40F, area, hit(100, ""), 0.0)
}

/// [`ICICLE`]: a projectile of no shape and no damage that falls at 24 blocks/s² and spawns
/// [`IMPACT`] with two of its caster's stats where it lands.
fn icicle() -> Prefab {
    let mut icicle = projectile(
        ICICLE,
        0x40F,
        None,
        DamageParameters {
            hit: DamageInfo::DEFAULT,
            on_hit: String::new(),
            second_effect: String::new(),
        },
        -24.0,
    );
    icicle.spawner = Some(Box::new(Spawner {
        prefab: prefab_key(IMPACT),
        stats: vec![1, 7],
        ..Spawner::default()
    }));
    icicle
}

/// [`IMPACT`]: it goes after `lifetime` seconds and applies `at_spawn` at its birth. Its 0x0E
/// makes it take only the stats its spawner lists.
fn impact(lifetime: f64, at_spawn: Option<AtSpawn>) -> Prefab {
    Prefab {
        path: prefab_key(IMPACT),
        components: vec![0x2E, 0x0E, 0x142, 0x140],
        stats: Some(Vec::new()),
        lifetime: Some(lifetime),
        at_spawn,
        ..Prefab::default()
    }
}

/// An explosion of a sphere of `radius`, 50 damage, at most `most` targets.
fn blast(path: &str, radius: f32, most: i64) -> Prefab {
    blast_with(path, radius, most, "")
}

/// [`blast`] with the hit's effect `on_hit` (none for "").
fn blast_with(path: &str, radius: f32, most: i64, on_hit: &str) -> Prefab {
    Prefab {
        path: prefab_key(path),
        components: vec![0x2E, 0xB2],
        explosion: Some(Box::new(Explosion {
            hit: hit(50, on_hit),
            shape: Some(MeleeShape::Sphere { radius }),
            offset: [0.0; 3],
            max_targets: most,
            removes: true,
        })),
        ..Prefab::default()
    }
}

/// [`WARD`]: an entity that neither flies nor explodes and has no timed removal.
fn ward() -> Prefab {
    Prefab {
        path: prefab_key(WARD),
        components: vec![0x2E],
        ..Prefab::default()
    }
}

/// An effect of `duration` seconds and `immunity` tags of the kind `component`.
fn effect(
    path: &str,
    component: u64,
    duration: f32,
    immunity: &[&str],
    detail: EffectDetail,
) -> Prefab {
    let base = EffectBase {
        immunity: immunity.iter().map(|tag| (*tag).to_owned()).collect(),
        ..base(duration)
    };
    prefab(path, component, base, detail)
}

/// `prefab` refreshable (f6): its re-apply refreshes a held copy rather than adding one.
fn refreshable(mut prefab: Prefab) -> Prefab {
    prefab.refreshes.refreshable = true;
    prefab
}

// the rig

/// A hub with the abilities `uses` and the prefabs `prefabs`, assessed as the install's are, no
/// protected area, its players and mobs made up; the instance's switches as the registry leaves
/// them, deaths on.
struct Rig {
    store: Store,
    registry: Registry,
    world: WorldId,
    t0: Instant,
}

impl Rig {
    fn new(uses: Vec<AbilityUse>, prefabs: Vec<Prefab>) -> Self {
        Self::preferring(uses, prefabs, None)
    }

    /// [`Rig::new`] with its one class's gear table preferring the damage type `preferred` (f18;
    /// none for no table at all).
    fn preferring(uses: Vec<AbilityUse>, prefabs: Vec<Prefab>, preferred: Option<i64>) -> Self {
        let gear = preferred.map(|preferred| {
            (
                "knight".to_owned(),
                ClassGear {
                    preferred_damage_type: Some(preferred),
                    ..ClassGear::default()
                },
            )
        });
        Self::with_content(uses, prefabs, |content| {
            content.with_class_gear(gear.into_iter().collect::<BTreeMap<_, _>>())
        })
    }

    /// [`Rig::new`] with its content, its one class the knight, changed by `change`.
    fn with_content(
        uses: Vec<AbilityUse>,
        prefabs: Vec<Prefab>,
        change: impl FnOnce(WorldContent) -> WorldContent,
    ) -> Self {
        let mut store = Store::open_in_memory().unwrap();
        // The integration tests' palette and a grass tuft (kind 8) beside it, a plant bullets
        // pass.
        let mut palette = palette();
        palette.entries.push(PaletteEntry {
            index: 4,
            path: "placeable/block/test/plant_01".to_owned(),
            block_type: None,
            flags: None,
            value: None,
            raw: [Some(16), Some(0), Some(0)],
        });
        let blocks = BlockCatalog::from_palette(&palette).unwrap();
        let effects = Prefabs::from_prefabs(prefabs);
        let content = Arc::new(change(
            WorldContent::new(
                blocks,
                ClassCatalog::from_classes(&[class("knight")]).unwrap(),
            )
            .with_abilities(AbilityUses::from_uses(uses).with_readiness(&effects))
            .with_prefabs(effects),
        ));
        let mut factory = flat_hub(&content.blocks);
        // Stone to the top everywhere, no plaza block that bodies fall through, and walls may
        // stand anywhere.
        factory.hub.terrain.plaza_radius = None;
        factory.hub.initial_protection = Vec::new();
        let mut registry = registry(content, factory);
        let world = registry.ensure_hub(&mut store).unwrap();
        Self {
            store,
            registry,
            world,
            t0: Instant::now(),
        }
    }

    /// The player of `session`, a made-up account, at the hub's spawn with stat 27 at 1: its
    /// entity.
    fn join(&mut self, session: u64) -> EntityId {
        self.join_seeded(session, |seed| seed)
    }

    /// [`Rig::join`] with its seed changed by `change`.
    fn join_seeded(
        &mut self,
        session: u64,
        change: impl FnOnce(PlayerSeed) -> PlayerSeed,
    ) -> EntityId {
        let mut seed = PlayerSeed::new(account(&mut self.store, session));
        seed.base_stats[PROJECTILE_SPEED] = 1.0;
        self.registry
            .join_hub(&mut self.store, SessionId(session), change(seed))
            .unwrap();
        self.registry.player(SessionId(session)).unwrap().entity
    }

    /// The world's PvP switch on.
    fn pvp(&mut self) {
        pvp(&mut self.registry, &mut self.store, self.world);
    }

    /// The player of `session` moves to stand at `x`, `z`.
    fn place(&mut self, session: u64, x: f32, z: f32) {
        self.registry
            .move_player(
                SessionId(session),
                Position::new(x, GROUND, z),
                Rotation::default(),
                [0.0; 3],
            )
            .unwrap();
    }

    /// `count` mobs of `seed` beside `session`'s player, born at the rig's start.
    fn mobs(&mut self, session: u64, seed: MobSeed, count: usize) -> Vec<EntityId> {
        spawn(&mut self.registry, session, seed, count, self.t0)
    }

    fn mob(&mut self, session: u64) -> EntityId {
        self.mobs(session, testmob(), 1)[0]
    }

    /// A stone block in each of `cells`.
    fn wall(&mut self, cells: &[[i32; 3]]) {
        self.blocks(cells, STONE);
    }

    /// A block of `block` in each of `cells`.
    fn blocks(&mut self, cells: &[[i32; 3]], block: BlockId) {
        for &[x, y, z] in cells {
            self.registry
                .edit_block(SessionId(1), BlockPos::new(x, y, z), Block::Palette(block))
                .unwrap();
        }
    }

    /// One mob of `seed` at (`x`, ground, `z`), a block's centre: born beside session 2's player,
    /// moved for it.
    fn mob_at(&mut self, seed: MobSeed, x: f32, z: f32) -> EntityId {
        self.place(2, x - 3.0, z);
        self.mobs(2, seed, 1)[0]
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

    /// `session`'s ability input `input` at `ms`, through the registry.
    fn input(&mut self, session: u64, ms: u64, input: AbilityInput) -> Vec<Outgoing> {
        let now = self.at(ms);
        self.registry.ability_input(SessionId(session), input, now)
    }

    /// The registry's tick at `ms`.
    fn tick(&mut self, ms: u64) -> Vec<Outgoing> {
        let now = self.at(ms);
        self.registry.tick(now)
    }

    /// `call` on the instance at `ms`, outside the tick.
    fn outside<T>(&mut self, ms: u64, call: impl FnOnce(&mut Instance, Instant) -> T) -> T {
        let now = self.at(ms);
        let instance = self.registry.instance_mut(self.world).unwrap();
        call(instance, now)
    }

    /// `owner`'s shot of [`SHOOTER`] at `ms`, its draw `draw`.
    fn fire(
        &mut self,
        owner: EntityId,
        origin: [f32; 3],
        direction: [f32; 3],
        draw: u64,
        ms: u64,
    ) -> Vec<Outgoing> {
        self.outside(ms, |instance, now| {
            instance.fire(shot(owner, SHOOTER, draw, (origin, direction), now), now)
        })
    }

    /// Spawns `spawn` at `ms`.
    fn spawn(&mut self, spawn: EntitySpawn, ms: u64) -> Vec<Outgoing> {
        self.outside(ms, |instance, now| {
            let (sim, blocks) = instance.sim_and_blocks();
            sim.spawn_at(&blocks, spawn, now, 0)
        })
    }

    /// The entities `finder` picks about `caster` at `ms`.
    fn find(&mut self, caster: EntityId, finder: &Finder, ms: u64) -> Vec<EntityId> {
        self.outside(ms, |instance, now| {
            finder::find(&mut instance.sim, caster, finder, now)
        })
    }
}

/// `owner`'s shot of the shooter at `path` that arrived at `arrived`, its draw `draw`.
fn shot(
    owner: EntityId,
    path: &str,
    draw: u64,
    (origin, direction): ([f32; 3], [f32; 3]),
    arrived: Instant,
) -> Fire {
    Fire {
        owner,
        item: 0,
        path: prefab_key(path),
        draw,
        origin,
        direction,
        arrived,
        shot: 0,
        hit: ShotHit::Full,
        hook: None,
    }
}

/// The bullet of a [`WorldEvent::BulletFired`] among `events` to session 1.
fn fired(events: &[Outgoing]) -> EntityId {
    match to(events, 1)[..] {
        [WorldEvent::BulletFired { bullet, .. }] => *bullet,
        ref other => panic!("{other:?}"),
    }
}

/// The views of the ability entities born among `events` to session 1.
fn born(events: &[Outgoing]) -> Vec<&AbilityEntityView> {
    to(events, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::AbilityEntitySpawned(view) => Some(view),
            _ => None,
        })
        .collect()
}

/// The mobs hit among `events` to session 1, in order.
fn mobs_hit(events: &[Outgoing]) -> Vec<EntityId> {
    hits(&to(events, 1))
        .into_iter()
        .map(|(mob, _)| mob)
        .collect()
}

/// The entities gone among `events` to session 1, with where.
fn gone(events: &[Outgoing]) -> Vec<(EntityId, [f32; 3])> {
    to(events, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::AbilityEntityGone { entity, position } => Some((*entity, *position)),
            _ => None,
        })
        .collect()
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

// bullets

#[test]
fn a_bullet_hits_a_mob_in_its_path_at_the_right_tick_and_misses_one_behind_a_wall() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let (alice, bob) = (rig.join(1), rig.join(2));
    let mobs = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1000.0), 2);
    rig.wall(&[[2, 33, 2]]);
    let shot = rig.fire(alice, [0.5, 33.2, 0.5], [2.0, 0.0, 0.0], 7, 0);
    // Its spawn alone: its birth sweeps the steps that begin within a tick, to x 2.5, and meets
    // nothing.
    let open = fired(&shot);
    assert!(matches!(
        to(&shot, 2)[..],
        [WorldEvent::BulletFired { bullet, owner, team, draw: 7, prefab, origin, velocity, life, .. }]
            if *bullet == open && *owner == alice && *team == PLAYER_TEAM && *prefab == prefab_key(BULLET)
                && *origin == [0.5, 33.2, 0.5] && *velocity == [30.0, 0.0, 0.0]
                && *life == Duration::from_secs(1)
    ));
    // The other meets the wall at x 2, 0.05 s on, in a step its birth sweeps: it stops there.
    let walled = fired(&rig.fire(bob, [0.5, 33.2, 2.5], [1.0, 0.0, 0.0], 8, 0));
    // The open bullet's ray enters the mob's capsule (the default body, radius 0.8 about a core
    // up to 1.04 above its feet) at x 2.716, 0.074 s on: in the step from 2/30 s, which begins
    // before the tick after the one at 40 ms, so that one sweeps it. The walled bullet is gone at
    // it, resting 0.001 off the wall's face, its mob behind the wall unhit.
    let first = rig.tick(40);
    assert_eq!(mobs_hit(&first), [mobs[0]]);
    assert!(matches!(
        to(&first, 1).iter().find(|event| matches!(event, WorldEvent::MobHit { .. })),
        Some(WorldEvent::MobHit { attacker, kind: HitKind::Shot, amount, .. })
            if *attacker == alice && *amount == 100.0
    ));
    let [(entity, at)] = gone(&first)[..] else {
        panic!("{first:?}");
    };
    assert_eq!(entity, walled);
    assert!(near(at[0], 2.0 - REST_OFFSET) && near(at[2], 2.5), "{at:?}");
    // The hit bullet is gone a tick after its hit, where it rests: its entry, 0.001 out along
    // the capsule's normal.
    let second = rig.tick(80);
    let [(entity, at)] = gone(&second)[..] else {
        panic!("{second:?}");
    };
    assert_eq!(entity, open);
    assert!(near(at[0], 2.715_18) && near(at[1], 33.200_2), "{at:?}");
    assert!(mobs_hit(&second).is_empty());
}

#[test]
fn a_fast_bullet_stops_at_a_wall_and_spares_the_mob_behind_it_in_the_same_step() {
    let mut rig = Rig::new(vec![shooter(170.0, 1.0)], vec![bullet(0.25, "")]);
    let alice = rig.join(1);
    rig.mob(1);
    rig.wall(&[[2, 33, 0]]);
    // At 170 blocks/s a step is 5.7 blocks: the wall's face at x 2 and the mob's body, met from
    // x 2.72, lie in its first step, which its birth sweeps.
    let shot = rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0);
    let bullet = fired(&shot);
    let next = rig.tick(40);
    assert!(mobs_hit(&next).is_empty());
    let [(entity, at)] = gone(&next)[..] else {
        panic!("{next:?}");
    };
    assert_eq!(entity, bullet);
    assert!(
        near(at[0], 2.0 - REST_OFFSET) && near(at[1], 33.2) && near(at[2], 0.5),
        "{at:?}"
    );
    assert!(mobs_hit(&rig.tick(80)).is_empty());
}

#[test]
fn a_bullet_flies_at_f0_times_its_owners_stat_27_and_hits_in_its_spawn_frame_within_a_tick() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[PROJECTILE_SPEED] = 2.0;
        seed
    });
    let mob = rig.mob(1);
    let shot = rig.fire(alice, [0.5, 33.2, 0.5], [2.0, 0.0, 0.0], 1, 0);
    let told = to(&shot, 1);
    let WorldEvent::BulletFired {
        bullet, velocity, ..
    } = told[0]
    else {
        panic!("{told:?}");
    };
    assert_eq!(*velocity, [60.0, 0.0, 0.0]);
    // At 60 blocks/s it meets the mob's body at x 2.72 0.037 s on, in its second step, which
    // begins within a tick of its birth: the hit goes with its spawn.
    assert_eq!(mobs_hit(&shot), [mob]);
    let [(entity, _)] = gone(&rig.tick(40))[..] else {
        panic!("not gone");
    };
    assert_eq!(entity, *bullet);
}

#[test]
fn a_bullet_past_its_life_is_gone_at_the_first_tick_past_it() {
    let mut rig = Rig::new(vec![shooter(30.0, 0.1)], vec![bullet(0.25, "")]);
    let alice = rig.join(1);
    let shot = fired(&rig.fire(alice, [0.5, 33.2, 0.5], [0.0, 0.0, 1.0], 1, 0));
    assert!(gone(&rig.tick(40)).is_empty());
    assert!(gone(&rig.tick(80)).is_empty());
    let [(entity, at)] = gone(&rig.tick(120))[..] else {
        panic!("not gone");
    };
    assert_eq!(entity, shot);
    // Where its life ended: 0.1 s at 30 blocks/s.
    assert!(near(at[2], 3.5), "{at:?}");
}

#[test]
fn a_player_fires_three_bullets_per_tenth_of_a_second_at_most() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let (alice, bob) = (rig.join(1), rig.join(2));
    let from = [0.5, 33.2, 0.5];
    for (draw, ms) in [(1, 0), (2, 0), (3, 1)] {
        fired(&rig.fire(alice, from, [0.0, 0.0, 1.0], draw, ms));
    }
    assert!(rig.fire(alice, from, [0.0, 0.0, 1.0], 4, 50).is_empty());
    // Another player's cap is its own; the first's frees a bullet 0.1 s after each.
    fired(&rig.fire(bob, from, [0.0, 0.0, 1.0], 5, 50));
    fired(&rig.fire(alice, from, [0.0, 0.0, 1.0], 6, 100));
    // No bullet for a shooter the content does not hold, or a shot of no direction.
    let none = rig.outside(300, |instance, now| {
        let aim = (from, [1.0, 0.0, 0.0]);
        instance.fire(shot(alice, "abilities/test/none", 5, aim, now), now)
    });
    assert!(none.is_empty());
    assert!(rig.fire(alice, from, [0.0; 3], 6, 300).is_empty());
}

#[test]
fn a_shots_origin_far_from_its_owner_is_replaced_by_the_owners_stand_in() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let alice = rig.join(1);
    let far = rig.fire(alice, [9.5, 33.0, 0.5], [1.0, 0.0, 0.0], 1, 0);
    assert!(matches!(
        to(&far, 1)[..],
        [WorldEvent::BulletFired { origin, .. }] if *origin == [0.5, GROUND + BONE_HEIGHT, 0.5]
    ));
}

#[test]
fn a_bullets_effect_lands_as_a_hits_effect_in_map_f0_with_the_source_its_id_plus_1() {
    let mut rig = Rig::new(
        vec![shooter(30.0, 1.0)],
        vec![bullet(0.25, CHILL), bare(CHILL, 2.0)],
    );
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let shot = fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
    let hit = rig.tick(40);
    let told = to(&hit, 1);
    let at = told
        .iter()
        .position(|event| matches!(event, WorldEvent::MobHit { .. }))
        .unwrap();
    let source = i64::try_from(shot.0 + 1).unwrap();
    // Its id + 1 names nothing: the effect's own id is a later one.
    assert!(matches!(
        told[at + 1],
        WorldEvent::EffectAdded { holder, effect, map: EffectMap::F0, source: Some(s), caster, from, transient: false, prefab, .. }
            if *holder == mob && *s == source && effect.0 > shot.0 + 1 && *caster == alice
                && *from == alice && *prefab == prefab_key(CHILL)
    ));
    let held: Vec<_> = rig.view().effects().on(mob).collect();
    assert_eq!(held.len(), 1);
    assert_eq!((held[0].map, held[0].source), (EffectMap::F0, Some(source)));
}

/// In a PvP world each ability entity takes the other player and never its caster, Alice: one
/// rig per case, Bob standing at (`x`, 0.5).
#[test]
fn in_a_pvp_world_an_ability_entity_takes_the_other_player_and_never_its_caster() {
    // A bullet hits Bob and passes Alice: it leaves inside its owner's body, which it passes.
    fn bullet_hits(rig: &mut Rig, alice: EntityId, bob: EntityId) {
        fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
        let hit = rig.tick(40);
        assert!(matches!(
            to(&hit, 1)[..],
            [WorldEvent::PlayerHurt { victim, attacker, kind: HitKind::Shot, amount, .. }, ..]
                if *victim == bob && *attacker == alice && *amount == 100.0
        ));
    }
    // An explosion hurts Bob in range: both stand 1 block from it.
    fn explosion_hurts(rig: &mut Rig, alice: EntityId, bob: EntityId) {
        rig.spawn(EntitySpawn::new(BLAST, [1.5, GROUND, 0.5], alice), 0);
        assert_eq!(players_hurt(&rig.tick(40)), [bob]);
        // One 3.72 from Bob misses him: a player is met as a column of 0.5, not his capsule of
        // 0.6.
        rig.spawn(EntitySpawn::new(BLAST, [6.22, GROUND, 0.5], alice), 80);
        assert!(players_hurt(&rig.tick(120)).is_empty());
    }
    // A finder about Alice's entity takes Bob alone.
    fn finder_takes(rig: &mut Rig, alice: EntityId, bob: EntityId) {
        let birth = rig.spawn(EntitySpawn::new(IMPACT, [1.5, GROUND, 0.5], alice), 0);
        let entity = born(&birth)[0].entity;
        let hostile = finder_of(-1, 6.0, &[HOSTILE, HURTABLE], NONE);
        assert_eq!(rig.find(entity, &hostile, 0), [bob]);
        let friendly = finder_of(-1, 6.0, &[FRIENDLY], NONE);
        assert!(rig.find(entity, &friendly, 0).is_empty());
    }
    // A shield on Bob takes a bullet and only its shooter is told, of nothing dealt.
    fn shield_takes(rig: &mut Rig, alice: EntityId, bob: EntityId) {
        rig.outside(0, |instance, now| {
            instance.apply_effect((bob, bob, None), SHIELD, Via::Applier, now)
        });
        fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
        let hit = rig.tick(40);
        assert!(hurts(&to(&hit, 1)).is_empty() && hurts(&to(&hit, 2)).is_empty());
        let nothing = |event: &WorldEvent| matches!(event, WorldEvent::NothingDealt { .. });
        let dealt = WorldEvent::NothingDealt {
            attacker: alice,
            target: bob,
        };
        assert_eq!(told_of(&hit, 1, nothing), [&dealt]);
        assert!(told_of(&hit, 2, nothing).is_empty());
        // Used up, the shield goes with its removal.
        for session in [1, 2] {
            assert!(
                to(&hit, session).iter().any(
                    |e| matches!(e, WorldEvent::EffectRemoved { holder, .. } if *holder == bob)
                ),
                "{session}"
            );
        }
        assert!(rig.view().effects().on(bob).next().is_none());
    }
    type Check = fn(&mut Rig, EntityId, EntityId);
    let shot = || vec![shooter(30.0, 1.0)];
    let cases: [(Vec<AbilityUse>, Vec<Prefab>, f32, Check); 4] = [
        (shot(), vec![bullet(0.25, "")], 3.5, bullet_hits),
        (vec![], vec![blast(BLAST, 3.2, 100)], 2.5, explosion_hurts),
        (vec![], vec![impact(1.0, None)], 2.5, finder_takes),
        (shot(), vec![bullet(0.25, ""), shield()], 3.5, shield_takes),
    ];
    for (uses, prefabs, x, check) in cases {
        let mut rig = Rig::new(uses, prefabs);
        let (alice, bob) = (rig.join(1), rig.join(2));
        rig.pvp();
        rig.place(2, x, 0.5);
        check(&mut rig, alice, bob);
    }
}

#[test]
fn a_leaving_player_takes_its_bullets_with_it() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let alice = rig.join(1);
    rig.join(2);
    let shot = fired(&rig.fire(alice, [0.5, 33.2, 0.5], [0.0, 0.0, 1.0], 1, 0));
    let left = rig.registry.leave(&mut rig.store, SessionId(1)).unwrap();
    assert!(matches!(
        to(&left.events, 2)[..],
        [WorldEvent::AbilityEntityGone { entity, .. }, ..] if *entity == shot
    ));
    // The leaver, told of its birth, is gone and told nothing.
    assert!(gone(&left.events).is_empty(), "{:?}", left.events);
}

#[test]
fn the_entities_tick_after_the_mobs_so_a_hit_is_told_after_its_mobs_move() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let from = [0.5, 33.2, 0.5];
    // A first bullet provokes it at the tick at 40 ms: it chases its attacker once awake.
    fired(&rig.fire(alice, from, [1.0, 0.0, 0.0], 1, 0));
    assert_eq!(mobs_hit(&rig.tick(40)), [mob]);
    rig.tick(80);
    // The second meets it at the tick at 280 ms, the first it is awake at, where it sets off.
    fired(&rig.fire(alice, from, [1.0, 0.0, 0.0], 2, 240));
    let woke = rig.tick(280);
    let told = to(&woke, 1);
    let moved = told
        .iter()
        .position(
            |event| matches!(event, WorldEvent::MobMoved { mob: moving, .. } if *moving == mob),
        )
        .unwrap_or_else(|| panic!("it did not move: {told:?}"));
    let hit = told
        .iter()
        .position(|event| matches!(event, WorldEvent::MobHit { mob: hit, .. } if *hit == mob))
        .unwrap_or_else(|| panic!("no hit: {told:?}"));
    assert!(moved < hit, "{told:?}");
}

// falling projectiles

#[test]
fn a_falling_icicle_lands_on_the_block_below_after_about_the_root_of_2h_over_24() {
    let mut rig = Rig::new(vec![], vec![icicle(), impact(1.0, None)]);
    let alice = rig.join(1);
    let height = 4.5;
    let spawn = EntitySpawn {
        scale: Some(0.5),
        mask: Some(TERRAIN_MASK),
        ..EntitySpawn::new(ICICLE, [0.5, GROUND + height, 0.5], alice)
    };
    let birth = rig.spawn(spawn, 0);
    let [view] = born(&birth)[..] else {
        panic!("{birth:?}");
    };
    let falling = view.entity;
    assert_eq!(
        (view.flies, view.scale, view.mask, view.caster, view.parent),
        (true, Some(0.5), Some(1), alice, None)
    );
    let fall = (2.0 * height / 24.0).sqrt();
    let (ms, landed) = (1..=30)
        .map(|k| 40 * k)
        .find_map(|ms| {
            let events = rig.tick(ms);
            born(&events).first().map(|view| (ms, (*view).clone()))
        })
        .expect("it never landed");
    // Its landing's step is swept at the last tick before the step begins, or the tick it begins
    // at: never after the fall's end, and at most a step and a tick before it.
    let seconds = ms as f32 / 1000.0;
    assert!(
        seconds <= fall + 1e-3 && seconds > fall - STEP_SECONDS - TICK.as_secs_f32(),
        "{seconds} for {fall}"
    );
    assert_eq!(landed.prefab, prefab_key(IMPACT));
    assert!(near(landed.position[1], GROUND) && near(landed.position[0], 0.5));
    assert_eq!(
        landed.stats.as_ref().map(|stats| stats.listed.clone()),
        Some(vec![1, 7])
    );
    // The icicle is gone at the next tick, where it landed.
    let [(entity, at)] = gone(&rig.tick(ms + 40))[..] else {
        panic!("the icicle stayed");
    };
    assert_eq!(entity, falling);
    assert!(near(at[1], GROUND + REST_OFFSET));
}

#[test]
fn a_shaped_projectile_spawned_with_mask_1_falls_through_a_mobs_body_onto_the_block() {
    let mut rig = Rig::new(
        vec![],
        vec![projectile(
            SHARD,
            0x40F,
            Some(MeleeShape::Sphere { radius: 0.25 }),
            hit(100, ""),
            0.0,
        )],
    );
    let alice = rig.join(1);
    let mob = rig.mob(1);
    // Straight down through the mob's body at (3.5, 0.5), from 3 blocks above its feet at 30
    // blocks/s: the ground at 0.1 s.
    let drop = |mask: Option<i64>| EntitySpawn {
        velocity: [0.0, -30.0, 0.0],
        mask,
        ..EntitySpawn::new(SHARD, [3.5, GROUND + 3.0, 0.5], alice)
    };
    let birth = rig.spawn(drop(Some(TERRAIN_MASK)), 0);
    let shard = born(&birth)[0].entity;
    let mut events = birth;
    for ms in [40, 80, 120, 160, 200] {
        events.extend(rig.tick(ms));
    }
    // Mask 1 meets the blocks alone: it lands on the ground, the mob unhit.
    assert!(mobs_hit(&events).is_empty(), "{events:?}");
    let [(entity, at)] = gone(&events)[..] else {
        panic!("{events:?}");
    };
    assert_eq!(entity, shard);
    assert!(
        near(at[1], GROUND + REST_OFFSET) && near(at[0], 3.5),
        "{at:?}"
    );
    // Its own mask meets the mob on the same way, in a step its birth sweeps.
    assert_eq!(mobs_hit(&rig.spawn(drop(None), 200)), [mob]);
}

// a summon's release (Ice Crash)

const CRASH: &str = "abilities/test/crash";

/// [`CRASH`]: a summon of one [`ICICLE`] at the client's target (f17), released at its end.
fn crash() -> AbilityUse {
    AbilityUse {
        path: prefab_key(CRASH),
        components: vec![SUMMON_USE, 0x146],
        kind: UseKind::Summon(Summon {
            count: 1,
            range: 5.0,
            width: 0.0,
            cost: 0.0,
            weapon: false,
            cooldown: 0.0,
            cast_modifiers: Vec::new(),
            release: 1,
            end_state: String::new(),
            height: 4.5,
            aim_marker: String::new(),
            use_target: true,
            scale: true,
            charges: 1,
        }),
        spawner: Some(Spawner {
            prefab: prefab_key(ICICLE),
            stats: vec![1, 7],
            ..Spawner::default()
        }),
        ..AbilityUse::default()
    }
}

/// A rig of [`crash`], whose [`ICICLE`] lands as [`BLAST`], which puts [`CHILL`] on what it hits.
fn crash_rig() -> Rig {
    let mut falling = icicle();
    falling.spawner = Some(Box::new(Spawner {
        prefab: prefab_key(BLAST),
        ..Spawner::default()
    }));
    let chill = blast_with(BLAST, 3.2, 100, CHILL);
    Rig::new(vec![crash()], vec![falling, chill, bare(CHILL, 2.0)])
}

/// Player 1's Ice Crash at `ms`, aimed at `aim` unless `None`: what its end tells.
fn ice_crash(rig: &mut Rig, ms: u64, aim: Option<Aim>) -> Vec<Outgoing> {
    let path = CRASH.to_owned();
    let begin = begin(88, 1, &path);
    rig.input(1, ms, begin);
    if let Some(Aim { direction, target }) = aim {
        let aim = AbilityInput::Aim {
            counter: 1,
            direction,
            target,
        };
        rig.input(1, ms, aim);
    }
    rig.input(1, ms, end(1, &path))
}

#[test]
fn ice_crash_summons_over_its_clamped_point_and_its_chain_lands_in_order() {
    let aim = |target: [f32; 3]| {
        let direction = [1.0, 0.0, 0.0];
        Some(Aim { direction, target })
    };
    let pillar = vec![[3, 32, 0], [3, 33, 0], [3, 34, 0]];
    // The caster stands at (0.5, 32, 0.5): each aim, the stone set, where the icicle is born.
    let rows = [
        // In range the target keeps its own y; past 5 blocks and within 1 it moves to 5 and to
        // 1, at the caster's y. Then 4.5 up.
        (aim([3.5, 32.5, 0.5]), vec![], [3.5, 37.0, 0.5]),
        (aim([8.5, 32.5, 0.5]), vec![], [5.5, 36.5, 0.5]),
        (aim([1.0, 32.5, 0.5]), vec![], [1.5, 36.5, 0.5]),
        // The target's own cell the bottom of a pillar of 3: stepped up 3, then 4.5.
        (aim([3.5, GROUND, 0.5]), pillar, [3.5, 39.5, 0.5]),
        // A ceiling 2 above: 1 below its face.
        (aim([3.5, GROUND, 0.5]), vec![[3, 34, 0]], [3.5, 33.0, 0.5]),
        // No aim: the caster's x and z.
        (None, vec![], [0.5, 36.5, 0.5]),
    ];
    for (aim, cells, at) in rows {
        let mut rig = crash_rig();
        rig.join(1);
        rig.wall(&cells);
        let released = ice_crash(&mut rig, 0, aim);
        let [view] = born(&released)[..] else {
            panic!("{released:?}");
        };
        let place = view.position;
        assert!(
            (0..3).all(|axis| near(place[axis], at[axis])),
            "{place:?}, not {at:?}"
        );
    }
    // One cast's chain, beside the caster's ally, her stat 1 a made-up 40 (the base array's 0).
    let mut rig = crash_rig();
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[1] = 40.0;
        seed
    });
    let npc = Some("collections/pet/test_npc".to_owned());
    let (ally, _) = rig.registry.set_ally(SessionId(1), npc, rig.t0).unwrap();
    let ally = ally.unwrap();
    // The caster turned to a made-up yaw, which its icicle faces.
    let (spot, turned) = (Position::new(0.5, GROUND, 0.5), Rotation::new(1.25, 0.0));
    rig.registry
        .move_player(SessionId(1), spot, turned, [0.0; 3])
        .unwrap();
    let mut told = ice_crash(&mut rig, 0, aim([3.5, 32.5, 0.5]));
    let icicle = born(&told)[0].clone();
    let scale = Data::builtin().player_scale();
    let (prefab, mask) = (prefab_key(ICICLE), Some(TERRAIN_MASK));
    assert_eq!(
        (&icicle.prefab, icicle.caster, icicle.parent, icicle.yaw),
        (&prefab, alice, None, Some(1.25))
    );
    assert_eq!((icicle.mask, icicle.scale), (mask, Some(scale)));
    // Its prefab holds no 0x0E: told whole, the client's base array but at its spawner's two
    // stats, which are the caster's (not at the caster's stat 27, say).
    let stats = icicle.stats.unwrap();
    let (sheet, base) = (stats.sheet(), client_base_stats());
    assert_eq!((stats.listed, stats.whole), (vec![1, 7], true));
    assert_eq!([sheet[1], sheet[7]], [stats.values[1], stats.values[7]]);
    assert!(
        (0..STAT_COUNT).all(|stat| matches!(stat, 1 | 7) || sheet[stat] == base[stat]),
        "{sheet:?}"
    );
    // Three mobs about the target, born late enough to sleep through the fall of about 0.65 s.
    for ms in (40..=480).step_by(40) {
        told.extend(rig.tick(ms));
    }
    let spawned = rig
        .registry
        .spawn_mobs(SessionId(1), testmob(), 3, rig.at(480));
    let mobs: Vec<EntityId> = spawned.unwrap().mobs.iter().map(|mob| mob.entity).collect();
    for ms in (520..=800).step_by(40) {
        told.extend(rig.tick(ms));
    }
    // It lands as the explosion and goes; the explosion hits the three in the order they were
    // born, nearest first here, each snared in map f0, and goes a tick later.
    let [_, explosion] = born(&told)[..] else {
        panic!("{told:?}");
    };
    assert_eq!(explosion.prefab, prefab_key(BLAST));
    let mut chain = vec![
        ("born", icicle.entity),
        ("born", explosion.entity),
        ("gone", icicle.entity),
    ];
    chain.extend(mobs.iter().flat_map(|&mob| [("hit", mob), ("snared", mob)]));
    chain.push(("gone", explosion.entity));
    let story: Vec<(&str, EntityId)> = to(&told, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::AbilityEntitySpawned(view) => Some(("born", view.entity)),
            WorldEvent::AbilityEntityGone { entity, .. } => Some(("gone", *entity)),
            WorldEvent::MobHit { mob, .. } => Some(("hit", *mob)),
            WorldEvent::EffectAdded {
                holder,
                map: EffectMap::F0,
                prefab,
                ..
            } if *prefab == prefab_key(CHILL) => Some(("snared", *holder)),
            _ => None,
        })
        .collect();
    assert_eq!(story, chain);
    // The ally within 3.2 of it is named by no event.
    let now = rig.at(800);
    let beside = rig.registry.ally_of(SessionId(1), now).unwrap().position;
    assert!(distance(beside, explosion.position) < 3.2, "{beside:?}");
    let named = format!("{ally:?}");
    assert!(
        !told
            .iter()
            .any(|out| format!("{:?}", out.event).contains(&named)),
        "{told:?}"
    );
}

/// An impact rests 0.001 short of the wall's face (FACT `FUN_140784670`), and a spawner's turn
/// stands the spear up.
#[test]
fn an_impact_rests_off_the_face_and_a_spawners_turn_stands_the_spear_up() {
    let mut shot = bullet(0.25, "");
    shot.spawner = Some(Box::new(Spawner {
        prefab: prefab_key(IMPACT),
        ..Spawner::default()
    }));
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![shot, impact(1.0, None)]);
    let alice = rig.join(1);
    rig.wall(&[[5, 33, 0]]);
    let mut told = rig.fire(alice, [0.5, 33.5, 0.5], [1.0, 0.0, 0.0], 1, 0);
    for ms in (40..=320).step_by(40) {
        told.extend(rig.tick(ms));
    }
    let [view] = born(&told)[..] else {
        panic!("{told:?}");
    };
    let [x, y, z] = view.position;
    assert!((x - (5.0 - REST_OFFSET)).abs() < 1e-5 && near(y, 33.5) && near(z, 0.5));
    // The turned Ice Crash.
    let mut turned = crash();
    let turn = [90.0, 0.0, 0.0];
    turned.spawner.as_mut().unwrap().turn = turn;
    let mut falling = icicle();
    falling.spawner = Some(Box::new(Spawner {
        prefab: prefab_key(BLAST),
        turn,
        ..Spawner::default()
    }));
    let mut rig = Rig::new(vec![turned], vec![falling, blast(BLAST, 1.0, 1)]);
    rig.join(1);
    let facing = Rotation::new(30_f32.to_radians(), 0.0);
    rig.registry
        .move_player(
            SessionId(1),
            Position::new(0.5, GROUND, 0.5),
            facing,
            [0.0; 3],
        )
        .unwrap();
    let aim = Aim {
        direction: [1.0, 0.0, 0.0],
        target: [3.5, GROUND, 0.5],
    };
    let mut told = ice_crash(&mut rig, 0, Some(aim));
    for ms in (40..=800).step_by(40) {
        told.extend(rig.tick(ms));
    }
    let [icicle, blasted] = born(&told)[..] else {
        panic!("{told:?}");
    };
    assert_eq!(blasted.prefab, prefab_key(BLAST));
    assert!(
        near(blasted.position[1], GROUND + REST_OFFSET),
        "{blasted:?}"
    );
    for view in [icicle, blasted] {
        let up = rotate(view.rotation().unwrap(), [0.0, 0.0, -6.0]);
        assert!(
            near(up[0], 0.0) && near(up[1], 6.0) && near(up[2], 0.0),
            "{up:?} {view:?}"
        );
    }
}

/// EV33: an impact of a projectile of 0xAE f24 is born turned whole so that its +z faces the
/// contact's normal, its spawner's turn given up; one of f15 takes the projectile's own facing;
/// one of neither keeps the facing and the turn (FACT `FUN_140784670`).
#[test]
fn an_f24_impact_is_born_facing_the_hit() {
    let turn = [90.0, 0.0, 0.0];
    let shot = |flags: (bool, bool)| {
        let mut shot = bullet(0.25, "");
        shot.spawner = Some(Box::new(Spawner {
            prefab: prefab_key(IMPACT),
            turn,
            ..Spawner::default()
        }));
        if let Some(projectile) = shot.projectile.as_mut() {
            (
                projectile.impact_copies_facing,
                projectile.impact_faces_normal,
            ) = flags;
        }
        shot
    };
    // Each born of a shot along +x into the wall's face at x 5, whose normal is −x.
    let impact_of = |flags| {
        let mut rig = Rig::new(
            vec![shooter(30.0, 1.0)],
            vec![shot(flags), impact(1.0, None)],
        );
        let alice = rig.join(1);
        rig.wall(&[[5, 33, 0]]);
        let mut told = rig.fire(alice, [0.5, 33.5, 0.5], [1.0, 0.0, 0.0], 1, 0);
        for ms in (40..=320).step_by(40) {
            told.extend(rig.tick(ms));
        }
        let [view] = born(&told)[..] else {
            panic!("{told:?}");
        };
        view.clone()
    };
    let ahead = |view: &AbilityEntityView| rotate(view.rotation().unwrap(), [0.0, 0.0, 1.0]);
    let faced = impact_of((false, true));
    let normal = ahead(&faced);
    assert!(
        near(normal[0], -1.0) && near(normal[1], 0.0) && near(normal[2], 0.0),
        "{faced:?}"
    );
    // f15 wins over f24, and neither gives up the spawner's turn.
    let copied = impact_of((true, true));
    assert_eq!(copied.rotation(), spawn_rotation(copied.yaw, [0.0; 3]));
    let kept = impact_of((false, false));
    assert_eq!(kept.whole, None);
    assert_eq!(kept.rotation(), spawn_rotation(kept.yaw, turn));
}

// explosions

/// Whether `events` tell session 1 of a player hurt.
fn players_hurt(events: &[Outgoing]) -> Vec<EntityId> {
    hurts(&to(events, 1))
        .into_iter()
        .map(|(victim, _)| victim)
        .collect()
}

#[test]
fn an_explosion_hits_the_3_of_4_mobs_within_3_2_from_the_tick_after_its_birth_and_is_gone_a_tick_later()
 {
    let mut rig = Rig::new(vec![], vec![blast(BLAST, 3.2, 100)]);
    let alice = rig.join(1);
    rig.join(2);
    let mobs = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1000.0), 4);
    rig.place(2, 2.5, 0.5);
    // 2.0, 2.83, 2.83 and 4.12 blocks from the mobs; its caster and bob, on its side outside PvP,
    // stand 1 away. Born at a tick's instant, as what the tick's effects spawn is, it waits for
    // the next tick.
    let birth = rig.spawn(EntitySpawn::new(BLAST, [1.5, GROUND, 0.5], alice), 40);
    let blast = born(&birth)[0].entity;
    assert!(mobs_hit(&birth).is_empty());
    assert!(mobs_hit(&rig.tick(40)).is_empty());
    let first = rig.tick(80);
    let mut hit = mobs_hit(&first);
    hit.sort();
    assert_eq!(hit, mobs[..3]);
    assert!(players_hurt(&first).is_empty());
    assert!(gone(&first).is_empty());
    let second = rig.tick(120);
    assert!(mobs_hit(&second).is_empty());
    assert_eq!(gone(&second), [(blast, [1.5, GROUND, 0.5])]);
}

#[test]
fn an_explosion_hits_at_most_f5_targets_the_nearest_first() {
    let mut rig = Rig::new(vec![], vec![blast(SMALL_BLAST, 3.2, 2)]);
    let alice = rig.join(1);
    let mobs = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1000.0), 5);
    // 2, 2.83, 2.83, 1 and 1 blocks away: the last two spawned.
    rig.spawn(EntitySpawn::new(SMALL_BLAST, [5.5, GROUND, 0.5], alice), 0);
    assert_eq!(mobs_hit(&rig.tick(40)), [mobs[3], mobs[4]]);
}

#[test]
fn an_explosions_effect_lands_on_each_mob_it_hits_in_map_f0_with_no_source() {
    let mut rig = Rig::new(
        vec![],
        vec![blast_with(BLAST, 3.2, 100, CHILL), bare(CHILL, 2.0)],
    );
    let alice = rig.join(1);
    let mobs = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1000.0), 4);
    // The 3 mobs within reach, the nearest first (the explosions test above).
    rig.spawn(EntitySpawn::new(BLAST, [1.5, GROUND, 0.5], alice), 0);
    let hit = rig.tick(40);
    let told = to(&hit, 1);
    assert_eq!(mobs_hit(&hit), mobs[..3]);
    // Each hit's effect follows it, cast by the explosion's caster, with no source (OBSERVED: the
    // 21 adds of icicledrop_effect_snare had none).
    for &mob in &mobs[..3] {
        let at = told
            .iter()
            .position(|event| matches!(event, WorldEvent::MobHit { mob: hit, .. } if *hit == mob))
            .unwrap();
        assert!(
            matches!(
                told[at + 1],
                WorldEvent::EffectAdded { holder, map: EffectMap::F0, source: None, caster, from, prefab, .. }
                    if *holder == mob && *caster == alice && *from == alice && *prefab == prefab_key(CHILL)
            ),
            "{:?}",
            told[at + 1]
        );
        let held: Vec<_> = rig.view().effects().on(mob).collect();
        assert_eq!(held.len(), 1);
        assert_eq!((held[0].map, held[0].source), (EffectMap::F0, None));
    }
    assert!(rig.view().effects().on(mobs[3]).next().is_none());
}

/// An explosion that hits 3 mobs puts its f20 on its caster once, not once for each (ours).
#[test]
fn an_explosions_f20_goes_on_its_caster_once_however_many_it_hits() {
    let mut boom = blast(BLAST, 3.2, 100);
    if let Some(explosion) = boom.explosion.as_mut() {
        explosion.hit.second_effect = prefab_key(CHILL);
    }
    let mut rig = Rig::new(vec![], vec![boom, bare(CHILL, 2.0)]);
    let alice = rig.join(1);
    let mobs = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1000.0), 4);
    rig.spawn(EntitySpawn::new(BLAST, [1.5, GROUND, 0.5], alice), 0);
    let hit = rig.tick(40);
    assert_eq!(mobs_hit(&hit), mobs[..3]);
    let on_alice = to(&hit, 1).into_iter().filter(|event| {
        matches!(event, WorldEvent::EffectAdded { holder, .. }
            | WorldEvent::EffectRefreshed { holder, .. } if *holder == alice)
    });
    assert_eq!(on_alice.count(), 1);
}

// spawns and birth effects

#[test]
fn an_entitys_birth_effects_are_held_while_it_lives_and_dropped_silently_at_its_removal() {
    let at_spawn = AtSpawn {
        inline: vec![
            InlineEffect {
                class: "spawneffectseffect".to_owned(),
                effects: vec![prefab_key(MARK)],
                prefab: None,
            },
            InlineEffect {
                class: "testunknownclass".to_owned(),
                effects: vec![prefab_key(OTHER)],
                prefab: None,
            },
        ],
        // SHUNNED is immune to the entity's own prefab tag: CanApply refuses it.
        effects: vec![prefab_key(BLAST_SPAWNER), prefab_key(SHUNNED)],
    };
    let mut tagged = impact(0.2, Some(at_spawn));
    tagged.tags = vec![IMPACT_TAG.to_owned()];
    let mut rig = Rig::new(
        vec![],
        vec![
            tagged,
            bare(MARK, 5.0),
            bare(OTHER, 5.0),
            effect(SHUNNED, 0x1D2, 5.0, &[IMPACT_TAG], EffectDetail::Bare),
            spawner(BLAST_SPAWNER, BLAST, &[]),
            blast(BLAST, 3.2, 100),
        ],
    );
    let alice = rig.join(1);
    let place = [0.5, GROUND, 3.5];
    let birth = rig.spawn(EntitySpawn::new(IMPACT, place, alice), 0);
    // Its birth, its held effect in it and no add of its own, then the explosion it spawned.
    assert!(
        !to(&birth, 1)
            .iter()
            .any(|event| matches!(event, WorldEvent::EffectAdded { .. }))
    );
    let [entity, explosion] = born(&birth)[..] else {
        panic!("{birth:?}");
    };
    let id = entity.entity;
    let source = i64::try_from(id.0 + 1).ok();
    assert!(matches!(
        &entity.effects[..],
        [BirthEffect { prefab, caster, from, source: s, transient: true, team: PLAYER_TEAM, component: 0x1D2, .. }]
            if *prefab == prefab_key(MARK) && *caster == alice && *from == id && *s == source
    ));
    // Its id + 1 names nothing: neither its effect nor the explosion it spawned.
    assert!(entity.effects[0].effect.0 > id.0 + 1 && explosion.entity.0 > id.0 + 1);
    assert_eq!(
        (
            explosion.prefab.as_str(),
            explosion.parent,
            explosion.caster,
            explosion.position
        ),
        (prefab_key(BLAST).as_str(), Some(id), alice, place)
    );
    // Its prefab holds no 0x0E: it takes its spawner's one stat.
    assert_eq!(
        explosion.stats.as_ref().map(|stats| stats.listed.clone()),
        Some(vec![1])
    );
    let held: Vec<String> = rig
        .view()
        .effects()
        .on(id)
        .map(|effect| effect.prefab.clone())
        .collect();
    assert_eq!(held, [prefab_key(MARK)]);
    // An add on it after its birth, which no engine path makes, names it as the effect's f2.
    let later = rig.outside(0, |instance, now| {
        instance.apply_effect((id, alice, None), OTHER, Via::Applier, now)
    });
    assert!(matches!(
        to(&later, 1)[..],
        [WorldEvent::EffectAdded { holder, caster, from, .. }]
            if *holder == id && *caster == alice && *from == id
    ));
    // It goes at the first tick past 0.2 s, telling no removal of its effects.
    for ms in [40, 80, 120, 160, 200] {
        let events = rig.tick(ms);
        assert!(!gone(&events).iter().any(|(gone, _)| *gone == id), "{ms}");
    }
    let removal = rig.tick(240);
    assert_eq!(gone(&removal), [(id, place)]);
    assert!(
        !to(&removal, 1)
            .iter()
            .any(|event| matches!(event, WorldEvent::EffectRemoved { .. }))
    );
    assert_eq!(rig.view().effects().on(id).count(), 0);
    assert!(
        rig.outside(240, |instance, now| {
            instance.apply_effect((id, alice, None), OTHER, Via::Applier, now)
        })
        .is_empty()
    );
}

#[test]
fn a_holder_tagged_pinata_abuse_prevention_gets_no_explosion_spawner() {
    let mut rig = Rig::new(
        vec![],
        vec![
            spawner(BLAST_SPAWNER, BLAST, &["pinata_abuse_prevention"]),
            blast(BLAST, 3.2, 100),
        ],
    );
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let tagged = Prefab {
        tags: vec!["pinata_abuse_prevention".into()],
        ..Prefab::default()
    };
    let seed = MobSeed {
        prefab: Some(Arc::new(tagged)),
        ..MobSeed::new("testpinata", Data::builtin(), 1000.0)
    };
    let pinata = rig.mobs(1, seed, 1)[0];
    let now = rig.at(0);
    let refused = rig
        .instance()
        .sim
        .apply((pinata, alice, None), BLAST_SPAWNER, Via::Hit, now);
    assert_eq!(
        refused.outcome(),
        Some(&Outcome::Refused(Refusal::Immune(
            "pinata_abuse_prevention".into()
        )))
    );
    assert!(refused.spawns.is_empty());
    assert!(born(&refused.events).is_empty());
    // Any other mob gets the explosion, at itself, named its parent.
    let spawned = rig.outside(0, |instance, now| {
        instance.apply_effect((mob, alice, None), BLAST_SPAWNER, Via::Hit, now)
    });
    assert!(matches!(
        born(&spawned)[..],
        [AbilityEntityView { parent: Some(parent), caster, position, .. }]
            if *parent == mob && *caster == alice && *position == [3.5, GROUND, 0.5]
    ));
    // So it does when the apply's spawns are run apart from it.
    let asked = rig
        .instance()
        .sim
        .apply((mob, alice, None), BLAST_SPAWNER, Via::Hit, now);
    let spawned = rig.outside(0, |instance, now| instance.run_spawns(asked.spawns, now));
    assert!(matches!(
        born(&spawned)[..],
        [AbilityEntityView { parent: Some(parent), .. }] if *parent == mob
    ));
}

#[test]
fn an_entity_that_never_goes_goes_with_its_mob_caster_and_stays_with_a_player() {
    let mut rig = Rig::new(
        vec![shooter(30.0, 1.0)],
        vec![bullet(0.25, ""), ward(), impact(9.0, None)],
    );
    let alice = rig.join(1);
    let mob = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 50.0), 1)[0];
    let place = [0.5, GROUND, 3.5];
    let spawn = |prefab: &str, caster: EntityId| EntitySpawn::new(prefab, place, caster);
    let mobs = born(&rig.spawn(spawn(WARD, mob), 0))[0].entity;
    let timed = born(&rig.spawn(spawn(IMPACT, mob), 0))[0].entity;
    let players = born(&rig.spawn(spawn(WARD, alice), 0))[0].entity;
    // The mob dies of a bullet at the tick at 40 ms and goes 80 ms later. A second bullet on the
    // same line crosses it at 80 ms, dead and not yet gone, and flies on through it.
    let (from, toward) = ([0.5, 33.2, 0.5], [1.0, 0.0, 0.0]);
    fired(&rig.fire(alice, from, toward, 1, 0));
    let (mut removed, mut went, mut second) = (None, Vec::new(), None);
    for ms in (1..=8).map(|k| 40 * k) {
        let events = rig.tick(ms);
        let left: Vec<EntityId> = gone(&events)
            .into_iter()
            .map(|(entity, _)| entity)
            .collect();
        let mob_gone = to(&events, 1)
            .iter()
            .any(|event| matches!(event, WorldEvent::MobRemoved { mob: gone, .. } if *gone == mob));
        // The one that would never go goes at the tick of its caster's removal, and only then.
        assert_eq!(left.contains(&mobs), mob_gone, "{ms}: {events:?}");
        if mob_gone {
            removed = Some(ms);
        }
        if ms > 40 {
            assert!(!mobs_hit(&events).contains(&mob), "{ms}: {events:?}");
        }
        went.extend(left);
        if ms == 40 {
            second = Some(fired(&rig.fire(alice, from, toward, 2, ms)));
        }
    }
    assert!(
        removed.is_some_and(|ms| ms > 80),
        "the mob stayed or went before the second bullet: {removed:?}"
    );
    assert!(!went.contains(&second.unwrap()), "{went:?}");
    // What runs out its time stays until then; what a player cast stays with the player.
    assert!(
        !went.contains(&timed) && !went.contains(&players),
        "{went:?}"
    );
}

/// NW12 (critic W4): a minion's held 0x5C puts a stat buff on its owner; the owner dies, and in
/// that same tick the minion goes (its 0x210 check, `Sim::owner_fails`) before the effects' tick.
/// The buff's end on the dead owner is told, so her client drops its stats.
#[test]
fn a_childs_end_on_an_owner_killed_in_the_same_tick_is_told() {
    let path = |name: &str| prefab_key(&format!("abilities/test/w4_{name}"));
    let keeps = EffectDetail::Apply(ApplyEffects {
        effects: vec![path("buff")],
        held: true,
        ends_children: true,
        to_owner: true,
        ..ApplyEffects::default()
    });
    let buff = EffectDetail::Stats(StatEffect {
        modifiers: vec![modifier(12, 1, 1.0, "w4buff")],
        holder_is_source: false,
    });
    let pet = Prefab {
        path: path("pet"),
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: vec![path("keeps")],
        }),
        ..chicken()
    };
    let prefabs = vec![
        effect(&path("keeps"), 0x5C, -1.0, &[], keeps),
        effect(&path("buff"), 0x110, -1.0, &[], buff),
        pet,
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    let born = rig.spawn(EntitySpawn::new(&path("pet"), [4.5, GROUND, 4.5], alice), 0);
    let pet = sown(&born)[0].entity;
    // Her stat changes told, by effect.
    let changed = |events: &[Outgoing]| -> Vec<EntityId> {
        let changes = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::EffectStatsChanged { player, effect, .. } if *player == alice => {
                Some(*effect)
            }
            _ => None,
        });
        changes.collect()
    };
    let [buff] = changed(&born)[..] else {
        panic!("{born:?}");
    };
    // Two spikes past the hit window: the first saved, the second her death; in that instant the
    // pet goes, as its owner check takes it at the tick's flights.
    rig.outside(300, |instance, now| instance.sim.spiked(alice, 100.0, now));
    let mut ended = rig.outside(700, |instance, now| {
        let mut events = instance.sim.spiked(alice, 100.0, now);
        assert!(instance.sim.ents.dead(alice));
        events.extend(instance.sim.despawn(pet));
        events
    });
    ended.extend(rig.tick(720));
    assert_eq!(changed(&ended), [buff], "{ended:?}");
}

/// NW14: a minion with a lifetime that a mob cast goes at the tick after its mob's removal, so it
/// never turns on the mobs; a player's of the same prefab lives on.
#[test]
fn a_mobs_lifetime_minion_goes_with_its_mob() {
    const PET: &str = "abilities/test/lifetime_pet";
    let pet = Prefab {
        path: prefab_key(PET),
        lifetime: Some(20.0),
        ..chicken()
    };
    let mut rig = Rig::new(vec![], vec![pet]);
    let alice = rig.join(1);
    let mob = rig.mobs(1, standing_mob(), 1)[0];
    let at = [4.5, GROUND, 4.5];
    let raised = |rig: &mut Rig, caster| {
        let events = rig.spawn(EntitySpawn::new(PET, at, caster), 0);
        sown(&events).first().map(|view| view.entity).unwrap()
    };
    let (mobs, hers) = (raised(&mut rig, mob), raised(&mut rig, alice));
    let mut went = Vec::new();
    for ms in [40, 80] {
        went.extend(gone(&rig.tick(ms)).into_iter().map(|(entity, _)| entity));
    }
    assert!(went.is_empty(), "both live while the mob does: {went:?}");
    rig.outside(100, |instance, now| instance.sim.remove_mob(mob, now));
    for ms in [120, 160] {
        went.extend(gone(&rig.tick(ms)).into_iter().map(|(entity, _)| entity));
    }
    assert_eq!(
        went,
        [mobs],
        "the mob's goes at the next tick, hers ({hers}) stays"
    );
}

#[test]
fn a_mobs_bullet_passes_mobs_and_allies_and_hits_the_first_player_in_its_way() {
    use crate::mobs::{MobAttack, firefly_attack, firefly_bullet};

    let mut rig = Rig::new(vec![], vec![firefly_bullet()]);
    rig.join(1);
    let bob = rig.join(2);
    // On one line at z 0.5: the shooter at x 9.5, a live mob at 5.5, Bob at 2.5 with his ally
    // beside him at 3.5, and Alice at the spawn's 0.5. PvP is off.
    let shooting = testmob().with_attack(MobAttack::Ranged(firefly_attack()));
    let shooter = rig.mob_at(shooting.clone(), 9.5, 0.5);
    let mob = rig.mob_at(testmob(), 5.5, 0.5);
    rig.place(2, 2.5, 0.5);
    let npc = Some("collections/pet/test_npc".to_owned());
    let (ally, _) = rig.registry.set_ally(SessionId(2), npc, rig.t0).unwrap();
    let ally = ally.unwrap();
    let beside = rig.registry.ally_of(SessionId(2), rig.t0).unwrap().position;
    assert!(near(beside[0], 3.5) && near(beside[2], 0.5), "{beside:?}");
    // It shoots along −x at the players' middle and is taken away at once; its bullet flies on.
    let (middle, speed) = (GROUND + 0.55, firefly_attack().speed);
    let mut told = rig.outside(0, |instance, now| {
        let (sim, blocks) = instance.sim_and_blocks();
        let way = (shooter, [9.5, middle, 0.5], [-speed, 0.0, 0.0]);
        let shot = sim.mob_shot(&blocks, way, now);
        assert!(sim.remove_mob(shooter, now).is_some());
        shot
    });
    let bullet = fired(&told);
    for ms in (1..=5).map(|k| 40 * k) {
        told.extend(rig.tick(ms));
    }
    // It passes the mob and the ally and hurts Bob alone, as its shooter would have.
    let hurt: Vec<(EntityId, EntityId, HitKind)> = to(&told, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::PlayerHurt {
                victim,
                attacker,
                kind,
                ..
            } => Some((*victim, *attacker, *kind)),
            _ => None,
        })
        .collect();
    assert_eq!(hurt, [(bob, shooter, HitKind::Mob)]);
    assert!(!mobs_hit(&told).contains(&mob), "{told:?}");
    let named = format!("EntityId({})", ally.0);
    let names = |out: &Outgoing| format!("{:?}", out.event).contains(&named);
    assert!(!told.iter().any(names), "{told:?}");
    // It goes on Bob's body, 0.001 off its surface.
    let [(entity, rest)] = gone(&told)[..] else {
        panic!("{told:?}");
    };
    assert_eq!(entity, bullet);
    let gap = Capsule::PLAYER.gap([2.5, GROUND, 0.5], rest);
    assert!(gap.abs() <= REST_OFFSET + 1e-3, "{gap}");
    // `!despawn` takes a second shooter's bullet in flight with it, and it hurts no one.
    let shooter = rig.mob_at(shooting, 9.5, 0.5);
    rig.place(2, 2.5, 0.5);
    let bullet = fired(&rig.outside(200, |instance, now| {
        let (sim, blocks) = instance.sim_and_blocks();
        let way = (shooter, [9.5, middle, 0.5], [-speed, 0.0, 0.0]);
        sim.mob_shot(&blocks, way, now)
    }));
    let now = rig.at(200);
    let removed = rig.registry.despawn_mobs(SessionId(1), now).unwrap().events;
    assert_eq!(gone(&removed).first().map(|went| went.0), Some(bullet));
    let after: Vec<Outgoing> = (6..=10).flat_map(|k| rig.tick(40 * k)).collect();
    let hurt = |out: &Outgoing| matches!(out.event, WorldEvent::PlayerHurt { .. });
    assert!(!after.iter().any(hurt), "{after:?}");
}

#[test]
fn mobs_take_no_room_from_the_entity_cap() {
    let mut rig = Rig::new(vec![], vec![ward()]);
    let alice = rig.join(1);
    // Mobs born of a prefab, as every kind's are.
    let seed = MobSeed {
        prefab: Some(Arc::default()),
        ..testmob()
    };
    let mobs = rig.mobs(1, seed, 3);
    // The cap's worth of entities is each born and told beside them, and the next one is not.
    let place = [0.5, GROUND, 3.5];
    let told: Vec<usize> = (0..=MAX_ENTITIES)
        .map(|_| born(&rig.spawn(EntitySpawn::new(WARD, place, alice), 0)).len())
        .collect();
    assert_eq!(told, [vec![1; MAX_ENTITIES], vec![0]].concat());
    // Taken away, each mob is told gone.
    let removed = rig.registry.despawn_mobs(SessionId(1), rig.at(40)).unwrap();
    let gone: Vec<EntityId> = to(&removed.events, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::MobRemoved { mob, .. } => Some(*mob),
            _ => None,
        })
        .collect();
    assert_eq!(gone, mobs);
}

// the finder

#[test]
fn the_finder_cuts_to_5_at_random_and_takes_hostile_entities_only_or_friendly_ones_for_a_friendly_filter()
 {
    let mut rig = Rig::new(vec![], vec![]);
    let (alice, bob) = (rig.join(1), rig.join(2));
    let seed = MobSeed::new("testmob", Data::builtin(), 1000.0);
    let mut near_mobs = rig.mobs(1, seed.clone(), 5);
    near_mobs.extend(rig.mobs(1, seed.clone(), 5));
    // One mob beyond the finder's radius, and bob beside alice.
    rig.place(2, 40.5, 0.5);
    let far = rig.mobs(2, seed, 1)[0];
    rig.place(2, 2.5, 0.5);
    let hostile = finder_of(5, 6.0, &[HOSTILE, HURTABLE], RANDOM);
    let first = rig.find(alice, &hostile, 0);
    assert_eq!(first.len(), 5);
    let mut distinct = first.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), 5);
    assert!(first.iter().all(|found| near_mobs.contains(found)));
    assert!(!first.contains(&far) && !first.contains(&bob) && !first.contains(&alice));
    // At random: the next pick differs.
    assert_ne!(first, rig.find(alice, &hostile, 0));
    // All, in the source's order, for a count below 0.
    let all = finder_of(-1, 6.0, &[HOSTILE, HURTABLE], NONE);
    assert_eq!(rig.find(alice, &all, 0), near_mobs);
    // Hurtable alone outside PvP: the mobs, never the caster's side.
    let hurtable = finder_of(-1, 6.0, &[HURTABLE], NONE);
    assert_eq!(rig.find(alice, &hurtable, 0), near_mobs);
    // A mob caster's: the players, never another mob.
    assert_eq!(rig.find(near_mobs[0], &hurtable, 0), [alice, bob]);
    // A friendly filter takes the caster's side, the caster not among them.
    let friendly = finder_of(-4, 8.0, &[FRIENDLY], NONE);
    assert_eq!(rig.find(alice, &friendly, 0), [bob]);
    // A class the engine does not run passes none.
    let unknown = finder_of(-1, 8.0, &["testunknownclass"], NONE);
    assert!(rig.find(alice, &unknown, 0).is_empty());
}

const BIG_CHILL: &str = "abilities/test/big_chill";
const FROST_SPAWNER: &str = "abilities/test/frost_spawner";
const FROST: &str = "abilities/test/frost";
const FREEZE: &str = "abilities/test/freeze";

/// [`BIG_CHILL`]: a self-cast with f20 whose finder takes 5 hostile entities within 6 at random,
/// its f2 a 0x5C that applies [`FROST`], a damage over time whose start hit puts [`FREEZE`] on.
fn big_chill_rig() -> Rig {
    let mut chill = item_burst(FROST_SPAWNER);
    if let UseKind::SelfCast(cast) = &mut chill.kind {
        cast.field_20 = true;
    }
    let chill = AbilityUse {
        path: prefab_key(BIG_CHILL),
        components: vec![SELF_CAST_USE, FINDER_COMPONENT],
        finder: Some(finder_of(5, 6.0, &[HOSTILE, HURTABLE], RANDOM)),
        ..chill
    };
    let list = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(FROST)],
        ..ApplyEffects::default()
    });
    let frost = EffectDetail::Damage(Box::new(DamageOverTime {
        start: hit(10, FREEZE),
        interval: 0.5,
        ..over_time()
    }));
    let prefabs = vec![
        effect(FROST_SPAWNER, 0x5C, 0.0, &[], list),
        effect(FROST, 0x138, 3.5, &[], frost),
        bare(FREEZE, 3.5),
    ];
    Rig::new(vec![chill], prefabs)
}

#[test]
fn the_big_chill_takes_five_of_seven_foes_in_reach_and_never_an_ally() {
    let mut rig = big_chill_rig();
    let alice = rig.join(1);
    rig.join(2);
    let mut near = rig.mobs(1, testmob(), 5);
    near.push(rig.mob_at(testmob(), 1.5, 4.5));
    near.push(rig.mob_at(testmob(), 1.5, -3.5));
    let far = rig.mob_at(testmob(), 7.5, 0.5);
    let npc = Some("collections/pet/test_npc".to_owned());
    let (ally, _) = rig.registry.set_ally(SessionId(1), npc, rig.t0).unwrap();
    let ally = ally.unwrap();
    let beside = rig.registry.ally_of(SessionId(1), rig.t0).unwrap().position;
    assert!(distance(beside, [0.5, GROUND, 0.5]) < 6.0, "{beside:?}");
    let begin = begin(77, 1, BIG_CHILL);
    let told = rig.input(1, 0, begin);
    // Each target in the finder's order: the damage over time in map f1 as an applier's, its
    // caster the player and its source −1, then its start hit, then the effect that hit puts in
    // map f0.
    let mut targets = Vec::new();
    let story: Vec<(&str, EntityId)> = to(&told, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::EffectAdded {
                holder,
                map,
                prefab,
                source,
                caster,
                transient,
                ..
            } if *prefab == prefab_key(FROST) => {
                assert_eq!((*map, *source, *caster), (EffectMap::F1, Some(-1), alice));
                assert!(*transient);
                targets.push(*holder);
                Some(("frost", *holder))
            }
            WorldEvent::MobHit { mob, attacker, .. } if *attacker == alice => Some(("hit", *mob)),
            WorldEvent::EffectAdded {
                holder,
                map: EffectMap::F0,
                prefab,
                ..
            } if *prefab == prefab_key(FREEZE) => Some(("freeze", *holder)),
            _ => None,
        })
        .collect();
    let chain: Vec<(&str, EntityId)> = targets
        .iter()
        .flat_map(|&target| [("frost", target), ("hit", target), ("freeze", target)])
        .collect();
    assert_eq!(story, chain);
    // 5 of the 7 within 6, never the mob at 7 nor the ally beside the caster.
    let mut distinct = targets.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), 5, "{targets:?}");
    assert!(targets.iter().all(|target| near.contains(target)));
    assert!(!targets.contains(&far));
    let named = format!("{ally:?}");
    assert!(
        !told
            .iter()
            .any(|out| format!("{:?}", out.event).contains(&named)),
        "{told:?}"
    );
    // The dice could leave a listed ally or far mob out: the finder's own candidates never
    // hold them, under the hostile filter or the friendly one.
    let all = finder_of(-1, 6.0, &[HOSTILE, HURTABLE], NONE);
    let candidates = rig.find(alice, &all, 0);
    assert!(!candidates.contains(&ally) && !candidates.contains(&far));
    let friendly = finder_of(-1, 6.0, &[FRIENDLY], NONE);
    assert!(!rig.find(alice, &friendly, 0).contains(&ally));
}

// the interactions' hand-off and the target's side (instance/hits.rs)

const SHIELD: &str = "abilities/test/shield";
const BURN: &str = "abilities/test/burn";
const TYPED_BLAST: &str = "abilities/test/typed_blast";

/// The made-up players' damage stats in the type-4 test.
const PHYSICAL: f32 = 100.0;
const SPELL: f32 = 200.0;

/// A hit of the damage type 4 alone, 1.0 × the stat of the attacker's class's type, no flat
/// part, its effect `on_hit` (none for "").
fn typed(on_hit: &str) -> DamageParameters {
    DamageParameters {
        hit: DamageInfo {
            damage_type: 4,
            factor: 1.0,
            ..DamageInfo::DEFAULT
        },
        ..hit(0, on_hit)
    }
}

/// [`SHIELD`]: a shield (0x106) of 5 s that takes every hit to nothing once, then goes.
fn shield() -> Prefab {
    effect(
        SHIELD,
        0x106,
        5.0,
        &[],
        EffectDetail::Shield {
            stats: StatEffect {
                modifiers: Vec::new(),
                holder_is_source: false,
            },
            shield: Shield {
                uses: 1,
                threshold: 0.0,
                field_6: String::new(),
                field_7: -1.0,
                consumed: true,
                field_11: false,
                clamp_min: 0.0,
                clamp_max: 0.0,
                min_distance: 0,
                max_distance: 0,
            },
        },
    )
}

/// [`BURN`]: a damage over time (0x138) of 1 s, its start and end hits of nothing, a tick of
/// `tick` every `interval` seconds.
fn burn(interval: f64, tick: DamageParameters) -> Prefab {
    effect(
        BURN,
        0x138,
        1.0,
        &[],
        EffectDetail::Damage(Box::new(DamageOverTime {
            tick,
            interval,
            ..over_time()
        })),
    )
}

/// The events of the kind `matches` takes among `events` to `session`.
fn told_of(
    events: &[Outgoing],
    session: u64,
    matches: impl Fn(&WorldEvent) -> bool,
) -> Vec<&WorldEvent> {
    to(events, session)
        .into_iter()
        .filter(|event| matches(event))
        .collect()
}

#[test]
fn a_shot_through_the_registry_fires_its_running_shooters_bullet_which_hits_its_mob_as_every_hit_lands()
 {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let begin = begin(77, 1, SHOOTER);
    assert!(rig.input(1, 0, begin).is_empty(), "no other player");
    let shot = AbilityInput::Shot {
        counter: 1,
        origin: [0.5, 33.2, 0.5],
        direction: [1.0, 0.0, 0.0],
    };
    let fire = rig.input(1, 10, shot);
    // The shot the interaction let through is handed off at once: the bullet, with the draw its
    // Shot took.
    let draw = Prediction::new(alice.0).next_u64();
    assert!(matches!(
        to(&fire, 1)[..],
        [WorldEvent::BulletFired { owner, draw: d, .. }] if *owner == alice && *d == draw
    ));
    // It meets the mob in the steps the tick at 40 ms sweeps, through the target's side every hit
    // takes: the direct form, the shot's kind.
    let hit = rig.tick(40);
    assert!(matches!(
        told_of(&hit, 1, |event| matches!(event, WorldEvent::MobHit { .. }))[..],
        [WorldEvent::MobHit { mob: m, attacker, kind: HitKind::Shot, form: HitForm::Direct, amount, .. }]
            if *m == mob && *attacker == alice && *amount == 100.0
    ));
}

#[test]
fn a_bullets_type_4_hit_takes_its_shooters_classs_type() {
    for (preferred, taken) in [(1, SPELL), (0, PHYSICAL)] {
        let mut rig = Rig::preferring(
            vec![shooter(30.0, 1.0)],
            vec![projectile(
                BULLET,
                0x40F,
                Some(MeleeShape::Sphere { radius: 0.25 }),
                typed(""),
                0.0,
            )],
            Some(preferred),
        );
        let alice = rig.join_seeded(1, |mut seed| {
            seed.base_stats[PHYSICAL_DAMAGE] = PHYSICAL;
            seed.base_stats[SPELL_DAMAGE] = SPELL;
            seed
        });
        let mob = rig.mob(1);
        fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
        // Type 4 resolved before the hit asks whether it deals any damage: all of it is the
        // class's stat.
        let hit = rig.tick(40);
        let taken = f64::from(taken);
        assert_eq!(hits(&to(&hit, 1)), [(mob, taken)], "{preferred}: {hit:?}");
    }
}

/// An explosion of a sphere of 3.2 with the hit `hit`, all targets.
fn explosion(path: &str, hit: DamageParameters) -> Prefab {
    Prefab {
        path: prefab_key(path),
        components: vec![0x2E, 0xB2],
        explosion: Some(Box::new(Explosion {
            hit,
            shape: Some(MeleeShape::Sphere { radius: 3.2 }),
            offset: [0.0; 3],
            max_targets: 100,
            removes: true,
        })),
        ..Prefab::default()
    }
}

#[test]
fn a_classless_casters_type_4_explosion_lands_nothing_applies_no_effect_and_spawns_nothing() {
    let mut rig = Rig::preferring(
        vec![],
        vec![
            explosion(TYPED_BLAST, typed(BLAST_SPAWNER)),
            explosion(BLAST, hit(50, BLAST_SPAWNER)),
            spawner(BLAST_SPAWNER, SMALL_BLAST, &[]),
            blast(SMALL_BLAST, 1.0, 1),
        ],
        Some(1),
    );
    let alice = rig.join(1);
    let mob = rig.mob(1);
    // A mob's explosion of type 4 where alice stands: no class, so nothing at all.
    rig.spawn(EntitySpawn::new(TYPED_BLAST, [0.5, GROUND, 0.5], mob), 0);
    let typed = rig.tick(40);
    assert!(players_hurt(&typed).is_empty(), "{typed:?}");
    assert!(
        told_of(&typed, 1, |event| matches!(
            event,
            WorldEvent::NothingDealt { .. }
        ))
        .is_empty()
    );
    assert!(born(&typed).is_empty());
    assert!(rig.view().effects().on(alice).next().is_none());
    // The same of type 0 hurts her, and its f16 spawns at her.
    rig.spawn(EntitySpawn::new(BLAST, [0.5, GROUND, 0.5], mob), 40);
    let plain = rig.tick(80);
    assert_eq!(players_hurt(&plain), [alice]);
    assert!(matches!(
        born(&plain)[..],
        [view] if view.prefab == prefab_key(SMALL_BLAST) && view.parent == Some(alice)
    ));
}

#[test]
fn a_damage_over_times_tick_at_the_tick_makes_the_spawn_its_hits_effect_asks_for() {
    let mut rig = Rig::new(
        vec![],
        vec![
            burn(0.05, hit(10, BLAST_SPAWNER)),
            spawner(BLAST_SPAWNER, SMALL_BLAST, &[]),
            blast(SMALL_BLAST, 1.0, 1),
        ],
    );
    let alice = rig.join(1);
    let mob = rig.mob(1);
    // Its start hit deals nothing and has no effect: nothing spawns at the apply.
    let applied = rig.outside(0, |instance, now| {
        instance.apply_effect((mob, alice, None), BURN, Via::Applier, now)
    });
    assert!(born(&applied).is_empty());
    assert!(born(&rig.tick(40)).is_empty());
    // The tick at 80 lands the grid's point at 50: its hit, then its f16's spawn at the mob.
    let ticked = rig.tick(80);
    let told = to(&ticked, 1);
    let hit = told
        .iter()
        .position(|event| matches!(event, WorldEvent::MobHit { mob: m, .. } if *m == mob))
        .unwrap_or_else(|| panic!("{told:?}"));
    let spawned = told
        .iter()
        .position(|event| {
            matches!(event, WorldEvent::AbilityEntitySpawned(view)
                if view.prefab == prefab_key(SMALL_BLAST) && view.parent == Some(mob)
                    && view.caster == alice)
        })
        .unwrap_or_else(|| panic!("{told:?}"));
    assert!(hit < spawned);
    assert_eq!(born(&ticked).len(), 1);
}

#[test]
fn the_registrys_deaths_switch_decides_whether_a_bullet_kills_a_player_or_knocks_it_out() {
    for deaths in [true, false] {
        let mut rig = Rig::new(
            vec![shooter(30.0, 1.0)],
            vec![projectile(
                BULLET,
                0x40F,
                Some(MeleeShape::Sphere { radius: 0.25 }),
                hit(1_000_000_000, ""),
                0.0,
            )],
        );
        // Set on the instance the registry holds, as on each it opens.
        rig.registry.set_player_death(deaths);
        let (alice, bob) = (rig.join(1), rig.join(2));
        rig.pvp();
        rig.place(2, 3.5, 0.5);
        // The first bullet is saved; the second, past its hit window, falls under half, inside
        // 10 s.
        fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
        rig.tick(40);
        fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 2, 360));
        let hit = rig.tick(400);
        let told = to(&hit, 1);
        assert!(
            told.iter().any(|event| matches!(
                event,
                WorldEvent::PlayerHurt { victim, kind: HitKind::Shot, .. } if *victim == bob
            )),
            "{deaths}: {told:?}"
        );
        let died = told
            .iter()
            .any(|event| matches!(event, WorldEvent::PlayerDied { .. }));
        let knocked = told
            .iter()
            .any(|event| matches!(event, WorldEvent::Knockout { .. }));
        assert_eq!((died, knocked), (deaths, !deaths), "{deaths}");
    }
}

#[test]
fn an_effects_kill_and_a_bullets_kill_in_one_tick_restat_their_caster_once_after_both() {
    let mut rig = Rig::new(
        vec![shooter(30.0, 1.0)],
        vec![bullet(0.25, ""), burn(0.02, hit(100, ""))],
    );
    let class = rig.registry.content().classes.iter().next().unwrap().id;
    // Alice's class is 2 short of level 4, and each mob dies of one hit.
    let alice = rig.join_seeded(1, |seed| {
        seed.with_progress([(class, Progress::at(3, 118))].into_iter().collect())
    });
    rig.registry
        .switch_class(&mut rig.store, SessionId(1), class)
        .unwrap();
    let mobs = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 50.0), 2);
    // The burn's first point at 20 ms on the second mob, the bullet on the first's line.
    rig.outside(0, |instance, now| {
        instance.apply_effect((mobs[1], alice, None), BURN, Via::Applier, now)
    });
    fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
    let tick = rig.tick(40);
    let told = to(&tick, 1);
    let killed: Vec<EntityId> = told
        .iter()
        .filter_map(|event| match event {
            WorldEvent::MobHit {
                mob, died: true, ..
            } => Some(*mob),
            _ => None,
        })
        .collect();
    assert_eq!(
        killed,
        [mobs[1], mobs[0]],
        "the effect's first, then the bullet's"
    );
    let at = |wanted: &dyn Fn(&WorldEvent) -> bool| -> Vec<usize> {
        told.iter()
            .enumerate()
            .filter(|(_, event)| wanted(event))
            .map(|(at, _)| at)
            .collect()
    };
    let gained = at(
        &|event| matches!(event, WorldEvent::ExperienceGained { player, .. } if *player == alice),
    );
    assert_eq!(gained.len(), 2, "{told:?}");
    let restats =
        at(&|event| matches!(event, WorldEvent::StatsChanged { player, .. } if *player == alice));
    assert_eq!(restats.len(), 1, "{told:?}");
    assert!(restats[0] > gained[1]);
}

// tick order, shields and item casts

const DART: &str = "abilities/test/dart";
const DART_SPAWNER: &str = "abilities/test/dart_spawner";
const BURST: &str = "abilities/test/burst";
const BURST_ITEM: u64 = 9_011;

/// [`BURST`]: a self-cast of `spawner` with f20 false, which its item casts ([`crate::abilities`]),
/// costing nothing, with no cooldown.
fn item_burst(spawner: &str) -> AbilityUse {
    AbilityUse {
        path: prefab_key(BURST),
        components: vec![SELF_CAST_USE],
        kind: UseKind::SelfCast(SelfCast {
            state: "shield".into(),
            effects: vec![prefab_key(spawner)],
            cooldown: 0.0,
            cooldown_vfx: String::new(),
            cooldown_sound: String::new(),
            cost: 0,
            field_8: true,
            deferred: false,
            consumes: false,
            field_11: false,
            weapon_check: false,
            field_16: false,
            toggle: false,
            toggle_wait: 0.0,
            field_19: f64::MIN,
            field_20: false,
            charges: 1,
        }),
        ..AbilityUse::default()
    }
}

/// `session`'s begin of [`BURST`] at `ms`, through the registry.
fn burst(rig: &mut Rig, session: u64, ms: u64) -> Vec<Outgoing> {
    let begin = begin(BURST_ITEM, 1, BURST);
    rig.input(session, ms, begin)
}

/// Where among `told` the first event `wanted` takes is.
fn first(told: &[&WorldEvent], wanted: impl Fn(&WorldEvent) -> bool) -> usize {
    told.iter()
        .position(|event| wanted(event))
        .unwrap_or_else(|| panic!("{told:?}"))
}

#[test]
fn a_projectile_a_damage_over_times_hit_spawns_at_its_mob_hits_it_at_its_birth_and_goes_at_the_next_tick()
 {
    let mut rig = Rig::new(
        vec![],
        vec![
            burn(0.05, hit(10, DART_SPAWNER)),
            spawner(DART_SPAWNER, DART, &[]),
            projectile(
                DART,
                0x40F,
                Some(MeleeShape::Sphere { radius: 0.25 }),
                hit(20, ""),
                0.0,
            ),
        ],
    );
    let alice = rig.join(1);
    let mob = rig.mob(1);
    rig.outside(0, |instance, now| {
        instance.apply_effect((mob, alice, None), BURN, Via::Applier, now)
    });
    rig.tick(40);
    // The tick at 80 lands the grid's point at 50: the burn's hit, then its f16's dart, born at
    // the mob after the mobs' part, whose birth sweep meets the mob at once.
    let ticked = rig.tick(80);
    let [dart] = born(&ticked)[..] else {
        panic!("{ticked:?}");
    };
    let dart = dart.entity;
    let told = to(&ticked, 1);
    let burned = first(
        &told,
        |event| matches!(event, WorldEvent::MobHit { mob: m, amount, .. } if *m == mob && *amount == 10.0),
    );
    let spawned = first(
        &told,
        |event| matches!(event, WorldEvent::AbilityEntitySpawned(view) if view.entity == dart),
    );
    let darted = first(
        &told,
        |event| matches!(event, WorldEvent::MobHit { mob: m, amount, .. } if *m == mob && *amount == 20.0),
    );
    assert!(burned < spawned && spawned < darted, "{told:?}");
    // Stopped at its birth, it is gone at the next tick, not in the tick of its birth; so is the
    // dart the point at 100 spawns at the tick at 120.
    assert!(gone(&ticked).is_empty(), "{ticked:?}");
    let next = rig.tick(120);
    assert_eq!(born(&next).len(), 1, "{next:?}");
    assert_eq!(
        gone(&next)
            .into_iter()
            .map(|(entity, _)| entity)
            .collect::<Vec<_>>(),
        [dart]
    );
}

#[test]
fn a_damage_over_times_spawn_at_the_tick_is_born_after_the_mobs_part_of_that_tick() {
    let mut rig = Rig::new(
        vec![shooter(30.0, 1.0)],
        vec![
            bullet(0.25, ""),
            burn(0.05, hit(10, DART_SPAWNER)),
            spawner(DART_SPAWNER, DART, &[]),
            projectile(
                DART,
                0x40F,
                Some(MeleeShape::Sphere { radius: 0.25 }),
                hit(20, ""),
                0.0,
            ),
        ],
    );
    let alice = rig.join(1);
    let mob = rig.mob(1);
    // A bullet provokes it at the tick at 40 ms; it sets off at the tick at 280 ms, the first it
    // is awake at (tuning.yaml's `ai.wake_ms`). The burn put on at 200 lands its first point, at
    // 250, at that same tick: its hit, then the mobs' part, where the mob moves, and only then the
    // birth of the dart its f16 asks for (crate::ability_entities).
    fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
    assert_eq!(mobs_hit(&rig.tick(40)), [mob]);
    rig.tick(80);
    rig.outside(200, |instance, now| {
        instance.apply_effect((mob, alice, None), BURN, Via::Applier, now)
    });
    rig.tick(240);
    let ticked = rig.tick(280);
    let [dart] = born(&ticked)[..] else {
        panic!("{ticked:?}");
    };
    let dart = dart.entity;
    let told = to(&ticked, 1);
    let burned = first(
        &told,
        |event| matches!(event, WorldEvent::MobHit { mob: m, amount, .. } if *m == mob && *amount == 10.0),
    );
    let moved = first(
        &told,
        |event| matches!(event, WorldEvent::MobMoved { mob: m, .. } if *m == mob),
    );
    let spawned = first(
        &told,
        |event| matches!(event, WorldEvent::AbilityEntitySpawned(view) if view.entity == dart),
    );
    assert!(burned < moved && moved < spawned, "{told:?}");
}

#[test]
fn an_explosion_of_nothing_tells_only_its_casters_player_and_puts_its_effect_on_and_one_of_type_minus_1_tells_nothing()
 {
    let never = DamageParameters {
        hit: flat_hit(50),
        ..hit(0, OTHER)
    };
    let mut rig = Rig::new(
        vec![],
        vec![
            explosion(BLAST, hit(0, MARK)),
            explosion(SMALL_BLAST, never),
            bare(MARK, 2.0),
            bare(OTHER, 2.0),
        ],
    );
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1);
    let at = [3.5, GROUND, 0.5];
    // Type 0 and nothing in it: the target's side takes nothing, which only alice is told, and
    // the mob is left unprovoked.
    rig.spawn(EntitySpawn::new(BLAST, at, alice), 0);
    let nothing = rig.tick(40);
    let dealt = |event: &WorldEvent| matches!(event, WorldEvent::NothingDealt { .. });
    assert!(mobs_hit(&nothing).is_empty(), "{nothing:?}");
    assert_eq!(
        told_of(&nothing, 1, dealt),
        [&WorldEvent::NothingDealt {
            attacker: alice,
            target: mob
        }]
    );
    assert!(told_of(&nothing, 2, dealt).is_empty());
    // Type −1, 50 in it: never applied, so nothing is told; its f16 goes on all the same.
    rig.spawn(EntitySpawn::new(SMALL_BLAST, at, alice), 40);
    let never = rig.tick(80);
    assert!(mobs_hit(&never).is_empty() && told_of(&never, 1, dealt).is_empty());
    let held: Vec<String> = rig
        .view()
        .effects()
        .on(mob)
        .map(|effect| effect.prefab.clone())
        .collect();
    assert_eq!(held, [prefab_key(MARK), prefab_key(OTHER)]);
}

#[test]
fn a_shield_on_a_mob_takes_a_bullets_hit_and_an_explosions_and_only_their_shooter_is_told() {
    let mut rig = Rig::new(
        vec![shooter(30.0, 1.0)],
        vec![bullet(0.25, ""), blast(BLAST, 3.2, 100), shield()],
    );
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1);
    for (ms, by) in [(0, "a bullet"), (100, "an explosion")] {
        rig.outside(ms, |instance, now| {
            instance.apply_effect((mob, mob, None), SHIELD, Via::Applier, now)
        });
        if ms == 0 {
            fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, ms));
        } else {
            rig.spawn(EntitySpawn::new(BLAST, [3.5, GROUND, 0.5], alice), ms);
        }
        let hit = rig.tick(ms + 40);
        assert!(mobs_hit(&hit).is_empty(), "{by}: {hit:?}");
        let nothing = |event: &WorldEvent| matches!(event, WorldEvent::NothingDealt { .. });
        assert_eq!(
            told_of(&hit, 1, nothing),
            [&WorldEvent::NothingDealt {
                attacker: alice,
                target: mob
            }],
            "{by}"
        );
        assert!(told_of(&hit, 2, nothing).is_empty(), "{by}");
        // Used up, the shield goes with its removal, every player told.
        for session in [1, 2] {
            assert!(
                to(&hit, session).iter().any(
                    |event| matches!(event, WorldEvent::EffectRemoved { holder, .. } if *holder == mob)
                ),
                "{by} {session}"
            );
        }
        assert!(rig.view().effects().on(mob).next().is_none(), "{by}");
    }
}

#[test]
fn a_bullets_kill_at_its_birth_through_the_registry_restats_its_shooter_after_the_inputs_events() {
    let mut rig = Rig::new(vec![shooter(60.0, 1.0)], vec![bullet(0.25, "")]);
    let class = rig.registry.content().classes.iter().next().unwrap().id;
    // Alice's class is a Novice kill short of level 4 (120), and the mob dies of a hit.
    let xp = &Data::builtin().tuning().xp;
    let kill = xp.slowed(f64::from(xp.kill[0]));
    let alice = rig.join_seeded(1, |seed| {
        seed.with_progress([(class, Progress::at(3, 120 - kill))].into_iter().collect())
    });
    rig.registry
        .switch_class(&mut rig.store, SessionId(1), class)
        .unwrap();
    rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 50.0), 1);
    let begin = begin(77, 1, SHOOTER);
    rig.input(1, 0, begin);
    // At 60 blocks/s the bullet meets the mob 0.0375 s on, in its birth sweep: the Shot's input
    // kills it.
    let shot = AbilityInput::Shot {
        counter: 1,
        origin: [0.5, 33.2, 0.5],
        direction: [1.0, 0.0, 0.0],
    };
    let input = rig.input(1, 10, shot);
    let told = to(&input, 1);
    let gained = first(&told, |event| {
        *event
            == WorldEvent::ExperienceGained {
                player: alice,
                class,
                amount: kill,
                progress: Progress::at(4, 0),
                levels: 1,
                kills: 1,
            }
    });
    let restat = first(
        &told,
        |event| matches!(event, WorldEvent::StatsChanged { player, .. } if *player == alice),
    );
    assert!(gained < restat, "{told:?}");
    let rank = rig.registry.power_rank(SessionId(1)).unwrap();
    assert_eq!(
        told.last(),
        Some(&&WorldEvent::PowerRankChanged {
            player: alice,
            power_rank: rank
        })
    );
    // The next tick has nothing more to restat.
    let next = rig.tick(40);
    assert!(
        !to(&next, 1).iter().any(|event| matches!(
            event,
            WorldEvent::StatsChanged { .. } | WorldEvent::PowerRankChanged { .. }
        )),
        "{next:?}"
    );
}

#[test]
fn an_explosion_an_entity_of_a_player_casts_takes_the_players_class_for_type_4_and_a_mobs_takes_none()
 {
    let mut rig = Rig::preferring(
        vec![],
        vec![ward(), explosion(TYPED_BLAST, typed(MARK)), bare(MARK, 2.0)],
        Some(1),
    );
    let alice = rig.join(1);
    let mob = rig.mob(1);
    // Alice's ward casts a type-4 explosion of a factor alone at the mob. Its dealer is none of
    // the instance's players and mobs, so it deals with a mob's neutral stats, its type the spell
    // of alice's class: a hit that takes nothing, with no player to tell, and its f16 goes on.
    let alices = born(&rig.spawn(EntitySpawn::new(WARD, [0.5, GROUND, 3.5], alice), 0))[0].entity;
    rig.spawn(EntitySpawn::new(TYPED_BLAST, [3.5, GROUND, 0.5], alices), 0);
    let hit = rig.tick(40);
    assert!(mobs_hit(&hit).is_empty(), "{hit:?}");
    let held: Vec<String> = rig
        .view()
        .effects()
        .on(mob)
        .map(|effect| effect.prefab.clone())
        .collect();
    assert_eq!(held, [prefab_key(MARK)]);
    // The mob's ward casts one at alice: no class at the end of its chain, so nothing at all.
    let mobs = born(&rig.spawn(EntitySpawn::new(WARD, [3.5, GROUND, 3.5], mob), 40))[0].entity;
    rig.spawn(EntitySpawn::new(TYPED_BLAST, [0.5, GROUND, 0.5], mobs), 40);
    let typed = rig.tick(80);
    assert!(players_hurt(&typed).is_empty(), "{typed:?}");
    assert!(rig.view().effects().on(alice).next().is_none());
}

#[test]
fn the_engines_hits_roll_the_instances_one_dice_each_hit_the_next_roll() {
    // A double-hit chance between a fresh dice's first two rolls: the first of two hits lands
    // twice and the second once, or the other way round.
    let mut dice = Dice::default();
    let rolls = [dice.unit(), dice.unit()];
    let chance = f32::midpoint(rolls[0], rolls[1]);
    let landings = rolls.map(|roll| if roll <= chance { 2 } else { 1 });
    assert_ne!(landings[0], landings[1]);
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[DOUBLE_HIT_CHANCE] = chance * 1000.0;
        seed
    });
    rig.mob(1);
    let mut landed = Vec::new();
    for ms in [0, 100] {
        fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, ms));
        landed.push(mobs_hit(&rig.tick(ms + 40)).len());
    }
    assert_eq!(landed, landings);
}

#[test]
fn an_item_cast_self_casts_explosion_is_its_players_who_it_passes_whose_class_it_takes_and_whose_leave_takes_it()
 {
    // In a PvP world it hurts bob beside alice and passes alice.
    let mut rig = Rig::new(
        vec![item_burst(BLAST_SPAWNER)],
        vec![spawner(BLAST_SPAWNER, BLAST, &[]), blast(BLAST, 3.2, 100)],
    );
    let (alice, bob) = (rig.join(1), rig.join(2));
    rig.pvp();
    rig.place(2, 2.5, 0.5);
    let begun = burst(&mut rig, 1, 0);
    assert!(
        matches!(born(&begun)[..], [view] if view.caster == alice && view.parent == Some(alice)),
        "{begun:?}"
    );
    assert_eq!(players_hurt(&rig.tick(40)), [bob]);
    // Its type-4 hit takes alice's class's type, with her stats.
    let mut rig = Rig::preferring(
        vec![item_burst(BLAST_SPAWNER)],
        vec![
            spawner(BLAST_SPAWNER, TYPED_BLAST, &[]),
            explosion(TYPED_BLAST, typed("")),
        ],
        Some(1),
    );
    rig.join_seeded(1, |mut seed| {
        seed.base_stats[PHYSICAL_DAMAGE] = PHYSICAL;
        seed.base_stats[SPELL_DAMAGE] = SPELL;
        seed
    });
    let mob = rig.mob(1);
    burst(&mut rig, 1, 0);
    let hit = rig.tick(40);
    let spell = f64::from(SPELL);
    assert_eq!(hits(&to(&hit, 1)), [(mob, spell)], "{hit:?}");
    // Alice's leave takes it, bob told.
    let mut rig = Rig::new(
        vec![item_burst(BLAST_SPAWNER)],
        vec![spawner(BLAST_SPAWNER, BLAST, &[]), blast(BLAST, 3.2, 100)],
    );
    rig.join(1);
    rig.join(2);
    let blast = born(&burst(&mut rig, 1, 0))[0].entity;
    let left = rig.registry.leave(&mut rig.store, SessionId(1)).unwrap();
    assert!(
        to(&left.events, 2)
            .iter()
            .any(|event| matches!(event, WorldEvent::AbilityEntityGone { entity, .. } if *entity == blast)),
        "{:?}",
        left.events
    );
}

// bullets as the client flies them

/// A mob of 1,000 health of the default body.
fn testmob() -> MobSeed {
    MobSeed::new("testmob", Data::builtin(), 1000.0)
}

/// [`testmob`] whose body is `body`.
fn bodied(body: Body) -> MobSeed {
    MobSeed { body, ..testmob() }
}

#[test]
fn a_bullet_stops_where_its_ray_enters_a_mobs_capsule_and_grazes_past_one_beyond_its_radius() {
    // A shapeless bullet, which meets bodies by its ray alone, at 170 blocks/s: both mobs lie in
    // the steps its birth sweeps.
    let mut rig = Rig::new(vec![shooter(170.0, 1.0)], vec![bullet_with(None)]);
    let alice = rig.join(1);
    rig.join(2);
    // Two made-up capsules of radius 1.25, whose cores' tops stand 1.3 and 1.2 below the ray at
    // y 35 (h − 1.21 above the feet).
    let capsule = |height| Body {
        shape: Shape::Capsule(Capsule::of_prefab(1.25, height)),
        ..Body::MOB
    };
    rig.mob_at(bodied(capsule(2.91)), 3.5, 0.5);
    let met = rig.mob_at(bodied(capsule(3.01)), 6.5, 0.5);
    let shot = rig.fire(alice, [0.5, 35.0, 0.5], [1.0, 0.0, 0.0], 1, 0);
    assert_eq!(mobs_hit(&shot), [met]);
    // It entered 0.35 before the second mob's axis, and rests 0.001 out along the normal
    // (−0.28, 0.96, 0).
    let [(_, at)] = gone(&rig.tick(40))[..] else {
        panic!("not gone");
    };
    let rest = [6.15 - 0.000_28, 35.000_96, 0.5];
    assert!(
        (0..3).all(|axis| (at[axis] - rest[axis]).abs() < 1e-4),
        "{at:?}"
    );
}

#[test]
fn a_bullet_born_inside_a_mobs_body_hits_it_at_its_birth_and_one_born_behind_a_mob_flies_away_untouched()
 {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let alice = rig.join(1);
    let mobs = rig.mobs(1, testmob(), 2);
    // Inside the first mob's body: the probe at its first step's start, in its spawn's frame.
    let inside = rig.fire(alice, [3.5, 33.0, 0.5], [1.0, 0.0, 0.0], 1, 0);
    assert_eq!(mobs_hit(&inside), [mobs[0]]);
    let [(_, at)] = gone(&rig.tick(40))[..] else {
        panic!("not gone");
    };
    // Where it was born, 0.001 back against its flight.
    assert!(
        near(at[0], 3.5 - REST_OFFSET) && near(at[1], 33.0),
        "{at:?}"
    );
    // 0.1 outside the second's, flying away: its ray never comes nearer.
    let mut away = rig.fire(alice, [4.4, 33.0, 2.5], [1.0, 0.0, 0.0], 2, 100);
    for ms in [120, 160, 200] {
        away.extend(rig.tick(ms));
    }
    assert!(mobs_hit(&away).is_empty(), "{away:?}");
}

#[test]
fn a_bullet_hits_the_first_mob_on_its_way_and_those_its_area_reaches_there_each_once_and_not_a_mob_farther_in_the_same_step()
 {
    let sphere = Some(MeleeShape::Sphere { radius: 0.5 });
    let mut rig = Rig::new(vec![shooter(170.0, 1.0)], vec![bullet_with(sphere)]);
    let alice = rig.join(1);
    rig.join(2);
    // The default bodies, radius 0.8: the ray at y 33 enters the first at x 2.7; the second,
    // 1.0 off the ray, is 0.22 from that point; the third, on the ray in the same step, 1.0.
    let first = rig.mob_at(testmob(), 3.5, 0.5);
    let beside = rig.mob_at(testmob(), 2.5, 1.5);
    rig.mob_at(testmob(), 4.5, 0.5);
    let mut events = rig.fire(alice, [0.5, 33.0, 0.5], [1.0, 0.0, 0.0], 1, 0);
    for ms in [40, 80] {
        events.extend(rig.tick(ms));
    }
    assert_eq!(mobs_hit(&events), [first, beside]);
}

/// [`SHOOTER`]'s twin at `PIERCER`, whose f17 makes its bullets pierce bodies.
fn piercer(speed: f32, life: f32) -> AbilityUse {
    let mut piercer = shooter(speed, life);
    piercer.path = prefab_key(PIERCER);
    if let UseKind::Shooter(shooter) = &mut piercer.kind {
        shooter.pierces_bodies = true;
    }
    piercer
}

#[test]
fn a_shooter_with_f17_pierces_every_mob_on_its_way_and_stops_at_the_stone_and_one_without_stops_at_the_first()
 {
    let uses = vec![shooter(170.0, 1.0), piercer(170.0, 1.0)];
    let mut rig = Rig::new(uses, vec![bullet(0.25, "")]);
    let alice = rig.join(1);
    rig.join(2);
    let (first, second) = (
        rig.mob_at(testmob(), 3.5, 0.5),
        rig.mob_at(testmob(), 5.5, 0.5),
    );
    rig.wall(&[[7, 33, 0]]);
    let aim = ([0.5, 33.0, 0.5], [1.0, 0.0, 0.0]);
    let pierced = rig.outside(0, |instance, now| {
        instance.fire(shot(alice, PIERCER, 1, aim, now), now)
    });
    assert_eq!(mobs_hit(&pierced), [first, second]);
    let stopped = rig.fire(alice, aim.0, aim.1, 2, 1);
    assert_eq!(mobs_hit(&stopped), [first]);
    // The piercing one rests 0.001 off the stone's face, the other off the first mob's capsule.
    let rests: Vec<[f32; 3]> = gone(&rig.tick(40)).into_iter().map(|(_, at)| at).collect();
    let [through, held] = rests[..] else {
        panic!("{rests:?}");
    };
    assert!(near(through[0], 7.0 - REST_OFFSET), "{through:?}");
    assert!(near(held[0], 2.7 - REST_OFFSET), "{held:?}");
}

#[test]
fn a_piercing_bullet_hits_a_mob_its_area_took_once_when_its_ray_meets_that_mob_later() {
    let sphere = Some(MeleeShape::Sphere { radius: 1.2 });
    let mut rig = Rig::new(vec![piercer(170.0, 1.0)], vec![bullet_with(sphere)]);
    let alice = rig.join(1);
    rig.join(2);
    // The ray enters the first at x 2.7, where the area takes the second, 1.0 farther on the ray.
    let (first, second) = (
        rig.mob_at(testmob(), 3.5, 0.5),
        rig.mob_at(testmob(), 4.5, 0.5),
    );
    let aim = ([0.5, 33.0, 0.5], [1.0, 0.0, 0.0]);
    let shot = rig.outside(0, |instance, now| {
        instance.fire(shot(alice, PIERCER, 1, aim, now), now)
    });
    assert_eq!(mobs_hit(&shot), [first, second]);
}

#[test]
fn a_bullet_passes_a_plant_wearing_it_out_and_stops_at_the_stone_behind_it() {
    // A hit of power 200 that does 20 to a block: the tuft (hardness 100, 1 health) wears out,
    // the stone (200, 600) takes 20.
    let mut wearing = bullet_with(None);
    if let Some(projectile) = &mut wearing.projectile {
        projectile.hit.hit.power = Some(200);
        projectile.hit.hit.block_damage = 20;
    }
    let mut rig = Rig::new(vec![shooter(170.0, 1.0)], vec![wearing]);
    let alice = rig.join(1);
    rig.join(2);
    let (tuft, stone) = (BlockPos::new(2, 32, 0), BlockPos::new(4, 32, 0));
    rig.blocks(&[[2, 32, 0]], PLANT);
    rig.wall(&[[4, 32, 0]]);
    let shot = rig.fire(alice, [0.5, 32.5, 0.5], [1.0, 0.0, 0.0], 1, 0);
    let damaged = |pos, amount| WorldEvent::BlockDamaged {
        pos,
        amount,
        power: 200,
        hitter: alice,
    };
    let worn = WorldEvent::BlockWornOut {
        pos: tuft,
        tool: BlockTool {
            power: 200,
            damage: 20,
            damage_type: 0,
        },
    };
    // After the BulletFired, its sweep's block contacts.
    let blocky = |session| -> Vec<WorldEvent> {
        to(&shot, session)[1..]
            .iter()
            .map(|&event| event.clone())
            .collect()
    };
    assert_eq!(blocky(1), [damaged(tuft, 1), worn, damaged(stone, 20)]);
    assert_eq!(blocky(2), [damaged(tuft, 1), damaged(stone, 20)]);
    let [(_, at)] = gone(&rig.tick(40))[..] else {
        panic!("not gone");
    };
    assert!(
        near(at[0], 4.0 - REST_OFFSET) && near(at[1], 32.5),
        "{at:?}"
    );
}

#[test]
fn a_damage_only_bullet_deals_its_damage_and_puts_on_no_effect_and_spawns_no_impact_where_a_full_one_does_both()
 {
    let mut chilling = bullet(0.25, CHILL);
    chilling.spawner = icicle().spawner;
    let prefabs = vec![chilling, bare(CHILL, 2.0), impact(1.0, None)];
    let mut rig = Rig::new(vec![shooter(170.0, 1.0)], prefabs);
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let aim = ([0.5, 33.0, 0.5], [1.0, 0.0, 0.0]);
    let damage_only = rig.outside(0, |instance, now| {
        let fire = Fire {
            hit: ShotHit::DamageOnly,
            ..shot(alice, SHOOTER, 1, aim, now)
        };
        instance.fire(fire, now)
    });
    let full = rig.fire(alice, aim.0, aim.1, 2, 1);
    let effects = |events: &[Outgoing]| {
        let told = to(events, 1);
        told.iter()
            .filter(|event| matches!(event, WorldEvent::EffectAdded { .. }))
            .count()
    };
    assert_eq!(mobs_hit(&damage_only), [mob]);
    assert_eq!((effects(&damage_only), born(&damage_only).len()), (0, 0));
    assert_eq!(mobs_hit(&full), [mob]);
    assert_eq!(effects(&full), 1);
    let impacts: Vec<&str> = born(&full)
        .iter()
        .map(|view| view.prefab.as_str())
        .collect();
    assert_eq!(impacts, [prefab_key(IMPACT)]);
}

#[test]
fn a_damage_only_begin_flies_its_bullets_without_their_effect() {
    // Its bullet's f16, reached through its hit as the install lists it (0xAE f3), is of a kind
    // the engine does not run, so the shooter is not engine-ready.
    let mut chilling = bullet(0.25, CHILL);
    chilling.spawner = icicle().spawner;
    chilling.hits = vec![(0xAE, 3, hit(100, CHILL))];
    let mut chill = bare(CHILL, 2.0);
    chill.components.push(0x7E2);
    let uses = vec![shooter(30.0, 1.0), item_burst(CHILL)];
    let mut rig = Rig::new(uses, vec![chilling, chill, impact(1.0, None)]);
    let alice = rig.join(1);
    rig.join(2);
    let mob = rig.mob(1);
    // As Full it is an Other, and so is a DamageOnly self-cast; as DamageOnly it starts.
    let begins = [
        (77, SHOOTER, ShotHit::Full, false),
        (BURST_ITEM, BURST, ShotHit::DamageOnly, false),
        (77, SHOOTER, ShotHit::DamageOnly, true),
    ];
    for (counter, (item, path, hit, starts)) in (1..).zip(begins) {
        let begin = AbilityInput::Begin {
            item,
            counter,
            path: path.into(),
            hit,
        };
        let started = to(&rig.input(1, 0, begin), 2)
            .into_iter()
            .any(|event| matches!(event, WorldEvent::InteractionStarted { .. }));
        assert_eq!(started, starts, "begin {counter}");
    }
    let shot = AbilityInput::Shot {
        counter: 3,
        origin: [0.5, 33.2, 0.5],
        direction: [1.0, 0.0, 0.0],
    };
    let mut events = rig.input(1, 10, shot);
    events.extend(rig.tick(40));
    // Its bullet takes the first draw and hits the mob as a shot: no effect added, no impact born.
    let draw = Prediction::new(alice.0).next_u64();
    let told = told_of(&events, 1, |event| {
        matches!(
            event,
            WorldEvent::BulletFired { .. }
                | WorldEvent::MobHit { .. }
                | WorldEvent::EffectAdded { .. }
                | WorldEvent::AbilityEntitySpawned(_)
        )
    });
    assert!(
        matches!(
            told[..],
            [
                WorldEvent::BulletFired { draw: d, .. },
                WorldEvent::MobHit { mob: m, kind: HitKind::Shot, form: HitForm::Direct, .. },
            ] if *d == draw && *m == mob
        ),
        "{told:?}"
    );
}

#[test]
fn a_projectile_over_the_void_falls_below_minus_10_and_goes_without_its_impact() {
    let mut rig = Rig::new(vec![], vec![icicle(), impact(1.0, None)]);
    let alice = rig.join(1);
    // Beyond the world's bounds (x 255 at most): air all the way down, and no floor at y 0.
    let birth = rig.spawn(EntitySpawn::new(ICICLE, [300.5, GROUND, 0.5], alice), 0);
    let falling = born(&birth)[0].entity;
    let mut events = Vec::new();
    for ms in (40..=2_400).step_by(40) {
        events.extend(rig.tick(ms));
    }
    let [(entity, at)] = gone(&events)[..] else {
        panic!("{events:?}");
    };
    assert_eq!(entity, falling);
    assert!(at[1] < sweep::FALL_OUT_Y, "{at:?}");
    assert!(born(&events).is_empty(), "{events:?}");
}

// throws

const THROWER: &str = "item/test/Bomb";
const BOMB: &str = "abilities/test/bomb_projectile";
const BOMB_BLAST: &str = "abilities/test/bomb_explosion";

/// A thrower of [`BOMB`] at `speed` under `gravity`.
fn thrower_of(speed: f32, gravity: f32) -> AbilityUse {
    AbilityUse {
        path: prefab_key(THROWER),
        components: vec![THROWER_USE],
        kind: UseKind::Thrower(Thrower {
            bullet: prefab_key(BOMB),
            speed,
            gravity,
            consumes: true,
            slow: 1.0,
            cost: 0.0,
            predicted: true,
            cooldown: 0.0,
            fuel: 0.0,
            field_22: false,
            masks: [Vec::new(), Vec::new()],
            charges: 1,
            charge: None,
        }),
        ..AbilityUse::default()
    }
}

fn bomb_rig(speed: f32, gravity: f32, points: Option<ThrowPoint>) -> Rig {
    let thrower = thrower_of(speed, gravity);
    let mut bomb = icicle();
    bomb.path = prefab_key(BOMB);
    bomb.gravity = Some(0.0);
    if let Some(spawner) = &mut bomb.spawner {
        spawner.prefab = prefab_key(BOMB_BLAST);
    }
    let mut boom = blast(BOMB_BLAST, 2.0, 100);
    if let Some(explosion) = &mut boom.explosion {
        explosion.hit.hit.power = Some(500);
        explosion.hit.hit.block_damage = 300;
    }
    Rig::with_content(vec![thrower], vec![bomb, boom], |mut content| {
        content.throw_points = points.into_iter().map(|at| ("knight".into(), at)).collect();
        content
    })
}

/// A throw of [`BOMB`] with `charges` of a cooldown of 20 s, from no stack.
fn stock(charges: i64) -> AbilityUse {
    let mut use_ = thrower_of(10.0, -20.0);
    if let UseKind::Thrower(throw) = &mut use_.kind {
        (throw.consumes, throw.cooldown, throw.charges) = (false, 20.0, charges);
        throw.masks[0] = vec![1];
    }
    use_
}

/// `session` 1's whole throw of [`THROWER`] at `ms`, 36.87° down along +x: begin, throw and end.
fn throw_whole(rig: &mut Rig, ms: u64, counter: i64) -> Vec<Outgoing> {
    let (item, path) = (9_000, THROWER.to_owned());
    let hit = ShotHit::Full;
    let begin = AbilityInput::Begin {
        item,
        counter,
        path: path.clone(),
        hit,
    };
    let direction = [4.0, -3.0, 0.0];
    let container = 0;
    let aim = AbilityInput::Throw {
        item,
        counter,
        direction,
        container,
    };
    let mut events = rig.input(1, ms, begin);
    events.extend(rig.input(1, ms, aim));
    events.extend(rig.input(1, ms, end(counter, &path)));
    events
}

/// A stock of five bombs throws five, refuses a sixth, and each stops on the ground.
#[test]
fn a_stock_of_bombs_throws_five_flies_through_a_mob_and_stops_on_the_ground() {
    let mut bomb = icicle();
    bomb.path = prefab_key(BOMB);
    bomb.gravity = Some(0.0);
    if let Some(spawner) = &mut bomb.spawner {
        spawner.prefab = prefab_key(BOMB_BLAST);
    }
    let mut boom = blast(BOMB_BLAST, 2.0, 100);
    boom.explosion.as_mut().unwrap().hit.hit.text = 2;
    let mut rig = Rig::with_content(vec![stock(5)], vec![bomb, boom], |content| content);
    rig.join(1);
    rig.join(2);
    let mob = rig.mob_at(
        MobSeed::new("testmob", Data::builtin(), 100_000.0),
        1.6,
        0.5,
    );
    for counter in 1..=5 {
        let ms = 400 * (counter as u64 - 1);
        let events = throw_whole(&mut rig, ms, counter);
        let (mut left, mut bullet) = (None, None);
        for event in to(&events, 1) {
            match event {
                // The first makes the entry; the others spend a charge of the live one.
                WorldEvent::CooldownStarted { started, .. } if counter == 1 => {
                    left = Some(started.cooldown.charges);
                    assert_eq!(started.cooldown.maximum, 5);
                }
                WorldEvent::CooldownChanged { charges, .. } if counter > 1 => {
                    left = *charges;
                }
                WorldEvent::BulletFired {
                    bullet: id, mask, ..
                } => {
                    assert_eq!(*mask, Some(1));
                    bullet = Some(*id);
                }
                _ => {}
            }
        }
        assert_eq!(left, Some(5 - counter as i32));
        let mut flown = Vec::new();
        for at in (40..=280).step_by(40) {
            flown.extend(rig.tick(ms + at));
        }
        let stopped = gone(&flown).into_iter().find(|(id, _)| Some(*id) == bullet);
        let (_, at) = stopped.expect("it stopped");
        assert!(at[0] > 2.0 && near(at[1], GROUND), "{at:?}");
        let shown = to(&flown, 1).into_iter().find_map(|event| match event {
            WorldEvent::MobHit { mob: hit, text, .. } if *hit == mob => Some(*text),
            _ => None,
        });
        assert_eq!(shown, Some(2));
    }
    let mut sixth = throw_whole(&mut rig, 2_000, 6);
    for ms in (2_040..=3_000).step_by(40) {
        sixth.extend(rig.tick(ms));
    }
    let told = to(&sixth, 1);
    let fired = |event: &&WorldEvent| matches!(event, WorldEvent::BulletFired { .. });
    let refused =
        |event: &&WorldEvent| matches!(event, WorldEvent::InteractionCancelled { counter: 6, .. });
    assert!(!told.iter().any(fired), "{told:?}");
    assert!(told.iter().any(refused), "{told:?}");
}

/// A worn 0x22C under the bar's tag cuts the slot types it names and wraps at the tick.
#[test]
fn a_cooldown_change_cuts_by_slot_types_under_a_tag_of_the_bar_and_wraps_at_the_tick() {
    const GATE: &str = "zq_bar_tag";
    const GATED: &str = "abilities/test/gated";
    let cooled = |name: &str, slot| AbilityUse {
        path: prefab_key(name),
        slot_type: Some(slot),
        ..stock(1)
    };
    let charm = |name: &str, add, slots: &[i64]| {
        let change = CooldownChange {
            add,
            multiply: 1.0,
            slots: slots.to_vec(),
            may_lengthen: false,
            except: Vec::new(),
        };
        let detail = EffectDetail::CooldownChange(change);
        let mut worn = effect(&format!("{name}_effect"), 0x22C, 0.0, &[], detail);
        worn.requirements = Some(Requirements {
            conditions: vec![Condition::Tags(vec![GATE.to_owned()])],
            of_controller: false,
        });
        let item = AbilityUse {
            path: prefab_key(name),
            components: vec![ITEM_EFFECTS_USE],
            kind: UseKind::ItemEffects(ItemEffects {
                effects: vec![worn.path.clone()],
                casts: false,
            }),
            ..AbilityUse::default()
        };
        (item, worn)
    };
    let (a, b, c) = ("abilities/test/a", "abilities/test/b", "abilities/test/c");
    let (two, two_worn) = charm("abilities/test/two", -1.5, &[51, 3]);
    let (far, far_worn) = charm("abilities/test/far", -30.0, &[7]);
    let thrown = AbilityUse {
        slot_type: Some(7),
        ..stock(3)
    };
    let mut uses = vec![cooled(a, 51), cooled(b, 3), cooled(c, 9), thrown, two, far];
    let tags = vec![GATE.to_owned()];
    uses.push(AbilityUse {
        tags,
        ..cooled(GATED, 9)
    });
    let mut bomb = icicle();
    bomb.path = prefab_key(BOMB);
    bomb.spawner = None;
    let prefabs = vec![bomb, two_worn, far_worn];
    let mut rig = Rig::with_content(uses, prefabs, |content| content);
    let alice = rig.join(1);
    let switched = rig
        .registry
        .switch_cooldowns(SessionId(1), &[a, b, c].map(prefab_key));
    assert_eq!(switched.len(), 3);
    let cuts = |events: &[Outgoing]| -> Vec<(String, f64, Option<i32>)> {
        let told = to(events, 1).into_iter();
        told.filter_map(|event| match event {
            WorldEvent::CooldownChanged {
                path,
                remaining,
                charges,
                ..
            } => Some((path.clone(), *remaining, *charges)),
            _ => None,
        })
        .collect()
    };
    let wear = |rig: &mut Rig, item: u64, name: &str, bar: &[&str]| {
        let worn = vec![(item, prefab_key(name))];
        let bar = bar.iter().map(|path| prefab_key(path)).collect();
        let now = rig.at(0);
        rig.registry.wear(SessionId(1), worn, bar, now)
    };
    assert!(cuts(&wear(&mut rig, 1, "abilities/test/two", &[])).is_empty());
    let events = wear(&mut rig, 2, "abilities/test/two", &[GATED]);
    assert_eq!(
        cuts(&events),
        [(prefab_key(a), 18.5, None), (prefab_key(b), 18.5, None)]
    );
    // The bar's tag is no tag of hers, which a pierce reads.
    assert!(!rig.view().sim.holds_tag(alice, GATE));
    for counter in 1..=2 {
        throw_whole(&mut rig, 0, counter);
    }
    assert!(cuts(&wear(&mut rig, 3, "abilities/test/far", &[GATED])).is_empty());
    let wrap = (prefab_key(THROWER), 20.0, Some(2));
    assert_eq!(cuts(&rig.tick(40)), [wrap]);
}

/// A fuse bomb lands, goes at its period and blows a capsule of cells.
#[test]
fn a_fuse_rests_where_its_bomb_hit_goes_at_its_period_and_its_explosion_wears_a_capsule() {
    const FUSE: &str = "abilities/test/fuse";
    const TIMER: &str = "abilities/test/fuse_trigger";
    const LIT: &str = "abilities/test/fuse_spawn_explosion";
    const CAPSULE: &str = "abilities/test/fuse_explosion";
    let held = |at: usize, class: &str, component: u64, detail: EffectDetail| InlineEffect {
        class: class.to_owned(),
        effects: Vec::new(),
        prefab: Some(Box::new(effect(
            &format!("{FUSE}#{at}"),
            component,
            -1.0,
            &[],
            detail,
        ))),
    };
    let applies = |effect: &str, by_holder: bool| Applies {
        effect: prefab_key(effect),
        by_holder,
        ..Applies::default()
    };
    let dying = EffectDetail::Trigger(Trigger {
        on_death: true,
        ..hearing(applies(LIT, true))
    });
    let timed = EffectDetail::Periodic(Periodic {
        applies: applies(TIMER, false),
        period: 0.5,
        always: true,
        at_once: false,
    });
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 1000.0;
    stats[crate::combat::INCOMING_DAMAGE] = 1.0;
    let fuse = Prefab {
        path: prefab_key(FUSE),
        health: Some(-1.0),
        stats: Some(stats),
        lifetime: Some(10.0),
        at_spawn: Some(AtSpawn {
            inline: vec![
                held(0, "combateventeffectspawner", 0x12C, dying),
                held(1, "periodiceffectspawner", 0x13C, timed),
            ],
            effects: Vec::new(),
        }),
        ..Prefab::default()
    };
    let mut start = hit(0, "");
    start.hit.health_share = 100.0;
    let (end, tick) = (hit(0, ""), hit(0, ""));
    let interval = 1.0;
    let damage = DamageOverTime {
        start,
        end,
        tick,
        interval,
        ..over_time()
    };
    let timer = effect(
        TIMER,
        0x138,
        0.1,
        &[],
        EffectDetail::Damage(Box::new(damage)),
    );
    let spawn = EffectDetail::Spawn(SpawnPrefabs {
        spawn_type: 0,
        rank: 0,
        place: BASIC_PLACE.into(),
        random: None,
        ring: None,
        prefabs: vec![prefab_key(CAPSULE)],
        stats: Vec::new(),
        field_14: Vec::new(),
        flags: [true, true, true, false, false, false],
        ..SpawnPrefabs::default()
    });
    let lit = effect(LIT, 0x11A, -1.0, &[], spawn);
    let mut capsule = blast(CAPSULE, 1.0, 100);
    if let Some(explosion) = &mut capsule.explosion {
        explosion.hit.hit.power = Some(500);
        explosion.hit.hit.block_damage = 600;
        explosion.offset = [0.0, -1.0, 0.0];
        explosion.shape = Some(MeleeShape::Upright {
            radius: 1.0,
            length: 2.0,
        });
    }
    let mut bomb = icicle();
    bomb.path = prefab_key(BOMB);
    bomb.gravity = Some(0.0);
    if let Some(spawner) = &mut bomb.spawner {
        spawner.prefab = prefab_key(FUSE);
    }
    let prefabs = vec![bomb, fuse, timer, lit, capsule];
    let mut rig = Rig::new(vec![thrower_of(10.0, -20.0)], prefabs);
    let alice = rig.join(1);
    rig.wall(&[[2, 29, 0], [4, 31, 0], [0, 31, 0], [2, 33, 0]]);
    let aim = ([1.0, 33.5, 0.5], [4.0, -3.0, 0.0]);
    let thrown = rig.outside(0, |instance, now| {
        instance.fire(shot(alice, THROWER, 7, aim, now), now)
    });
    let mut ticks = vec![(0, thrown)];
    for ms in (40..=1000).step_by(40) {
        ticks.push((ms, rig.tick(ms)));
    }
    let first = |what: &dyn Fn(&WorldEvent) -> bool| {
        let told = |events: &[Outgoing]| to(events, 1).into_iter().any(what);
        ticks
            .iter()
            .find(|(_, events)| told(events))
            .map(|(ms, _)| *ms)
    };
    let view_of = |path: &str| {
        let views = ticks.iter().flat_map(|(_, events)| born(events));
        views
            .into_iter()
            .find(|view| view.prefab == prefab_key(path))
            .unwrap()
            .clone()
    };
    let born_at = |path: &str| {
        let key = prefab_key(path);
        first(
            &|event| matches!(event, WorldEvent::AbilityEntitySpawned(view) if view.prefab == key),
        )
    };
    // It stands where the bomb rests, at its MaxHealth, the thrower's, its inline effects untold.
    let fuse = view_of(FUSE);
    let at = fuse.position;
    assert!(
        near(at[0], 2.411_24) && near(at[1], GROUND + REST_OFFSET),
        "{at:?}"
    );
    assert_eq!(
        (fuse.caster, fuse.health, fuse.effects.len()),
        (alice, Some(1000.0), 0)
    );
    // At the first tick at or past its period a hit of no one ends it, with no creature's state;
    // a tick later its explosion, the thrower's; a tick after that it is gone.
    let died = first(&|event| {
        matches!(event, WorldEvent::MobHit { mob, attacker: EntityId(0), died: true, creature: false, .. }
            if *mob == fuse.entity)
    });
    let died = died.unwrap();
    assert_eq!(born_at(FUSE), Some(died - 520));
    let burst = view_of(CAPSULE);
    assert_eq!(
        (burst.caster, burst.parent, burst.position),
        (alice, Some(fuse.entity), at)
    );
    assert_eq!(born_at(CAPSULE), Some(died + 40));
    let gone = first(
        &|event| matches!(event, WorldEvent::AbilityEntityGone { entity, .. } if *entity == fuse.entity),
    );
    assert_eq!(gone, Some(died + 80));
    // The cells within 1 of the segment from 1 below it to 1 above take the falloff of R 3 from
    // it, no other, though that falloff would reach the last three.
    let worn: BTreeMap<BlockPos, u32> = ticks
        .iter()
        .flat_map(|(_, events)| to(events, 1))
        .filter_map(|event| match event {
            WorldEvent::BlockDamaged {
                pos,
                amount,
                power: 500,
                ..
            } => Some((*pos, *amount)),
            _ => None,
        })
        .collect();
    let amount = |[x, y, z]: [i32; 3]| {
        let d = distance(at, [x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5]);
        ((1.0 - (1.0 / 3.0f32) * d) * 600.0) as u32
    };
    for [x, y, z] in [[2, 33, 0], [2, 31, 0], [2, 30, 0], [3, 31, 0], [1, 31, 0]] {
        let taken = worn.get(&BlockPos::new(x, y, z)).copied();
        assert_eq!(taken, Some(amount([x, y, z])), "{x} {y} {z} of {worn:?}");
    }
    for [x, y, z] in [[2, 29, 0], [4, 31, 0], [0, 31, 0]] {
        assert!(amount([x, y, z]) > 0, "{x} {y} {z}");
        assert!(
            !worn.contains_key(&BlockPos::new(x, y, z)),
            "{x} {y} {z} of {worn:?}"
        );
    }
}

/// A fuse on the mob side takes every player's hit within its clamp, and its death is no kill.
#[test]
fn a_fuse_on_the_mob_side_takes_every_players_hits_within_its_clamp_and_its_death_is_no_kill() {
    const IDOL: &str = "abilities/test/idol";
    const FRIEND: &str = "abilities/test/friend_fuse";
    const TIMER: &str = "abilities/test/idol_trigger";
    const LIT: &str = "abilities/test/idol_spawn_explosion";
    const BURST: &str = "abilities/test/idol_explosion";
    const MOB_BLAST: &str = "abilities/test/mob_blast";
    let held = |at: usize, class: &str, component: u64, detail: EffectDetail| InlineEffect {
        class: class.to_owned(),
        effects: Vec::new(),
        prefab: Some(Box::new(effect(
            &format!("{IDOL}#{at}"),
            component,
            -1.0,
            &[],
            detail,
        ))),
    };
    let applies = |effect: &str, by_holder: bool| Applies {
        effect: prefab_key(effect),
        by_holder,
        ..Applies::default()
    };
    let dying = EffectDetail::Trigger(Trigger {
        on_death: true,
        ..hearing(applies(LIT, true))
    });
    let timed = EffectDetail::Periodic(Periodic {
        applies: applies(TIMER, false),
        period: 1.0,
        always: true,
        at_once: false,
    });
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 2.0;
    stats[crate::combat::INCOMING_DAMAGE] = 1.0;
    let idol = Prefab {
        path: prefab_key(IDOL),
        health: Some(-1.0),
        clamp: Some(libretrv_content::tables::HitClamp {
            share: -1.0,
            most: 1,
            least: 0,
        }),
        team: Some(2),
        stats: Some(stats),
        lifetime: Some(20.0),
        rigid_body: Some(RigidBody {
            mask: 208,
            group: 4,
            aabb: None,
            capsule: Some(BodyCapsule {
                radius: 0.5,
                height: 0.5,
            }),
            parts: Vec::new(),
        }),
        at_spawn: Some(AtSpawn {
            inline: vec![
                held(0, "combateventeffectspawner", 0x12C, dying),
                held(1, "periodiceffectspawner", 0x13C, timed),
            ],
            effects: Vec::new(),
        }),
        ..Prefab::default()
    };
    let friend = Prefab {
        path: prefab_key(FRIEND),
        team: Some(1),
        ..idol.clone()
    };
    let mut start = hit(0, "");
    start.hit.health_share = 100.0;
    let damage = DamageOverTime {
        start,
        ..over_time()
    };
    let timer = effect(
        TIMER,
        0x138,
        0.1,
        &[],
        EffectDetail::Damage(Box::new(damage)),
    );
    let lit = effect(
        LIT,
        0x11A,
        -1.0,
        &[],
        EffectDetail::Spawn(SpawnPrefabs {
            place: BASIC_PLACE.into(),
            prefabs: vec![prefab_key(BURST)],
            flags: [true, true, true, false, false, false],
            ..SpawnPrefabs::default()
        }),
    );
    let mut shot = bullet(0.25, "");
    if let Some(flight) = &mut shot.projectile {
        (flight.hit.hit.fuel_type, flight.hit.hit.fuel_amount) = (1, 1.0);
    }
    let prefabs = vec![
        shot,
        idol,
        friend,
        timer,
        lit,
        blast(BURST, 3.0, 10),
        blast(MOB_BLAST, 2.0, 10),
    ];
    let fuel = libretrv_content::tables::FuelDef {
        max: 6.0,
        mode: libretrv_content::tables::FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let fuels = libretrv_content::tables::FuelDefs::from_defs([(1, fuel)]);
    let mut rig = Rig::with_content(vec![shooter(30.0, 1.0)], prefabs, |content| {
        content.with_fuels(fuels)
    });
    let (alice, bob) = (rig.join(1), rig.join(2));
    let mob = rig.mob_at(testmob(), 2.5, 4.5);
    rig.place(1, 0.5, 2.5);
    rig.place(2, 0.5, -1.5);
    let ground = |x: f32, z: f32| [x, GROUND, z];
    let mut timeline = Vec::new();
    let mut spawned = Vec::new();
    for (path, x, z) in [
        (IDOL, 0.5, 4.5),
        (IDOL, 0.5, -4.5),
        (IDOL, 6.5, -6.5),
        (FRIEND, -2.5, 2.5),
        // Nearer the mob than either player, out of the first one's blast.
        (IDOL, 4.5, 5.5),
    ] {
        let events = rig.spawn(EntitySpawn::new(path, ground(x, z), alice), 0);
        spawned.push(born(&events)[0].clone());
        timeline.push((0, events));
    }
    let [a, b, c, d, e] = [0, 1, 2, 3, 4].map(|k| spawned[k].entity);
    // Each shows its prefab's team, the mob side's 2 and the team-1 fuse's 1.
    let teams: Vec<i64> = spawned.iter().map(|view| view.team).collect();
    assert_eq!(teams, [2, 2, 2, 1, 2]);
    let up = |x: f32, z: f32| [x, GROUND + 0.5, z];
    timeline.push((0, rig.fire(alice, up(0.5, 3.0), [0.0, 0.0, 1.0], 1, 0)));
    timeline.push((0, rig.fire(alice, up(0.0, 2.5), [-1.0, 0.0, 0.0], 2, 0)));
    timeline.push((0, rig.fire(bob, up(0.5, -2.0), [0.0, 0.0, -1.0], 1, 0)));
    // Bob stands by the first idol for its blast.
    rig.place(2, -0.5, 4.5);
    timeline.push((40, rig.tick(40)));
    timeline.push((80, rig.fire(alice, up(0.5, 3.0), [0.0, 0.0, 1.0], 3, 80)));
    for ms in (120..=160).step_by(40) {
        timeline.push((ms, rig.tick(ms)));
    }
    let over_b = EntitySpawn::new(MOB_BLAST, ground(0.5, -4.5), mob);
    timeline.push((200, rig.spawn(over_b, 200)));
    for ms in (240..=2200).step_by(40) {
        timeline.push((ms, rig.tick(ms)));
    }
    let told = |ms: u64| {
        let events = timeline.iter().filter(move |(at, _)| *at == ms);
        events.flat_map(|(_, events)| to(events, 1))
    };
    let hits_on = |fuse: EntityId| -> Vec<(u64, EntityId, f64, bool)> {
        let all = timeline
            .iter()
            .flat_map(|(ms, events)| to(events, 1).into_iter().map(move |event| (*ms, event)));
        all.filter_map(|(ms, event)| match event {
            WorldEvent::MobHit {
                mob,
                attacker,
                health_after,
                died,
                creature: false,
                ..
            } if *mob == fuse => Some((ms, *attacker, *health_after, *died)),
            _ => None,
        })
        .collect()
    };
    // The thrower's bullets take 1 of its 2 each, and at the second it dies, no creature; the
    // other player's takes 1; the mob's blast takes nothing, and the timer the last.
    assert_eq!(hits_on(a), [(0, alice, 1.0, false), (80, alice, 0.0, true)]);
    assert_eq!(
        hits_on(b),
        [(40, bob, 1.0, false), (1000, NO_CASTER, 0.0, true)]
    );
    // Left alone, its timer takes 1 a period: it goes at its second, not its first.
    assert_eq!(
        hits_on(c),
        [(1000, NO_CASTER, 1.0, false), (2000, NO_CASTER, 0.0, true)]
    );
    assert_eq!(hits_on(e), hits_on(c));
    // A team-1 fuse lets the bullet by and goes at its timer's first period.
    assert_eq!(hits_on(d), [(1000, NO_CASTER, 0.0, true)]);
    // Each landing filled its shooter's fuel.
    let fuel_of = |who: EntityId| -> Vec<(u64, f32)> {
        let all = timeline
            .iter()
            .flat_map(|(ms, events)| to(events, 1).into_iter().map(move |event| (*ms, event)));
        all.filter_map(|(ms, event)| match event {
            WorldEvent::FuelChanged {
                entity,
                kind: 1,
                new,
                ..
            } if *entity == who => Some((ms, *new)),
            _ => None,
        })
        .collect()
    };
    assert_eq!(fuel_of(alice), [(0, 1.0), (80, 2.0)]);
    assert_eq!(fuel_of(bob), [(40, 1.0)]);
    // A tick after its death its explosion, the thrower's, hits the mob and neither player.
    let burst = timeline.iter().flat_map(|(_, events)| born(events));
    let burst: Vec<_> = burst
        .filter(|view| view.prefab == prefab_key(BURST))
        .collect();
    let first = burst.first().expect("no explosion");
    assert_eq!((first.caster, first.parent), (alice, Some(a)));
    let blasted: Vec<&WorldEvent> = told(160).collect();
    assert!(
        blasted
            .iter()
            .any(|event| matches!(event, WorldEvent::MobHit { mob: hit, .. } if *hit == mob)),
        "{blasted:?}"
    );
    let all: Vec<&WorldEvent> = (timeline.iter())
        .flat_map(|(_, events)| to(events, 1))
        .collect();
    let hurt = |event: &&WorldEvent| match event {
        WorldEvent::PlayerHurt { attacker, .. } => *attacker != mob,
        _ => false,
    };
    assert!(!all.iter().any(hurt), "{all:?}");
    // The mob passes the idol beside it: it swings at the players alone.
    let swings: Vec<EntityId> = (all.iter())
        .filter_map(|event| match event {
            WorldEvent::MobAttack {
                mob: by, target, ..
            } if *by == mob => Some(*target),
            _ => None,
        })
        .collect();
    assert!(!swings.is_empty(), "{all:?}");
    assert!(
        swings.iter().all(|target| [alice, bob].contains(target)),
        "{swings:?}"
    );
    // No death of a fuse gives experience.
    let xp = |event: &&WorldEvent| matches!(event, WorldEvent::ExperienceGained { .. });
    assert!(!all.iter().any(xp));
}

/// A fuse and minion bound to their owner's class go quietly after a switch away or a death.
#[test]
fn a_players_spawns_go_quietly_when_their_owner_leaves_their_class_or_dies() {
    use libretrv_content::tables::OwnerCheck;
    const FUSE: &str = "abilities/test/classed_fuse";
    const OTHER: &str = "abilities/test/other_fuse";
    const KEPT: &str = "abilities/test/kept_fuse";
    const MINION: &str = "abilities/test/classed_minion";
    const OTHER_MINION: &str = "abilities/test/other_minion";
    const TIMER: &str = "abilities/test/fuse_timer";
    const LIT: &str = "abilities/test/fuse_lit";
    const BURST: &str = "abilities/test/fuse_burst";
    let (knight, mage) = (3, 7);
    let check = |class: Option<i64>| {
        Some(OwnerCheck {
            range: 0.0,
            class,
            with_owner: true,
        })
    };
    let held = |path: &str, at: usize, class: &str, component: u64, detail| InlineEffect {
        class: class.to_owned(),
        effects: Vec::new(),
        prefab: Some(Box::new(effect(
            &format!("{path}#{at}"),
            component,
            -1.0,
            &[],
            detail,
        ))),
    };
    let applies = |effect: &str, by_holder| Applies {
        effect: prefab_key(effect),
        by_holder,
        ..Applies::default()
    };
    let fuse = |path: &str, class: Option<i64>| {
        let dying = EffectDetail::Trigger(Trigger {
            on_death: true,
            ..hearing(applies(LIT, true))
        });
        let timed = EffectDetail::Periodic(Periodic {
            applies: applies(TIMER, false),
            period: 10.0,
            always: true,
            at_once: false,
        });
        let mut stats = vec![0.0; STAT_COUNT];
        stats[2] = 2.0;
        Prefab {
            path: prefab_key(path),
            health: Some(-1.0),
            team: Some(1),
            stats: Some(stats),
            lifetime: Some(20.0),
            owner_check: check(class),
            at_spawn: Some(AtSpawn {
                inline: vec![
                    held(path, 0, "combateventeffectspawner", 0x12C, dying),
                    held(path, 1, "periodiceffectspawner", 0x13C, timed),
                ],
                effects: Vec::new(),
            }),
            ..Prefab::default()
        }
    };
    let minion = |path: &str, class| Prefab {
        path: prefab_key(path),
        lifetime: Some(20.0),
        owner_check: check(Some(class)),
        ..chicken()
    };
    let lit = effect(
        LIT,
        0x11A,
        -1.0,
        &[],
        EffectDetail::Spawn(SpawnPrefabs {
            place: BASIC_PLACE.into(),
            prefabs: vec![prefab_key(BURST)],
            flags: [true, true, true, false, false, false],
            ..SpawnPrefabs::default()
        }),
    );
    let prefabs = vec![
        fuse(FUSE, Some(knight)),
        fuse(OTHER, Some(mage)),
        fuse(KEPT, None),
        minion(MINION, knight),
        minion(OTHER_MINION, mage),
        bare(TIMER, 1.0),
        lit,
        blast(BURST, 3.0, 10),
    ];
    let class = |id: &str| ClassInfo {
        id: id.into(),
        display_key: None,
        display_name: None,
        is_variant: false,
    };
    let classes = ClassCatalog::from_classes(&[class("knight"), class("mage")]).unwrap();
    let mut rig = Rig::with_content(Vec::new(), prefabs, |mut content| {
        content.classes = classes;
        content
    });
    let ids: Vec<crate::ClassId> = rig
        .registry
        .content()
        .classes
        .iter()
        .map(|c| c.id)
        .collect();
    rig.registry
        .set_class_blocks(ids.iter().copied().zip([3, 7]).collect());
    let alice = rig.join(1);
    let at = [0.5, GROUND, 4.5];
    let mut timeline = Vec::new();
    let spawn = |rig: &mut Rig, timeline: &mut Vec<_>, path: &str, ms| {
        let events = rig.spawn(EntitySpawn::new(path, at, alice), ms);
        let fuse = born(&events).first().map(|view| view.entity);
        let entity = fuse.or(sown(&events).first().map(|view| view.entity));
        timeline.push((ms, events));
        entity
    };
    let fuse = spawn(&mut rig, &mut timeline, FUSE, 0);
    let kept = spawn(&mut rig, &mut timeline, KEPT, 0);
    let mine = spawn(&mut rig, &mut timeline, MINION, 0);
    for ms in (40..=80).step_by(40) {
        timeline.push((ms, rig.tick(ms)));
    }
    rig.registry
        .switch_class(&mut rig.store, SessionId(1), ids[1])
        .unwrap();
    for ms in (120..=160).step_by(40) {
        timeline.push((ms, rig.tick(ms)));
    }
    // After the switch the knight's are refused at their birth, the mage's born.
    let refused = spawn(&mut rig, &mut timeline, FUSE, 180);
    let other = spawn(&mut rig, &mut timeline, OTHER, 180);
    let theirs = spawn(&mut rig, &mut timeline, OTHER_MINION, 180);
    for ms in (200..=280).step_by(40) {
        timeline.push((ms, rig.tick(ms)));
    }
    // Two spikes past the hit window: the first saved, the second a death.
    for ms in [300, 700] {
        let spiked = rig.outside(ms, |instance, now| instance.sim.spiked(alice, 100.0, now));
        timeline.push((ms, spiked));
    }
    for ms in (720..=1200).step_by(40) {
        timeline.push((ms, rig.tick(ms)));
    }
    let all = || {
        timeline
            .iter()
            .flat_map(|(ms, events)| to(events, 1).into_iter().map(move |e| (*ms, e)))
    };
    let died =
        all().find(|(_, e)| matches!(e, WorldEvent::PlayerDied { victim, .. } if *victim == alice));
    assert_eq!(died.map(|(ms, _)| ms), Some(700));
    assert_eq!(refused, None);
    let gone: Vec<(u64, EntityId)> = all()
        .filter_map(|(ms, event)| match event {
            WorldEvent::AbilityEntityGone { entity, .. } => Some((ms, *entity)),
            _ => None,
        })
        .collect();
    let [fuse, mine, other, theirs] = [fuse, mine, other, theirs].map(Option::unwrap);
    assert_eq!(
        gone,
        [(120, fuse), (120, mine), (720, other), (720, theirs)]
    );
    assert!(kept.is_some());
    // Removals, not deaths: no hit kills them, no explosion is born, no kill is credited.
    let quiet = |event: &WorldEvent| match event {
        WorldEvent::MobHit { died, .. } => *died,
        WorldEvent::AbilityEntitySpawned(view) => view.prefab == prefab_key(BURST),
        WorldEvent::ExperienceGained { .. } => true,
        _ => false,
    };
    assert!(!all().any(|(_, event)| quiet(event)));
}

/// A body at `path` tagged `tags`: health 1 and no brain, an inline 0x12C applying `dying` at its
/// death, and a 30 s life.
fn body_of(path: &str, dying: &str, tags: &[&str]) -> Prefab {
    let trigger = EffectDetail::Trigger(Trigger {
        on_death: true,
        ..hearing(by_holder(dying))
    });
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 1.0;
    stats[crate::combat::INCOMING_DAMAGE] = 1.0;
    let death = effect(&format!("{path}#0"), 0x12C, -1.0, &[], trigger);
    Prefab {
        path: prefab_key(path),
        tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
        health: Some(-1.0),
        stats: Some(stats),
        lifetime: Some(30.0),
        at_spawn: Some(AtSpawn {
            inline: vec![InlineEffect {
                class: "combateventeffectspawner".to_owned(),
                effects: Vec::new(),
                prefab: Some(Box::new(death)),
            }],
            effects: Vec::new(),
        }),
        ..Prefab::default()
    }
}

/// A body stands with its health, a mob's blast passing it, and dies of a drain alone.
#[test]
fn a_body_stands_with_its_health_and_dies_of_a_drain_alone() {
    const BODY: &str = "abilities/test/crystal";
    const LIT: &str = "abilities/test/crystal_spawn_explosion";
    const BURST: &str = "abilities/test/crystal_explosion";
    const POP: &str = "abilities/test/crystal_pop";
    const MOB_BLAST: &str = "abilities/test/mob_blast";
    let body = body_of(BODY, LIT, &[]);
    let lit = effect(
        LIT,
        0x11A,
        -1.0,
        &[],
        EffectDetail::Spawn(SpawnPrefabs {
            place: BASIC_PLACE.into(),
            prefabs: vec![prefab_key(BURST)],
            flags: [true, true, true, false, false, false],
            ..SpawnPrefabs::default()
        }),
    );
    let drain = Drain {
        period: 1.0,
        health_share: 1.0,
        ..Drain::default()
    };
    let pop = effect(POP, 0x25E, 0.1, &[], EffectDetail::Drain(drain));
    let mut bomb = icicle();
    bomb.path = prefab_key(BOMB);
    bomb.gravity = Some(0.0);
    if let Some(spawner) = &mut bomb.spawner {
        spawner.prefab = prefab_key(BODY);
    }
    let prefabs = vec![
        bomb,
        body,
        lit,
        pop,
        blast(BURST, 3.0, 10),
        blast(MOB_BLAST, 2.0, 10),
    ];
    let mut rig = Rig::new(vec![thrower_of(10.0, -20.0)], prefabs);
    let alice = rig.join(1);
    let mob = rig.mobs(1, standing_mob(), 1)[0];
    rig.wall(&[[2, 29, 0], [4, 31, 0], [0, 31, 0], [2, 33, 0]]);
    let aim = ([1.0, 33.5, 0.5], [4.0, -3.0, 0.0]);
    let thrown = rig.outside(0, |instance, now| {
        instance.fire(shot(alice, THROWER, 7, aim, now), now)
    });
    let left = rig.spawn(EntitySpawn::new(BODY, [6.5, GROUND, 6.5], alice), 0);
    let left = born(&left)[0].entity;
    let mut timeline = vec![(0, thrown)];
    for ms in (40..=160).step_by(40) {
        timeline.push((ms, rig.tick(ms)));
    }
    // It stands where the bomb rests, at its MaxHealth.
    let view = timeline.iter().flat_map(|(_, events)| born(events));
    let view = view.into_iter().find(|v| v.prefab == prefab_key(BODY));
    let crystal = view.expect("no body").clone();
    assert!(near(crystal.position[0], 2.411_24), "{crystal:?}");
    assert_eq!((crystal.caster, crystal.health), (alice, Some(1.0)));
    let over = EntitySpawn::new(MOB_BLAST, crystal.position, mob);
    timeline.push((200, rig.spawn(over, 200)));
    for ms in (240..=360).step_by(40) {
        timeline.push((ms, rig.tick(ms)));
    }
    let popped = rig.outside(400, |instance, now| {
        instance.apply_effect((crystal.entity, NO_CASTER, None), POP, Via::Applier, now)
    });
    timeline.push((400, popped));
    for ms in (440..=560).step_by(40).chain([29_960, 30_040, 30_080]) {
        timeline.push((ms, rig.tick(ms)));
    }
    let all = || {
        (timeline.iter()).flat_map(|(ms, events)| to(events, 1).into_iter().map(move |e| (*ms, e)))
    };
    let hits: Vec<(u64, EntityId, EntityId, bool, bool)> = all()
        .filter_map(|(ms, event)| match event {
            WorldEvent::MobHit {
                mob: hit,
                attacker,
                died,
                creature,
                ..
            } if [crystal.entity, left].contains(hit) => {
                Some((ms, *hit, *attacker, *died, *creature))
            }
            _ => None,
        })
        .collect();
    assert_eq!(hits, [(400, crystal.entity, NO_CASTER, true, false)]);
    let bursts: Vec<(u64, EntityId, Option<EntityId>, [f32; 3])> = all()
        .filter_map(|(ms, event)| match event {
            WorldEvent::AbilityEntitySpawned(v) if v.prefab == prefab_key(BURST) => {
                Some((ms, v.caster, v.parent, v.position))
            }
            _ => None,
        })
        .collect();
    let burst = (440, alice, Some(crystal.entity), crystal.position);
    assert_eq!(bursts, [burst]);
    let gone: Vec<(u64, EntityId)> = all()
        .filter_map(|(ms, event)| match event {
            WorldEvent::AbilityEntityGone { entity, .. } => Some((ms, *entity)),
            _ => None,
        })
        .filter(|(_, entity)| [crystal.entity, left].contains(entity))
        .collect();
    assert_eq!(gone, [(480, crystal.entity), (30_040, left)]);
}

/// A finder of type 39 finds its caster's own body, whose aura casts as its owner.
#[test]
fn a_finder_of_type_39_finds_its_casters_body_whose_aura_casts_as_its_owner() {
    use libretrv_content::tables::{CHUNK_ENTITY, HAS_TAG, TagOwner};
    let path = |name: &str| prefab_key(&format!("abilities/test/bd5_{name}"));
    let pulse = |effect: &str, period| Pulse {
        applies: Applies {
            effect: path(effect),
            by_holder: true,
            ..Applies::default()
        },
        period,
        ..still_pulse()
    };
    let bodies = |types: Vec<i64>| Finder {
        types,
        filter: Filter::Class {
            name: HAS_TAG.to_owned(),
            tag: "t".to_owned(),
            owner: TagOwner::Searcher,
        },
        ..finder_of(-1, 25.0, &[], NONE)
    };
    let found = |name: &str, duration, applies, period, finder| Prefab {
        finder: Some(finder),
        ..effect(
            &path(name),
            0x108,
            duration,
            &[],
            EffectDetail::Pulse(pulse(applies, period)),
        )
    };
    let prefabs = vec![
        found(
            "find",
            0.1,
            "aura",
            100.0,
            Box::new(bodies(vec![CHUNK_ENTITY])),
        ),
        found("find_44", 0.1, "aura", 100.0, Box::new(bodies(vec![44]))),
        found(
            "aura",
            2.0,
            "buff",
            1.0,
            Box::new(finder_of(-1, 5.0, &[FRIENDLY], NONE)),
        ),
        refreshable(bare(&path("buff"), 30.0)),
        body_of(&path("body"), &path("dying"), &["t"]),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let [alice, bob, carol, dave] = [1, 2, 3, 4].map(|session| rig.join(session));
    for (session, x) in [(1, 0.5), (2, 8.5), (3, 2.5), (4, -10.5)] {
        rig.place(session, x, 0.5);
    }
    let mut body = |owner, x| {
        let events = rig.spawn(
            EntitySpawn::new(&path("body"), [x, GROUND, 0.5], owner),
            100,
        );
        born(&events)[0].entity
    };
    body(alice, 4.5);
    body(dave, -6.5);
    let mut events = Vec::new();
    for (ms, name) in [(200, "find_44"), (280, "aura"), (360, "find")] {
        let applied = rig.outside(ms, |instance, now| {
            let ask = (alice, alice, None);
            instance.sim.apply(ask, &path(name), Via::Applier, now)
        });
        events.push((ms, applied.events));
        events.push((ms + 40, rig.tick(ms + 40)));
    }
    for ms in (440..=2_400).step_by(40) {
        events.push((ms, rig.tick(ms)));
    }
    let buff = path("buff");
    let told = (events.iter()).flat_map(|(ms, events)| to(events, 1).into_iter().map(|e| (*ms, e)));
    let (mut added, mut buffs) = (Vec::new(), BTreeMap::new());
    let mut refreshed = BTreeSet::new();
    for (ms, event) in told {
        match event {
            WorldEvent::EffectAdded {
                holder,
                effect,
                prefab,
                caster,
                ..
            } if *prefab == buff => {
                added.push((ms, *holder, *caster));
                buffs.insert(*effect, *holder);
            }
            WorldEvent::EffectRefreshed { effect, .. } => {
                refreshed.extend(buffs.get(effect).copied());
            }
            _ => {}
        }
    }
    // Carol of Alice's own aura; then Alice and Bob of b's, Carol's copy refreshed; never Dave.
    let want = [(280, carol, alice), (360, alice, alice), (360, bob, alice)];
    assert_eq!(added, want);
    assert!(
        refreshed.contains(&carol) && !refreshed.contains(&dave),
        "{refreshed:?}"
    );
}

/// An inline spawn list of `effects` at `index` of `holder`, read as the 0x5C it is: `held`
/// ends its children with it, `to_owner` puts them on its holder's owner.
fn spawn_list(
    holder: &str,
    index: usize,
    effects: &[&str],
    held: bool,
    to_owner: bool,
) -> InlineEffect {
    let effects: Vec<String> = effects.iter().map(|path| prefab_key(path)).collect();
    let list = EffectDetail::Apply(ApplyEffects {
        effects: effects.clone(),
        held,
        ends_children: held,
        to_owner,
        ..ApplyEffects::default()
    });
    let path = format!("{holder}#{index}");
    InlineEffect {
        class: "spawneffectseffect".to_owned(),
        effects,
        prefab: Some(Box::new(effect(&path, 0x5C, -1.0, &[], list))),
    }
}

/// An inline spawn list lands as its flags say, and its child's end elsewhere is told.
#[test]
fn an_inline_spawn_list_lands_as_its_flags_say_and_its_childs_end_elsewhere_is_told() {
    let path = |name: &str| prefab_key(&format!("abilities/test/bd6_{name}"));
    let (body, swap, mark) = (path("body"), path("swap"), path("mark"));
    let mut crystal = body_of(&body, &path("dying"), &[]);
    if let Some(at_spawn) = &mut crystal.at_spawn {
        at_spawn
            .inline
            .push(spawn_list(&body, 1, &[&swap], true, true));
    }
    let pair = Swap {
        from: prefab_key("abilities/test/bd6_throw"),
        to: prefab_key("abilities/test/bd6_pop"),
    };
    let swapping = EffectDetail::Swap(vec![pair.clone()]);
    let at_spawn = AtSpawn {
        inline: vec![spawn_list(IMPACT, 0, &[&mark, BLAST_SPAWNER], false, false)],
        effects: Vec::new(),
    };
    let prefabs = vec![
        crystal,
        effect(&swap, SWAP_COMPONENT, -1.0, &[], swapping),
        impact(0.2, Some(at_spawn)),
        bare(&mark, 5.0),
        spawner(BLAST_SPAWNER, BLAST, &[]),
        blast(BLAST, 3.2, 100),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    let birth = rig.spawn(EntitySpawn::new(&body, [4.5, GROUND, 0.5], alice), 0);
    let [b] = born(&birth)[..] else {
        panic!("{birth:?}");
    };
    assert!(b.effects.is_empty(), "{b:?}");
    let added = adds(&to(&birth, 1));
    assert_eq!(added, [(alice, swap.as_str())]);
    assert_eq!(rig.registry.swaps(SessionId(1)), [pair]);
    let b = b.entity;
    let mut removed = Vec::new();
    for ms in (40..=29_960).step_by(29_920).chain([30_040, 30_080]) {
        let events = rig.tick(ms);
        removed.extend(to(&events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::EffectRemoved { holder, .. } => Some((ms, *holder)),
            WorldEvent::AbilityEntityGone { entity, .. } if *entity == b => Some((ms, b)),
            _ => None,
        }));
    }
    assert_eq!(removed, [(30_040, alice), (30_040, b)]);
    assert!(rig.registry.swaps(SessionId(1)).is_empty());
    // A one-shot list on the impact's holder lands once, cast by the thrower, and the blast it
    // spawns hits as hers.
    rig.join(2);
    let mob = rig.mob_at(still_mob(), 0.5, 5.5);
    let birth = rig.spawn(EntitySpawn::new(IMPACT, [0.5, GROUND, 3.5], alice), 30_100);
    let [entity, _blast] = born(&birth)[..] else {
        panic!("{birth:?}");
    };
    let held: Vec<(&str, EntityId, EntityId)> = (entity.effects.iter())
        .map(|held| (held.prefab.as_str(), held.caster, held.from))
        .collect();
    assert_eq!(held, [(mark.as_str(), alice, entity.entity)]);
    let after = rig.tick(30_140);
    let hits: Vec<(EntityId, EntityId)> = (to(&birth, 1).into_iter().chain(to(&after, 1)))
        .filter_map(|event| match event {
            WorldEvent::MobHit { mob, attacker, .. } => Some((*mob, *attacker)),
            _ => None,
        })
        .collect();
    assert_eq!(hits, [(mob, alice)]);
}

/// A forward capsule and its offset turn with the explosion.
#[test]
fn an_explosions_forward_capsule_and_offset_turn_with_its_yaw() {
    let mut boom = blast(BLAST, 0.5, 100);
    if let Some(explosion) = &mut boom.explosion {
        explosion.hit.hit.power = Some(500);
        explosion.hit.hit.block_damage = 600;
        explosion.offset = [0.0, 0.0, 1.0];
        explosion.shape = Some(MeleeShape::Lengthwise {
            radius: 0.5,
            length: 4.0,
        });
    }
    let mut rig = Rig::new(vec![], vec![boom]);
    let alice = rig.join(1);
    rig.wall(&[[2, 40, 0], [3, 40, 0], [0, 40, 0], [1, 40, 2]]);
    // Facing +x, the segment runs from x 2.5 on: R 3 reaches the first two; behind it, or off to
    // its side where an unturned one would lie, nothing is taken.
    let mut spawn = EntitySpawn::new(BLAST, [1.5, 40.5, 0.5], alice);
    spawn.yaw = Some(std::f32::consts::FRAC_PI_2);
    rig.spawn(spawn, 40);
    let told = rig.tick(80);
    let worn: BTreeMap<BlockPos, u32> = to(&told, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::BlockDamaged {
                pos,
                amount,
                power: 500,
                ..
            } => Some((*pos, *amount)),
            _ => None,
        })
        .collect();
    let falloff = |d: f32| ((1.0 - (1.0 / 3.0f32) * d) * 600.0) as u32;
    assert_eq!(
        worn,
        BTreeMap::from([
            (BlockPos::new(2, 40, 0), falloff(1.0)),
            (BlockPos::new(3, 40, 0), falloff(2.0)),
        ])
    );
}

/// An explosion meets its targets about its position plus its offset, turned with it.
#[test]
fn an_explosions_offset_turns_with_its_yaw_and_moves_what_it_hits() {
    let mut boom = blast(BLAST, 1.0, 100);
    if let Some(explosion) = &mut boom.explosion {
        explosion.offset = [0.0, 0.0, 4.0];
    }
    let mut rig = Rig::new(vec![], vec![boom]);
    let alice = rig.join(1);
    rig.join(2);
    let seed = MobSeed::new("testmob", Data::builtin(), 1000.0);
    // At its position, where the unturned offset lies, and where the turned one does.
    let [_, _, ahead] =
        [(1.5, 0.5), (1.5, 4.5), (5.5, 0.5)].map(|(x, z)| rig.mob_at(seed.clone(), x, z));
    let mut spawn = EntitySpawn::new(BLAST, [1.5, GROUND, 0.5], alice);
    spawn.yaw = Some(std::f32::consts::FRAC_PI_2);
    rig.spawn(spawn, 40);
    assert_eq!(mobs_hit(&rig.tick(80)), [ahead]);
}

#[test]
fn a_throw_flies_at_f1_along_the_aim_lifted_21_8_degrees_falls_by_f2_and_its_explosion_wears_the_ground()
 {
    let mut rig = bomb_rig(10.0, -20.0, None);
    let alice = rig.join(1);
    // Aimed 36.87° down along +x; a throw leaves the class's bone, not the origin sent.
    let aim = [4.0, -3.0, 0.0];
    let mut events = rig.outside(0, |instance, now| {
        instance.fire(shot(alice, THROWER, 7, ([1.0, 33.5, 0.5], aim), now), now)
    });
    let told = to(&events, 1);
    let [
        WorldEvent::BulletFired {
            owner,
            draw: 7,
            prefab,
            origin,
            velocity,
            ..
        },
    ] = told[..]
    else {
        panic!("{told:?}");
    };
    let velocity = *velocity;
    // From the default bone 0.5 up and 0.75 ahead at f1, its pitch the aim's + atan 0.4 and its
    // yaw the aim's.
    let pitch = |way: [f32; 3]| way[1].atan2(way[0].hypot(way[2])).to_degrees();
    assert_eq!(
        (*owner, prefab.as_str(), *origin),
        (alice, prefab_key(BOMB).as_str(), [1.25, GROUND + 0.5, 0.5])
    );
    assert!(
        near(distance([0.0; 3], velocity), 10.0) && velocity[2] == 0.0,
        "{velocity:?}"
    );
    assert!(
        near(pitch(velocity) - pitch(aim), 21.801_41),
        "{velocity:?}"
    );
    // f2's −20 brings it onto the ground's top 0.1203 s on, at x 2.411; its prefab's 0 would take
    // it on to x 3.11. It explodes there, and at the next tick the blast wears the cell below.
    for ms in (40..=280).step_by(40) {
        events.extend(rig.tick(ms));
    }
    let blasts: Vec<[f32; 3]> = born(&events)
        .iter()
        .filter(|view| view.prefab == prefab_key(BOMB_BLAST))
        .map(|view| view.position)
        .collect();
    let [at] = blasts[..] else {
        panic!("{events:?}");
    };
    assert!(
        near(at[0], 2.411_24) && near(at[1], GROUND) && at[2] == 0.5,
        "{at:?}"
    );
    let below = BlockPos::new(2, 31, 0);
    let worn = to(&events, 1).into_iter().any(|event| {
        matches!(event, WorldEvent::BlockDamaged { pos, power: 500, hitter, .. }
            if *pos == below && *hitter == alice)
    });
    assert!(worn, "{events:?}");
}

#[test]
fn a_throw_leaves_the_class_bone_turned_to_the_aim_at_the_players_scale_out_of_a_wall() {
    // A bomb's f1 36 and f2 −46; the default bone (0, 1.0, 1.5) at the player's 0.5.
    let mut rig = bomb_rig(36.0, -46.0, None);
    rig.join(1);
    // The player moves to `feet` at `velocity` at `moved` ms and throws along `aim` at `thrown`.
    let throw = |rig: &mut Rig, (feet, velocity): ([f32; 3], [f32; 3]), aim, (moved, thrown)| {
        let ([x, y, z], session, facing) = (feet, SessionId(1), Rotation::default());
        let (spot, at, registry) = (Position::new(x, y, z), rig.at(moved), &mut rig.registry);
        let moved = registry.move_player_at(session, spot, facing, velocity, at);
        moved.unwrap();
        let owner = rig.registry.player(session).unwrap().entity;
        let fire = |instance: &mut Instance, now| {
            instance.fire(shot(owner, THROWER, thrown, ([0.0; 3], aim), now), now)
        };
        let events = rig.outside(thrown, fire);
        let origin = match to(&events, 1)[..] {
            [WorldEvent::BulletFired { origin, .. }, ..] => *origin,
            ref told => panic!("{told:?}"),
        };
        (origin, events)
    };
    // A 3-block pillar 3.5 blocks ahead, aimed 18.2° up at its top block: the bomb meets that
    // block's face, where from the feet + 1.0 it passed over.
    rig.wall(&[[4, 32, 0], [4, 33, 0], [4, 34, 0]]);
    let still = [0.0; 3];
    let pillar = ([0.5, GROUND, 0.5], still);
    let (origin, mut events) = throw(&mut rig, pillar, [1.0, 0.328, 0.0], (0, 100));
    assert_eq!(origin, [1.25, GROUND + 0.5, 0.5]);
    for ms in (140..=500).step_by(40) {
        events.extend(rig.tick(ms));
    }
    let blasts: Vec<[f32; 3]> = born(&events)
        .iter()
        .filter(|view| view.prefab == prefab_key(BOMB_BLAST))
        .map(|view| view.position)
        .collect();
    let [at] = blasts[..] else {
        panic!("{events:?}");
    };
    assert!((3.9..=4.0).contains(&at[0]), "{at:?}");
    assert!((GROUND + 2.0..GROUND + 3.0).contains(&at[1]), "{at:?}");
    // The rig's throws 1 and 4, from the client's own feet: standing in the open,
    // and standing 0.35 from a stone face at x 36, which pulls the origin back as far as the
    // bone went in. Then a made-up walk at 4 blocks a second, its feet carried on 0.1 s.
    rig.wall(&[[36, 86, -9]]);
    let heading = |degrees: f32| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        [sin, -0.2, cos]
    };
    let walking = ([0.5, 85.001, 0.5], [4.0, 0.0, 0.0]);
    #[rustfmt::skip]
    let cases = [
        ((1000, 1100), ([0.5, 85.001, 0.5], still), -32.40, [0.0981, 85.501, 1.1332]),
        ((1500, 1600), ([35.6535, 86.0007, -8.2908], still), 104.04, [35.6428, 86.5007, -8.3775]),
        ((2000, 2100), walking, 0.0, [0.9, 85.501, 1.25]),
    ];
    for (times, moved, degrees, expected) in cases {
        let (origin, _) = throw(&mut rig, moved, heading(degrees), times);
        assert!(distance(origin, expected) < 2e-4, "{origin:?} {expected:?}");
    }
    // The lancer's bone: its release pose standing, as the rig's throw 8 (ψ 42.48°) left; its
    // rest pose walking, carried 0.1 s on, and 0.1 s back for a move that came after the throw.
    let lancer = ThrowPoint {
        rest: [0.0, 1.0, 1.5],
        release: [-0.456, 1.921, -0.664],
    };
    let mut rig = bomb_rig(36.0, -46.0, Some(lancer));
    rig.join(1);
    #[rustfmt::skip]
    let cases = [
        ((1000, 1100), ([0.5, 85.001, 0.5], still), [0.1076, 85.9615, 0.4091]),
        ((1500, 1600), walking, [1.4065, 85.501, 1.0531]),
        ((2100, 2000), walking, [0.6065, 85.501, 1.0531]),
    ];
    for (times, moved, expected) in cases {
        let (origin, _) = throw(&mut rig, moved, heading(42.48), times);
        assert!(distance(origin, expected) < 2e-4, "{origin:?} {expected:?}");
    }
}

// heals

/// The tag of the healing bullet and of a plant's, which Mini Bloom's trigger hears.
const BASIC_TAG: &str = "test_basic";

/// [`BULLET`] whose f17 heals a friend by 6 % of its most and puts [`MARK`] on it.
fn mending_bullet() -> Prefab {
    let mut mending = bullet(0.25, "");
    mending.tags = vec![BASIC_TAG.into()];
    if let Some(projectile) = &mut mending.projectile {
        projectile.heal = HealingParameters {
            health_share: 0.06,
            on_target: prefab_key(MARK),
            ..HealingParameters::default()
        };
    }
    mending
}

/// The heals among `events` to session 1: (healed, healer, amount).
fn heals(events: &[Outgoing]) -> Vec<(EntityId, EntityId, f64)> {
    to(events, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::Healed {
                target,
                healer,
                amount,
                ..
            } => Some((*target, *healer, *amount)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_healing_bullet_passes_a_hurt_friend_heals_it_once_up_to_its_most_and_hits_the_mob_behind() {
    let mut rig = Rig::new(
        vec![shooter(30.0, 1.0)],
        vec![mending_bullet(), bare(MARK, 0.1)],
    );
    let (alice, bob) = (rig.join(1), rig.join(2));
    let mob = rig.mob(1);
    rig.place(2, 1.8, 0.5);
    // In a PvP world each shoots the other for 100, then they are friends again.
    rig.pvp();
    let from = |x| [x, 33.2, 0.5];
    rig.fire(bob, from(1.8), [-1.0, 0.0, 0.0], 1, 0);
    rig.fire(alice, from(0.5), [1.0, 0.0, 0.0], 2, 0);
    let world = rig.world;
    rig.registry
        .set_pvp(&mut rig.store, ADMIN, world, false, None)
        .unwrap();
    let most = rig.registry.player_health(SessionId(2)).unwrap().max;
    let share = f64::from(0.06f32) * most;
    assert!(rig.registry.player_health(SessionId(1)).unwrap().now < most);
    // Alice's next shot leaves inside her own body and meets Bob's at its birth: the mark, then
    // 6 % of his most, never her own; it flies on to the mob, which it hits at the next tick.
    let shot = rig.fire(alice, from(0.5), [1.0, 0.0, 0.0], 3, 100);
    let told = to(&shot, 1);
    let mark = told
        .iter()
        .position(|event| matches!(event, WorldEvent::EffectAdded { holder, map: EffectMap::F0, caster, .. } if *holder == bob && *caster == alice))
        .unwrap();
    assert!(matches!(told[mark + 1], WorldEvent::Healed { target, .. } if *target == bob));
    assert_eq!(heals(&shot), [(bob, alice, share)]);
    assert!(mobs_hit(&shot).is_empty());
    assert_eq!(mobs_hit(&rig.tick(140)), [mob]);
    // The next heals Bob up to his most, and the one after that heals nothing.
    let second = rig.fire(alice, from(0.5), [1.0, 0.0, 0.0], 4, 300);
    assert_eq!(heals(&second), [(bob, alice, 100.0 - share)]);
    let health = rig.registry.player_health(SessionId(2)).unwrap();
    assert_eq!(health.now, health.max);
    assert!(heals(&rig.fire(alice, from(0.5), [1.0, 0.0, 0.0], 5, 500)).is_empty());
}

// minions

const SEEDLING: &str = "item/test/seedling";
const SEED: &str = "abilities/test/seed";
const SEEDLING_PLANT: &str = "abilities/test/plant";
const PLANT_TIMER: &str = "abilities/test/plant_timer";
const PLANT_SPLIT: &str = "abilities/test/plant_split";
const PLANT_HEAL: &str = "abilities/test/plant_heal";
const PLANT_GROWTH: &str = "abilities/test/plant_growth";

/// A rig whose thrower's seed grows [`SEEDLING_PLANT`], a self-healing turret, beside [`shooter`]'s
/// [`mending_bullet`].
fn plant_rig() -> Rig {
    garden(|_| Vec::new(), |content| content)
}

/// [`plant_rig`] with its plant changed by `change`, which gives the prefabs it adds, and its
/// content by `content`.
fn garden(
    change: impl FnOnce(&mut Prefab) -> Vec<Prefab>,
    content: impl FnOnce(WorldContent) -> WorldContent,
) -> Rig {
    let thrower = AbilityUse {
        path: prefab_key(SEEDLING),
        components: vec![THROWER_USE],
        kind: UseKind::Thrower(Thrower {
            bullet: prefab_key(SEED),
            speed: 10.0,
            gravity: -20.0,
            consumes: false,
            slow: 0.5,
            cost: 60.0,
            predicted: true,
            cooldown: 0.0,
            fuel: 0.0,
            field_22: false,
            masks: [Vec::new(), Vec::new()],
            charges: 1,
            charge: None,
        }),
        ..AbilityUse::default()
    };
    let mut seed = icicle();
    seed.path = prefab_key(SEED);
    if let Some(spawner) = &mut seed.spawner {
        spawner.prefab = prefab_key(SEEDLING_PLANT);
    }
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 100.0;
    let mut plant = Prefab {
        path: prefab_key(SEEDLING_PLANT),
        kind: 0x58,
        components: vec![
            0x02, 0x0A, 0x0E, 0x16, 0x2A, 0x2E, 0x56, 0x140, 0x142, 0x162, 0xDE,
        ],
        scale: Some(0.15),
        health: Some(1.0),
        stats: Some(stats),
        bounds: Some([0.5; 3]),
        rigid_body: Some(RigidBody {
            mask: 208,
            group: 4,
            aabb: None,
            capsule: Some(BodyCapsule {
                radius: 1.0,
                height: 1.0,
            }),
            parts: Vec::new(),
        }),
        behaviour: Some(Behaviour {
            class: "turret".into(),
            ..Behaviour::DEFAULT
        }),
        slots: Some(16),
        sequences: vec![Sequence {
            abilities: vec!["abilities/test/plant_shoot".into()],
            weight: 1,
            condition: None,
        }],
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: vec![prefab_key(PLANT_TIMER), prefab_key(PLANT_GROWTH)],
        }),
        lifetime: Some(45.0),
        area_cap: Some(AreaCap {
            count: 3,
            radius: 10.0,
            same_owner: true,
            tag: String::new(),
            raised: Vec::new(),
        }),
        ..Prefab::default()
    };
    let more = change(&mut plant);
    let timer = EffectDetail::Periodic(Periodic {
        applies: by_holder(PLANT_SPLIT),
        period: 0.33,
        always: true,
        at_once: false,
    });
    let split = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(PLANT_HEAL)],
        field_7: Vec::new(),
        held: false,
        ends_children: false,
        to_owner: false,
        ends_at_begin: false,
        delay: 0.0,
        icon: String::new(),
    });
    let heal = EffectDetail::Heal {
        heal: HealingParameters {
            health_share: 0.2,
            ..HealingParameters::default()
        },
        resets_save: false,
    };
    let growth = EffectDetail::Scale(GrowthScale {
        scale: [1.0, 3.0],
        share: [0.0, 1.0],
        factor: 1.0,
    });
    let shoot = Prefab {
        path: prefab_key(PLANT_SHOOT),
        components: vec![0xBA],
        brain_use: Some("Shoot".into()),
        shooter: Some(Box::new(Shooter {
            speed: 25.0,
            life: 0.7,
            bullets: vec![prefab_key(PLANT_BULLET)],
            ..Shooter::default()
        })),
        ..Prefab::default()
    };
    let mut prefabs = vec![
        seed,
        plant,
        effect(PLANT_TIMER, 0x13C, -1.0, &[], timer),
        effect(PLANT_SPLIT, 0x5C, f32::MIN, &[], split),
        effect(PLANT_HEAL, 0x1D6, 0.1, &[], heal),
        effect(PLANT_GROWTH, 0x2BC, -1.0, &[], growth),
        shoot,
        Prefab {
            tags: vec![BASIC_TAG.into()],
            ..projectile(PLANT_BULLET, 0x40F, None, hit(100, ""), 0.0)
        },
        mending_bullet(),
        bare(MARK, 0.1),
    ];
    prefabs.extend(more);
    // The throw begins on the engine: its whole chain is listed, beside [`shooter`].
    let listed = AbilityUses::from_uses([thrower.clone(), shooter(30.0, 1.0)])
        .with_readiness(&Prefabs::from_prefabs(prefabs.clone()));
    assert!(listed.engine_ready(SEEDLING));
    Rig::with_content(vec![thrower], prefabs, |world| {
        content(world.with_abilities(listed))
    })
}

/// `session`'s player, moved to `x`, throws a seed along `aim` at `ms`.
fn sow(rig: &mut Rig, session: u64, x: f32, aim: [f32; 3], ms: u64) -> Vec<Outgoing> {
    rig.place(session, x, 0.5);
    let owner = rig.registry.player(SessionId(session)).unwrap().entity;
    let aim = ([x, 33.5, 0.5], aim);
    rig.outside(ms, |instance, now| {
        instance.fire(shot(owner, SEEDLING, ms, aim, now), now)
    })
}

/// The minions born among `events` to session 1.
fn sown(events: &[Outgoing]) -> Vec<&MinionView> {
    to(events, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::MinionSpawned(view) => Some(view),
            _ => None,
        })
        .collect()
}

#[test]
fn a_seeds_plant_stands_on_the_ground_grows_to_full_by_itself_and_a_fourth_of_one_owner_takes_the_oldest()
 {
    let mut rig = plant_rig();
    let (alice, bob) = (rig.join(1), rig.join(2));
    let down = [0.0, -1.0, 0.0];
    let mut ticks: Vec<(u64, Vec<Outgoing>)> = vec![(0, sow(&mut rig, 2, 4.5, down, 0))];
    // Alice's hits the side of a wall 0.74 above the ground.
    rig.wall(&[[0, 32, 2], [0, 33, 2], [0, 34, 2]]);
    ticks[0].1.extend(sow(&mut rig, 1, 0.5, [0.0, 0.0, 1.0], 0));
    for ms in (40..=2_000).step_by(40) {
        ticks.push((ms, rig.tick(ms)));
    }
    let (born, plant) = ticks
        .iter()
        .find_map(|(ms, events)| {
            let view = sown(events).into_iter().find(|view| view.owner == alice)?;
            Some((*ms, view.clone()))
        })
        .unwrap();
    // Below where its seed rests, 0.001 above the ground block's top; its slot 0 its brain's
    // ability.
    let [x, y, z] = plant.position;
    assert!(
        near(x, 0.5) && y == GROUND + 0.001 && near(z, 1.999),
        "{y} {z}"
    );
    assert_eq!(plant.items[0].1, "abilities/test/plant_shoot");
    // A client seed's plant names no spawner in its 0x0C f2.
    assert_eq!(plant.parent, None);
    let id = plant.entity;
    // Activated at the next tick.
    let activated: Vec<u64> = ticks
        .iter()
        .filter(|(_, events)| {
            to(events, 1).iter().any(
                |event| matches!(event, WorldEvent::MinionActivated { minion } if *minion == id),
            )
        })
        .map(|(ms, _)| ms - born)
        .collect();
    assert_eq!(activated, [40]);
    // Its own timer heals it every 0.36 s from 1 of 100 to full at the fifth, each heal's entry in
    // 0x102 f1, and each heal grows it: 0.15 × (1 + 2 × its health share).
    let mut heals = Vec::new();
    let mut scales = Vec::new();
    for (ms, events) in &ticks {
        for event in to(events, 1) {
            match event {
                WorldEvent::Healed {
                    target,
                    healer,
                    amount,
                    ..
                } if *target == id => heals.push((ms - born, *healer, amount.round())),
                WorldEvent::EffectAdded {
                    holder,
                    map,
                    prefab,
                    ..
                } if *holder == id && *prefab == prefab_key(PLANT_HEAL) => {
                    assert_eq!(*map, EffectMap::F1);
                }
                WorldEvent::Scaled {
                    entity,
                    scale,
                    capsule,
                    bounds,
                } if *entity == id => scales.push((*scale, *capsule, *bounds)),
                _ => {}
            }
        }
    }
    let heal = |after, amount| (after, alice, amount);
    assert_eq!(
        heals,
        [
            heal(360, 20.0),
            heal(720, 20.0),
            heal(1_080, 20.0),
            heal(1_440, 20.0),
            heal(1_800, 19.0)
        ]
    );
    let grown: Vec<f32> = scales.iter().map(|(scale, _, _)| *scale).collect();
    let expected = [0.213, 0.273, 0.333, 0.393, 0.45];
    assert!(
        grown.len() == 5 && grown.iter().zip(expected).all(|(a, b)| near(*a, b)),
        "{grown:?}"
    );
    assert_eq!(scales[4].1, Some([3.0, 6.0]));
    assert_eq!(scales[4].2, Some([1.5; 3]));
    // Three more of Alice's beside it: the third of them takes her first away; Bob's stays.
    let mut later = Vec::new();
    for (k, x) in [2.5f32, 6.5, 8.5].into_iter().enumerate() {
        let ms = 2_000 + 200 * k as u64;
        later.extend(sow(&mut rig, 1, x, down, ms));
        later.extend(rig.tick(ms + 40));
        later.extend(rig.tick(ms + 80));
    }
    let all: Vec<Outgoing> = ticks
        .into_iter()
        .flat_map(|(_, events)| events)
        .chain(later.iter().cloned())
        .collect();
    let owners: Vec<EntityId> = sown(&all).iter().map(|view| view.owner).collect();
    assert_eq!(owners, [bob, alice, alice, alice, alice]);
    let plants: Vec<EntityId> = sown(&all).iter().map(|view| view.entity).collect();
    let removed: Vec<EntityId> = gone(&later)
        .into_iter()
        .map(|(entity, _)| entity)
        .filter(|entity| plants.contains(entity))
        .collect();
    assert_eq!(removed, [id]);
}

#[test]
fn a_healing_bullet_heals_its_casters_own_plant_in_a_pvp_world_or_not_and_never_anothers() {
    use libretrv_content::tables::{Intercept, InterceptEntry};

    // The plant's intercept (0x1B4, mode 1) turns the bullet's mark into a heal of 22 % of its
    // most, which lands before the bullet's own 6 % (OBSERVED 12 of 12).
    const CATCH: &str = "abilities/test/plant_catch";
    const BOOST: &str = "abilities/test/plant_boost";
    let mut rig = garden(
        |plant| {
            if let Some(at_spawn) = &mut plant.at_spawn {
                at_spawn.effects.push(prefab_key(CATCH));
            }
            let catch = EffectDetail::Intercept(Intercept {
                mode: 1,
                removes: false,
                own_caster: false,
                entries: vec![InterceptEntry {
                    into: prefab_key(BOOST),
                    intercepts: vec![prefab_key(MARK)],
                }],
                cast: true,
                sourced: false,
            });
            let boost = EffectDetail::Heal {
                heal: HealingParameters {
                    health_share: 0.22,
                    ..HealingParameters::default()
                },
                resets_save: false,
            };
            vec![
                effect(CATCH, 0x1B4, -1.0, &[], catch),
                effect(BOOST, 0x1D6, 0.1, &[], boost),
            ]
        },
        |content| content,
    );
    let (alice, bob) = (rig.join(1), rig.join(2));
    let mut events = sow(&mut rig, 1, 4.5, [0.0, -1.0, 0.0], 0);
    let mut ms = 0;
    while sown(&events).is_empty() {
        ms += 40;
        events = rig.tick(ms);
    }
    let plant = sown(&events)[0].entity;
    rig.place(1, 0.5, 0.5);
    rig.place(2, 8.5, 0.5);
    // Each shoots through Alice's plant, born at 1 of 100, which stands between them, before its
    // timer's first heal: with PvP off, then on.
    let mut healed = Vec::new();
    for round in 0..2u64 {
        let start = ms + 160 * round;
        if round == 1 {
            rig.pvp();
        }
        let mut events = rig.fire(alice, [0.5, 32.5, 0.5], [1.0, 0.0, 0.0], 1 + round, start);
        events.extend(rig.fire(bob, [8.5, 32.5, 0.5], [-1.0, 0.0, 0.0], 1 + round, start));
        for at in (start + 40..start + 160).step_by(40) {
            events.extend(rig.tick(at));
        }
        let mut on_plant = heals(&events);
        on_plant.retain(|(target, ..)| *target == plant);
        healed.push(on_plant);
    }
    // 22 then 6 of its 100 each time from Alice's, nothing from Bob's.
    let (boost, share) = (f64::from(0.22f32) * 100.0, f64::from(0.06f32) * 100.0);
    let alices = [(plant, alice, boost), (plant, alice, share)];
    assert_eq!(healed, [alices, alices]);
}

#[test]
fn a_seed_throw_slows_its_thrower_until_it_throws_spends_its_cost_there_and_plants_where_it_lands()
{
    const ITEM: u64 = 9_000;
    let mut rig = plant_rig();
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[MAX_ENERGY] = 120.0;
        seed.base_stats[ENERGY_REGEN] = 0.0;
        seed
    });
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let begin = |counter| begin(ITEM, counter, SEEDLING);
    let throw = |counter| AbilityInput::Throw {
        item: ITEM,
        counter,
        direction: [0.0, -1.0, 0.0],
        container: 0,
    };
    let stats = |events: &[Outgoing], session| -> Vec<StatChange> {
        to(events, session)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::StatsChanged { player, change } if *player == alice => {
                    Some(change.clone())
                }
                _ => None,
            })
            .collect()
    };
    let energy = |events: &[Outgoing], session| -> Vec<i32> {
        to(events, session)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::EnergySet { energy, .. } => Some(*energy),
                _ => None,
            })
            .collect()
    };
    // Her begin slows her, MovementSpeed × f10 from the item, and both players are told.
    let events = rig.input(1, 0, begin(1));
    let slowed = stats(&events, 1);
    let [StatChange { added, .. }] = &slowed[..] else {
        panic!("{events:?}");
    };
    let [(key, slow)] = &added[..] else {
        panic!("{added:?}");
    };
    let shape = (slow.stat, slow.op, slow.amount, slow.flags);
    assert_eq!((shape, slow.label.as_str()), ((8, 4, 0.5, 0x33), "thrown"));
    let sheet = &rig.registry.player(SessionId(1)).unwrap().stats;
    assert_eq!(sheet.source_of(*key), Some(Source::Cast(ITEM)));
    assert_eq!(stats(&events, 2), slowed);
    // Her throw spends 60 of her 120 and takes the slow off as the seed flies, in one input's
    // events: one frame on the wire.
    let mut events = rig.input(1, 80, throw(1));
    assert_eq!((energy(&events, 1), energy(&events, 2)), (vec![60], vec![]));
    for session in [1, 2] {
        let changes = stats(&events, session);
        assert!(
            matches!(&changes[..], [change] if change.removed == [*key] && change.added.is_empty()),
            "{changes:?}"
        );
    }
    let seed = to(&events, 1)
        .into_iter()
        .find_map(|event| match event {
            WorldEvent::BulletFired { bullet, .. } => Some(*bullet),
            _ => None,
        })
        .unwrap();
    for ms in (120..=600).step_by(40) {
        events.extend(rig.tick(ms));
    }
    // Its plant stands where it lands.
    let landed = gone(&events)
        .into_iter()
        .find_map(|(entity, at)| (entity == seed).then_some(at))
        .unwrap();
    let plants = sown(&events);
    let [plant] = &plants[..] else {
        panic!("{plants:?}");
    };
    let [x, y, z] = plant.position;
    assert!(
        near(x, landed[0]) && y == GROUND + 0.001 && near(z, landed[2]),
        "{:?} {landed:?}",
        plant.position
    );
    // A begin with 60 left spends all of it; one at none is refused at its deadline, unslowed.
    rig.input(1, 640, begin(2));
    let events = rig.input(1, 700, throw(2));
    assert_eq!(energy(&events, 1), [0]);
    let mut events = rig.input(1, 720, begin(3));
    assert!(stats(&events, 1).is_empty());
    for ms in (760..=960).step_by(40) {
        events.extend(rig.tick(ms));
    }
    let cancelled = WorldEvent::InteractionCancelled {
        player: alice,
        counter: 3,
        to: crate::abilities::CancelTo::Owner,
    };
    assert!(to(&events, 1).contains(&&cancelled), "{events:?}");
}

// the turret

const PLANT_SHOOT: &str = "abilities/test/plant_shoot";
const PLANT_BULLET: &str = "abilities/test/plant_bullet";
const PLANT_FULL: &str = "abilities/test/plant_full";
const PLANT_FULL_SPAWNER: &str = "abilities/test/plant_full_spawner";
const PLANT_LIFE: &str = "abilities/test/plant_life";
const FULL_TAG: &str = "test_fullheal";
const PLANT_TAG: &str = "test_plant";

/// [`plant_rig`]'s plant made a turret tagged [`PLANT_TAG`], which shoots volleys once full.
fn turret_rig() -> Rig {
    turret_garden(Vec::new(), Vec::new())
}

/// [`turret_rig`] with the prefabs `more` and the abilities `uses` beside.
fn turret_garden(more: Vec<Prefab>, uses: Vec<AbilityUse>) -> Rig {
    let held = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(PLANT_LIFE)],
        field_7: Vec::new(),
        held: true,
        ends_children: false,
        to_owner: false,
        ends_at_begin: false,
        delay: 0.0,
        icon: String::new(),
    });
    let mut spawner = effect(PLANT_FULL_SPAWNER, 0x5C, f32::MIN, &[], held);
    spawner.tags = vec![FULL_TAG.into()];
    let life = Prefab {
        path: prefab_key(PLANT_LIFE),
        components: vec![0x220],
        sets_removal: Some(5.5),
        ..Prefab::default()
    };
    let volley = |time| ShotEvent {
        time,
        origin: [0.0, 1.0, 2.0],
    };
    let times = ShotTimes {
        duration: 1.5,
        interruptible: None,
        shots: vec![volley(0.6), volley(1.0)],
        sides: false,
    };
    garden(
        |plant| {
            // Its factors at 1, as every plant's.
            if let Some(stats) = &mut plant.stats {
                for stat in [11, 12, 24, 27] {
                    stats[stat] = 1.0;
                }
            }
            plant.behaviour = Some(Behaviour {
                class: "turret".into(),
                reach: 12.0,
                give_up: 2.0,
                ..Behaviour::DEFAULT
            });
            plant.action_time = Some(6.0);
            plant.tags = vec![PLANT_TAG.into()];
            plant.sequences[0].condition = Some(Condition::Tags(vec![FULL_TAG.into()]));
            if let Some(at_spawn) = &mut plant.at_spawn {
                at_spawn.effects.push(prefab_key(PLANT_FULL));
            }
            let full = full_trigger(PLANT_FULL, PLANT_FULL_SPAWNER);
            [vec![full, spawner, life], more].concat()
        },
        |mut content| {
            let plant = (SEEDLING_PLANT.to_owned(), PLANT_SHOOT.to_owned());
            content.shots = [(plant, times)].into_iter().collect();
            let uses = content.abilities.iter().cloned().chain(uses);
            content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
            content
        },
    )
}

/// A plant's full trigger at `path`, which puts `spawner` on it once a heal fills it.
fn full_trigger(path: &str, spawner: &str) -> Prefab {
    let trigger = Trigger {
        on_healed: true,
        health_share: 1.0,
        ..hearing(by_holder(spawner))
    };
    effect(path, 0x12C, -1.0, &[], EffectDetail::Trigger(trigger))
}

/// A player's turret's bullet wears no block; its owner's, or a mob's turret's, wears the wall.
#[test]
fn a_players_turrets_bullet_wears_no_block_but_its_owners_a_mobs_turrets_and_a_mobs_own_do() {
    const MATE_BULLET: &str = "abilities/test/mate_bullet";
    let mut mate = projectile(MATE_BULLET, 0x40F, None, hit(100, ""), 0.0);
    if let Some(projectile) = &mut mate.projectile {
        (projectile.hit.hit.power, projectile.hit.hit.block_damage) = (Some(500), 50);
    }
    let mut rig = turret_garden(vec![mate], Vec::new());
    let alice = rig.join(1);
    let mob = rig.mob(1);
    let plant = |rig: &mut Rig, caster, z| {
        let spawn = EntitySpawn::new(SEEDLING_PLANT, [-6.5, GROUND, z], caster);
        sown(&rig.spawn(spawn, 0))[0].entity
    };
    let (own, mobs) = (plant(&mut rig, alice, -10.5), plant(&mut rig, mob, -14.5));
    // Each bullet flies along +x at its own row of the wall at x 4.
    let rows = [
        (own, None, 10),
        (alice, None, 13),
        (mobs, None, 16),
        (alice, Some(own), 19),
    ];
    rig.wall(&rows.map(|(_, _, z)| [4, 33, z]));
    rig.wall(&[[4, 33, 22]]);
    let mut events = Vec::new();
    let bullet = |caster, parent, z: i32| EntitySpawn {
        parent,
        velocity: [25.0, 0.0, 0.0],
        life: Some(1.0),
        ..EntitySpawn::new(MATE_BULLET, [1.5, 33.5, z as f32 + 0.5], caster)
    };
    for (caster, parent, z) in rows {
        events.extend(rig.spawn(bullet(caster, parent, z), 0));
    }
    // A mob's own bullet, which carries its swing (`Sim::mob_shot`), wears as its mob.
    let swing = Some(hit(100, "").hit);
    events.extend(rig.spawn(
        EntitySpawn {
            swing,
            ..bullet(mob, None, 22)
        },
        0,
    ));
    for ms in (40..=200).step_by(40) {
        events.extend(rig.tick(ms));
    }
    let worn: BTreeMap<i32, EntityId> = to(&events, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::BlockDamaged { pos, hitter, .. } => Some((pos.z, *hitter)),
            _ => None,
        })
        .collect();
    let want = BTreeMap::from([(13, alice), (16, mob), (22, mob)]);
    assert_eq!(worn, want, "{events:?}");
}

/// A turret never shoots while its `Shoot` gate finds no line to its target (FACT `FUN_140700920`).
#[test]
fn a_players_turret_holds_its_shot_while_a_wall_stands_between_it_and_its_target() {
    let mut rig = turret_rig();
    let (alice, _) = (rig.join(1), rig.join(2));
    let mob = rig.mob_at(testmob(), 0.5, 60.5);
    let plant = |rig: &mut Rig, caster, x| {
        let spawn = EntitySpawn::new(SEEDLING_PLANT, [x, GROUND, 0.5], caster);
        sown(&rig.spawn(spawn, 0))[0].entity
    };
    let (own, theirs) = (plant(&mut rig, alice, 0.5), plant(&mut rig, mob, 6.5));
    rig.place(1, 0.5, 30.5);
    let wall: Vec<[i32; 3]> = (-2..=2)
        .flat_map(|z| (32..35).map(move |y| [3, y, z]))
        .collect();
    rig.wall(&wall);
    let used = |rig: &mut Rig, span: std::ops::Range<u64>| {
        let told: Vec<_> = (span.step_by(40)).flat_map(|ms| rig.tick(ms)).collect();
        let told = to(&told, 1);
        let target = WorldEvent::MinionTargeted {
            minion: own,
            target: Some(theirs),
        };
        let uses = told.iter().filter(
            |event| matches!(event, WorldEvent::MinionUsed { minion, .. } if *minion == own),
        );
        (told.contains(&&target), uses.count())
    };
    // Full from 1.8 s, it tries every 1.5 s, and goes 5.5 s after full.
    assert_eq!(used(&mut rig, 40..4_000), (true, 0), "behind the wall");
    for &[x, y, z] in &wall {
        let cleared = rig
            .registry
            .edit_block(SessionId(1), BlockPos::new(x, y, z), Block::Air);
        cleared.unwrap();
    }
    assert_eq!(used(&mut rig, 4_000..7_000).1, 1, "in the open");
}

/// A player's turret shoots down at the middle of a mob's turret's 0x2A box.
#[test]
fn a_players_turret_shoots_at_the_middle_of_a_mobs_turret() {
    let mut rig = turret_rig();
    let (alice, _) = (rig.join(1), rig.join(2));
    let mob = rig.mob_at(testmob(), 0.5, 60.5);
    let plant = |rig: &mut Rig, caster, at| {
        let spawn = EntitySpawn::new(SEEDLING_PLANT, at, caster);
        sown(&rig.spawn(spawn, 0))[0].entity
    };
    let own = plant(&mut rig, alice, [0.5, GROUND, 0.5]);
    let middle = [6.5, GROUND + 0.25, 0.5];
    plant(&mut rig, mob, [6.5, GROUND, 0.5]);
    rig.place(1, 0.5, 30.5);
    let mut events = Vec::new();
    for ms in (40..=8_000).step_by(40) {
        events.extend(rig.tick(ms));
    }
    let shot = to(&events, 1).into_iter().find_map(|event| match *event {
        WorldEvent::BulletFired {
            owner,
            origin,
            velocity,
            ..
        } if owner == own => Some((origin, velocity)),
        _ => None,
    });
    let (origin, velocity) = shot.expect("Alice's turret shoots");
    // How near its line comes to the middle.
    let d: [f32; 3] = std::array::from_fn(|k| middle[k] - origin[k]);
    let dot = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f32>();
    let along = dot(d, velocity) / dot(velocity, velocity);
    let off: f32 = (0..3).map(|k| (d[k] - velocity[k] * along).powi(2)).sum();
    assert!(along > 0.0 && off.sqrt() < 0.01, "{origin:?} {velocity:?}");
}

#[test]
fn a_full_turret_fires_one_burst_at_the_mob_in_reach_and_one_with_none_fires_nothing_both_going_5_5_s_after_full()
 {
    let mut rig = turret_rig();
    let (alice, _) = (rig.join(1), rig.join(2));
    let mob = rig.mob_at(testmob(), 8.5, 0.5);
    let down = [0.0, -1.0, 0.0];
    // Alice's plant stands 8 from the mob, Bob's 22; both players go far from it, which stays.
    let mut ticks: Vec<(u64, Vec<Outgoing>)> = vec![(0, sow(&mut rig, 1, 0.5, down, 0))];
    ticks[0].1.extend(sow(&mut rig, 2, 30.5, down, 0));
    rig.place(1, 0.5, 60.5);
    rig.place(2, 30.5, 60.5);
    for ms in (40..=8_000).step_by(40) {
        ticks.push((ms, rig.tick(ms)));
    }
    let plants: Vec<(u64, EntityId)> = ticks
        .iter()
        .flat_map(|(ms, events)| sown(events).into_iter().map(|view| (*ms, view.entity)))
        .collect();
    let [(born, near), (later, far)] = plants[..] else {
        panic!("{plants:?}");
    };
    assert_eq!(born, later);
    // What each plant's brain did, by when after its birth.
    let did = |plant: EntityId| -> Vec<(u64, String)> {
        let mut did = Vec::new();
        for (ms, events) in &ticks {
            for event in to(events, 1) {
                let what = match event {
                    WorldEvent::MinionTargeted { minion, target } if *minion == plant => {
                        format!("target {:?}", target.map(|target| target == mob))
                    }
                    WorldEvent::MinionUsed { minion, slot } if *minion == plant => {
                        format!("use {slot}")
                    }
                    WorldEvent::BulletFired { owner, .. } if *owner == plant => "bullet".into(),
                    WorldEvent::MobHit {
                        mob: hit,
                        attacker,
                        owner,
                        ..
                    } if *attacker == plant && *hit == mob && *owner == Some(alice) => "hit".into(),
                    WorldEvent::AbilityEntityGone { entity, .. } if *entity == plant => {
                        "gone".into()
                    }
                    _ => continue,
                };
                did.push((ms - born, what));
            }
        }
        did
    };
    // The near one takes the mob at its first think; full at 1.80 s, it shoots at its first try
    // past full, a quarter of 6 s after the last; its two volleys hit the mob as Alice's minion's.
    let near_did = did(near);
    let at = |what: &str| -> Vec<u64> {
        near_did
            .iter()
            .filter(|(_, did)| did == what)
            .map(|(after, _)| *after)
            .collect()
    };
    assert_eq!(at("target Some(true)"), [80], "{near_did:?}");
    assert_eq!(at("use 0"), [3_120]);
    assert_eq!(at("bullet"), [3_720, 3_720, 4_120, 4_120]);
    assert_eq!(at("hit").len(), 4, "{near_did:?}");
    // Both go 5.5 s after the full trigger, at the tick after the heal to full.
    assert_eq!(at("gone"), [7_360]);
    assert_eq!(did(far), [(7_360, "gone".to_owned())]);
}

/// A mob's standing cast is shown, after the mob, to a player who comes into the mob's sight after
/// the cast's birth, told gone before the mob when the mob leaves that sight, and shown again.
#[test]
fn a_mobs_standing_cast_is_shown_with_the_mob_to_a_player_who_comes_into_its_sight_later() {
    const PATCH: &str = "abilities/test/burn_patch";
    let patch = Prefab {
        path: prefab_key(PATCH),
        components: vec![0x2E, 0x142],
        lifetime: Some(30.0),
        ..Prefab::default()
    };
    let mut rig = Rig::new(Vec::new(), vec![patch]);
    rig.join(1);
    rig.join(2);
    let mut seed = testmob();
    (seed.search, seed.ai.p_start) = (0.0, 0.0);
    let mob = rig.mob_at(seed, 0.5, 0.5);
    let [x, _, z] = rig.view().sim.ents.brain[&mob].view.position;
    let walk = |rig: &mut Rig, away: f32, ms| {
        rig.place(2, x + away, z);
        rig.tick(ms)
    };
    // Bob far off when the mob lays its patch: not told of it.
    walk(&mut rig, 150.0, 40);
    let laid = rig.spawn(EntitySpawn::new(PATCH, [x, GROUND, z], mob), 60);
    let patch = to(&laid, 1)
        .into_iter()
        .find_map(|event| match event {
            WorldEvent::AbilityEntitySpawned(view) => Some(view.entity),
            _ => None,
        })
        .expect("Alice is told of the patch");
    assert!(to(&laid, 2).is_empty());
    // What Bob is told of the mob and its patch: births, then removals.
    let told = |events: &[Outgoing]| -> Vec<(&str, EntityId)> {
        to(events, 2)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::MobSpawned(view) => Some(("born", view.entity)),
                WorldEvent::AbilityEntitySpawned(view) => Some(("born", view.entity)),
                WorldEvent::AbilityEntityGone { entity, .. } => Some(("gone", *entity)),
                WorldEvent::MobRemoved { mob, .. } => Some(("gone", *mob)),
                _ => None,
            })
            .collect()
    };
    let came = [("born", mob), ("born", patch)];
    assert_eq!(told(&walk(&mut rig, 60.0, 80)), came);
    assert_eq!(
        told(&walk(&mut rig, 150.0, 120)),
        [("gone", patch), ("gone", mob)]
    );
    assert_eq!(told(&walk(&mut rig, 60.0, 160)), came);
}

/// A turret's bullet still flying when the turret goes hits as one that landed while it stood:
/// its player's minion's hit, of the turret's stats, a type-4 bolt landing too.
#[test]
fn a_turrets_bullet_in_flight_when_the_turret_goes_still_hits_as_its_players_minions() {
    const BOLT: &str = "abilities/test/plant_bolt";
    // Type 4, of its dealer's physical damage alone.
    let mut bolt = projectile(BOLT, 0x40F, None, hit(0, ""), 0.0);
    if let Some(projectile) = &mut bolt.projectile {
        let hit = &mut projectile.hit.hit;
        (hit.damage_type, hit.stat, hit.factor) = (4, PHYSICAL_DAMAGE as i64, 1.0);
    }
    let mut rig = turret_garden(vec![bolt], Vec::new());
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[PHYSICAL_DAMAGE] = 50.0;
        seed
    });
    rig.join(2);
    let mob = rig.mob_at(testmob(), 8.5, 0.5);
    // The plant takes Alice's physical damage.
    let spawn = EntitySpawn {
        inherit: Some(vec![PHYSICAL_DAMAGE as i64]),
        ..EntitySpawn::new(SEEDLING_PLANT, [0.5, GROUND, 4.5], alice)
    };
    let plant = sown(&rig.spawn(spawn, 0))[0].entity;
    rig.place(1, 0.5, 60.5);
    rig.place(2, 30.5, 60.5);
    // A bolt from the plant 3 blocks short of the mob, flying at it; with `goes` the plant goes
    // as it leaves. Its hits on the mob: amount and owner.
    let shoot = |rig: &mut Rig, ms, goes| {
        let spawn = EntitySpawn {
            velocity: [25.0, 0.0, 0.0],
            life: Some(1.0),
            ..EntitySpawn::new(BOLT, [5.5, 33.0, 0.5], plant)
        };
        let mut events = rig.spawn(spawn, ms);
        if goes {
            rig.outside(ms, |instance, _| instance.sim.despawn(plant));
        }
        for ms in (ms + 40..=ms + 200).step_by(40) {
            events.extend(rig.tick(ms));
        }
        to(&events, 1)
            .into_iter()
            .filter_map(|event| match *event {
                WorldEvent::MobHit {
                    mob: hit,
                    amount,
                    owner,
                    ..
                } if hit == mob => Some((amount, owner)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let stood = shoot(&mut rig, 40, false);
    assert_eq!(stood, [(50.0, Some(alice))]);
    assert_eq!(shoot(&mut rig, 400, true), stood);
}

/// A turret killed with its volleys due neither picks, uses nor fires while its corpse lingers.
#[test]
fn a_turret_killed_with_its_volleys_due_fires_none_of_them() {
    let mut rig = turret_rig();
    let (_, _) = (rig.join(1), rig.join(2));
    rig.mob_at(testmob(), 8.5, 0.5);
    let mut events = sow(&mut rig, 1, 0.5, [0.0, -1.0, 0.0], 0);
    rig.place(1, 0.5, 60.5);
    rig.place(2, 30.5, 60.5);
    let mut ms = 0;
    let plant = loop {
        if let Some(view) = sown(&events).first() {
            break view.entity;
        }
        ms += 40;
        events = rig.tick(ms);
    };
    // Its use is 3.12 s after its birth and its volleys 3.72 s and 4.12 s: it dies just before
    // the first volley.
    let born = ms;
    for ms in (born + 40..=born + 3_680).step_by(40) {
        rig.tick(ms);
    }
    let died = rig.outside(born + 3_680, |instance, now| {
        instance.sim.drain_minion(plant, 1e9, now)
    });
    assert!(!died.is_empty());
    let after: Vec<Outgoing> = (born + 3_720..=born + 4_400)
        .step_by(40)
        .flat_map(|ms| rig.tick(ms))
        .collect();
    let acted: Vec<&WorldEvent> = to(&after, 1)
        .into_iter()
        .filter(|event| match event {
            WorldEvent::MinionTargeted { minion, .. } | WorldEvent::MinionUsed { minion, .. } => {
                *minion == plant
            }
            WorldEvent::BulletFired { owner, .. } => *owner == plant,
            _ => false,
        })
        .collect();
    assert!(acted.is_empty(), "{acted:?}");
}

// the lasher's spin

const BULB_FULL: &str = "abilities/test/bulb_full";
const BULB_FULL_SPAWNER: &str = "abilities/test/bulb_full_spawner";
const BULB_SPIN: &str = "abilities/test/bulb_spin";
const BULB_LIFE: &str = "abilities/test/bulb_life";
const BULB_AURA: &str = "abilities/test/bulb_aura";
const BULB_LASH: &str = "abilities/test/bulb_lash";
const BULB_SNARE: &str = "abilities/test/bulb_snare";

/// [`plant_rig`]'s plant made a lasher, whose aura lashes every foe within 5 once it is full.
fn lasher_rig() -> Rig {
    let spawner = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(BULB_SPIN), prefab_key(BULB_LIFE)],
        ..ApplyEffects::default()
    });
    let spin = EffectDetail::Animation(PlayAnimation {
        mode: GRAPH_MODE,
        state: "spin".into(),
    });
    let life = Prefab {
        path: prefab_key(BULB_LIFE),
        components: vec![0x220],
        sets_removal: Some(5.0),
        ..Prefab::default()
    };
    let pulse = Pulse {
        applies: Applies {
            effect: prefab_key(BULB_LASH),
            by_holder: true,
            ..Applies::default()
        },
        period: 0.8,
        ..still_pulse()
    };
    let aura = Prefab {
        finder: Some(Box::new(finder_of(16, 5.0, &[HOSTILE], NONE))),
        ..refreshable(effect(
            BULB_AURA,
            0x108,
            2.0,
            &[],
            EffectDetail::Pulse(pulse),
        ))
    };
    let none = DamageParameters {
        hit: DamageInfo::DEFAULT,
        ..hit(0, "")
    };
    let lash = EffectDetail::Damage(Box::new(DamageOverTime {
        start: hit(100, BULB_SNARE),
        end: none.clone(),
        tick: none,
        ..over_time()
    }));
    let snare = EffectDetail::Stats(StatEffect {
        modifiers: Vec::new(),
        holder_is_source: false,
    });
    let clip = |duration, keys: &[f32]| Clip {
        duration,
        keys: keys.iter().map(|&at| (at, "lash".to_owned())).collect(),
        ..Clip::default()
    };
    let spins = KeyTimes {
        clips: vec![clip(0.3, &[]), clip(0.3, &[0.05])],
    };
    garden(
        |plant| {
            plant.behaviour = Some(Behaviour {
                class: "immobile".into(),
                ..Behaviour::DEFAULT
            });
            plant.text_keys = vec![TextKey {
                key: "lash".into(),
                effect: prefab_key(BULB_AURA),
            }];
            if let Some(at_spawn) = &mut plant.at_spawn {
                at_spawn.effects.push(prefab_key(BULB_FULL));
            }
            vec![
                full_trigger(BULB_FULL, BULB_FULL_SPAWNER),
                effect(BULB_FULL_SPAWNER, 0x5C, f32::MIN, &[], spawner),
                effect(BULB_SPIN, 0x2BA, f32::MIN, &[], spin),
                life,
                aura,
                effect(BULB_LASH, 0x138, 0.1, &[], lash),
                effect(BULB_SNARE, 0x110, 0.5, &[], snare),
            ]
        },
        |mut content| {
            let spin = (SEEDLING_PLANT.to_owned(), "spin".to_owned());
            content.keys = [(spin, spins)].into_iter().collect();
            content
        },
    )
}

#[test]
fn a_full_lashers_spin_puts_its_aura_on_at_its_first_key_and_each_later_key_refreshes_it_without_moving_its_lashes()
 {
    let mut rig = lasher_rig();
    let alice = rig.join(1);
    rig.join(2);
    // Mobs that stand still: three within 5 of where Alice's plant will stand, one 9 away.
    let still = MobSeed {
        boss: true,
        ..MobSeed::new("testmob", Data::builtin(), 1e9)
    };
    let near = [(3.5, 0.5), (0.5, 4.0), (-3.5, 0.5)].map(|(x, z)| rig.mob_at(still.clone(), x, z));
    let far = rig.mob_at(still, 0.5, 9.5);
    let mut ticks = vec![(0, sow(&mut rig, 1, 0.5, [0.0, -1.0, 0.0], 0))];
    rig.place(1, 0.5, 60.5);
    rig.place(2, 30.5, 60.5);
    for ms in (40..=8_000).step_by(40) {
        ticks.push((ms, rig.tick(ms)));
    }
    let (born, plant) = ticks
        .iter()
        .find_map(|(ms, events)| Some((*ms, sown(events).first()?.entity)))
        .unwrap();
    // What Alice is told, by when after the plant's birth.
    let told: Vec<(u64, &WorldEvent)> = ticks
        .iter()
        .flat_map(|(ms, events)| {
            to(events, 1)
                .into_iter()
                .map(move |event| (ms - born, event))
        })
        .collect();
    let when = |what: &dyn Fn(&WorldEvent) -> bool| -> Vec<u64> {
        told.iter()
            .filter(|(_, event)| what(event))
            .map(|(after, _)| *after)
            .collect()
    };
    let added = |path: &str, on: EntityId, into: EffectMap| {
        when(
            &|event| matches!(event, WorldEvent::EffectAdded { holder, prefab, map, .. } if *holder == on && prefab == path && *map == into),
        )
    };
    // Full at 1.80 s, its trigger at the next tick plays its spin, which goes at the tick after.
    assert_eq!(added(BULB_SPIN, plant, EffectMap::F1), [1_840]);
    let ended = when(
        &|event| matches!(event, WorldEvent::EffectRemoved { holder, map: EffectMap::F1, .. } if *holder == plant),
    );
    assert!(ended.contains(&1_880), "{ended:?}");
    // Its first key, 0.35 s into the spin, puts the aura on as a hit's f16, which lashes the three
    // near mobs at once and every 0.8 s after, each lash Alice's through her minion, with a snare.
    assert_eq!(added(BULB_AURA, plant, EffectMap::F0), [2_200]);
    let lashes = [2_200, 3_000, 3_800, 4_600, 5_400, 6_200];
    for mob in near {
        let hits = when(
            &|event| matches!(event, WorldEvent::MobHit { mob: hit, attacker, owner: Some(by), provoked: false, .. } if *hit == mob && *attacker == alice && *by == alice),
        );
        assert_eq!(hits, lashes);
        assert_eq!(added(BULB_SNARE, mob, EffectMap::F0), lashes);
    }
    assert!(
        when(&|event| matches!(event, WorldEvent::MobHit { mob, .. } if *mob == far)).is_empty()
    );
    // Each later key, every 0.3 s, refreshes the 2 s aura and moves no lash, until the plant goes
    // 5 s after its trigger.
    let refreshed = when(
        &|event| matches!(event, WorldEvent::EffectRefreshed { holder, .. } if *holder == plant),
    );
    assert_eq!(
        (&refreshed[..3], refreshed.len()),
        (&[2_520, 2_800, 3_120][..], 15)
    );
    let gone = when(
        &|event| matches!(event, WorldEvent::AbilityEntityGone { entity, .. } if *entity == plant),
    );
    assert_eq!(gone, [6_880]);
}

// Empowered Growth and the big plants

#[test]
fn empowered_growth_swaps_its_seed_until_its_end_at_20_s_and_a_big_seeds_plant_is_full_at_0_6_s() {
    // As the install's: the self-cast holds a 20 s 0x5C, told for its icon, whose 24 s swap goes
    // at its end, and the big plant's own timer heals it 20 % of its most every 0.1 s.
    const EMPOWER: &str = "abilities/test/empower";
    const BIG_SWAP: &str = "abilities/test/big_swap";
    const BIG_TIMER: &str = "abilities/test/big_timer";
    let mut rig = garden(
        |plant| {
            if let Some(at_spawn) = &mut plant.at_spawn {
                at_spawn.effects[0] = prefab_key(BIG_TIMER);
            }
            let timer = EffectDetail::Periodic(Periodic {
                applies: by_holder(PLANT_HEAL),
                period: 0.1,
                always: true,
                at_once: false,
            });
            let empower = EffectDetail::Apply(ApplyEffects {
                effects: vec![prefab_key(BIG_SWAP)],
                field_7: Vec::new(),
                held: true,
                ends_children: true,
                to_owner: false,
                ends_at_begin: false,
                delay: 0.0,
                icon: "ui/test/empower.png".into(),
            });
            let swap = EffectDetail::Swap(vec![Swap {
                from: prefab_key("item/test/small_seedling"),
                to: prefab_key(SEEDLING),
            }]);
            vec![
                effect(BIG_TIMER, 0x13C, -1.0, &[], timer),
                effect(EMPOWER, 0x5C, 20.0, &[], empower),
                effect(BIG_SWAP, SWAP_COMPONENT, 24.0, &[], swap),
            ]
        },
        |mut content| {
            let uses = content
                .abilities
                .iter()
                .cloned()
                .chain([item_burst(EMPOWER)]);
            content.abilities = AbilityUses::from_uses(uses).with_readiness(&content.prefabs);
            content
        },
    );
    let alice = rig.join(1);
    rig.join(2);
    let mut ticks = vec![(0, burst(&mut rig, 1, 0))];
    ticks[0]
        .1
        .extend(sow(&mut rig, 1, 0.5, [0.0, -1.0, 0.0], 0));
    let swapped = rig.registry.swaps(SessionId(1));
    assert_eq!(
        swapped
            .iter()
            .map(|swap| swap.to.as_str())
            .collect::<Vec<_>>(),
        [SEEDLING]
    );
    let mut last = Vec::new();
    for ms in (40..=20_080).step_by(40) {
        ticks.push((ms, rig.tick(ms)));
        if ms == 19_960 {
            last = rig.registry.swaps(SessionId(1));
        }
    }
    assert_eq!(last, swapped);
    assert!(rig.registry.swaps(SessionId(1)).is_empty());
    // Bob is told both on Alice at the cast and both gone at the first tick past 20 s.
    let when = |what: &dyn Fn(&WorldEvent) -> bool| -> Vec<u64> {
        let told = ticks
            .iter()
            .flat_map(|(ms, events)| to(events, 2).into_iter().map(move |event| (*ms, event)));
        told.filter(|(_, event)| what(event))
            .map(|(ms, _)| ms)
            .collect()
    };
    for path in [EMPOWER, BIG_SWAP] {
        let added = when(
            &|event| matches!(event, WorldEvent::EffectAdded { holder, prefab, map: EffectMap::F1, .. } if *holder == alice && *prefab == prefab_key(path)),
        );
        assert_eq!(added, [0], "{path}");
    }
    let removed = when(
        &|event| matches!(event, WorldEvent::EffectRemoved { holder, .. } if *holder == alice),
    );
    assert_eq!(removed, [20_040, 20_040]);
    // The big plant is full at its fifth heal, 0.60 s after its birth.
    let (born, plant) = ticks
        .iter()
        .find_map(|(ms, events)| Some((*ms, sown(events).first()?.entity)))
        .unwrap();
    let healed: Vec<u64> = ticks
        .iter()
        .flat_map(|(ms, events)| {
            let on_plant = heals(events)
                .into_iter()
                .filter(|(target, ..)| *target == plant);
            on_plant.map(move |_| ms - born)
        })
        .collect();
    assert_eq!(healed, [120, 240, 360, 480, 600]);
}

// Mini Bloom

const BLOOM: &str = "abilities/test/bloom";
const BLOOM_SEED: &str = "abilities/test/bloom_seed";
const FLOWER: &str = "abilities/test/flower";
const FLOWER_BLAST: &str = "abilities/test/flower_blast";

/// [`turret_garden`] with Mini Bloom's made-up chain beside, as the install's: a worn trigger that
/// throws [`BLOOM_SEED`], which grows [`FLOWER`] that bursts once full.
fn bloom_rig() -> Rig {
    use libretrv_content::tables::{
        Intercept, InterceptEntry, ItemEffects, RandomVelocity, Requirements,
    };
    let path = |name: &str| prefab_key(&format!("abilities/test/{name}"));
    // The victim of a hit tagged BASIC_TAG its wearer deals gets the seeding, at most once a
    // second.
    let throws = EffectDetail::Trigger(Trigger {
        on_dealt: true,
        dealt_tag: BASIC_TAG.into(),
        cooldown: 1.0,
        on_holder: false,
        ..hearing(Applies {
            effect: path("bloom_seeding"),
            by_holder: true,
            ..Applies::default()
        })
    });
    // The flower's death, at full too, is cast by no one.
    let mut end = full_trigger(&path("flower_end"), &path("flower_death"));
    if let Some(Component {
        detail: EffectDetail::Trigger(kills),
        ..
    }) = &mut end.effect
    {
        kills.applies.by_holder = false;
    }
    let heal = |share| EffectDetail::Heal {
        heal: HealingParameters {
            health_share: share,
            ..HealingParameters::default()
        },
        resets_save: false,
    };
    let apply = |names: &[&str]| {
        EffectDetail::Apply(ApplyEffects {
            effects: names.iter().map(|name| path(name)).collect(),
            ..ApplyEffects::default()
        })
    };
    let seeding = EffectDetail::Spawn(SpawnPrefabs {
        spawn_type: 0,
        rank: 0,
        place: "RandomVelocity".into(),
        random: Some(RandomVelocity {
            offset: [0.0, 2.0, 0.0],
            velocity: [0.0, 2.75, 1.75],
            factor: [1.0, 1.5],
            yaw: [0.0, 360.0],
        }),
        ring: None,
        prefabs: vec![prefab_key(BLOOM_SEED)],
        stats: Vec::new(),
        field_14: Vec::new(),
        flags: [true, false, true, false, false, false],
        ..SpawnPrefabs::default()
    });
    let mut seed = icicle();
    seed.path = prefab_key(BLOOM_SEED);
    if let Some(spawner) = &mut seed.spawner {
        spawner.prefab = prefab_key(FLOWER);
    }
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 100.0;
    stats[crate::combat::INCOMING_DAMAGE] = 1.0;
    let flower = Prefab {
        path: prefab_key(FLOWER),
        kind: 0x58,
        components: vec![0x02, 0x0A, 0x0E, 0x2E, 0x140, 0xDE],
        health: Some(1.0),
        stats: Some(stats),
        rigid_body: Some(RigidBody {
            mask: 208,
            group: 4,
            aabb: None,
            capsule: Some(BodyCapsule {
                radius: 0.5,
                height: 0.5,
            }),
            parts: Vec::new(),
        }),
        behaviour: Some(Behaviour {
            class: "immobile".into(),
            ..Behaviour::DEFAULT
        }),
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: ["flower_catch", "flower_full", "flower_end"]
                .map(path)
                .to_vec(),
        }),
        ..Prefab::default()
    };
    let catch = EffectDetail::Intercept(Intercept {
        mode: 1,
        removes: false,
        own_caster: false,
        entries: vec![InterceptEntry {
            into: path("flower_boost"),
            intercepts: vec![prefab_key(MARK)],
        }],
        cast: true,
        sourced: false,
    });
    let pulse = EffectDetail::Pulse(Pulse {
        applies: Applies {
            effect: path("flower_heals"),
            by_holder: true,
            ..Applies::default()
        },
        period: 1.0,
        ..still_pulse()
    });
    let aura = Prefab {
        finder: Some(Box::new(finder_of(16, 5.0, &[FRIENDLY], NONE))),
        ..effect(&path("flower_aura"), 0x108, 0.01, &[], pulse)
    };
    let whole = Prefab {
        requirements: Some(Requirements {
            conditions: vec![Condition::Tags(vec![PLANT_TAG.into()])],
            of_controller: false,
        }),
        ..effect(&path("flower_whole"), 0x1D6, 0.1, &[], heal(1.0))
    };
    let none = DamageParameters {
        hit: DamageInfo::DEFAULT,
        ..hit(0, "")
    };
    let mut death = hit(0, "");
    death.hit.health_share = 1.0;
    let death = EffectDetail::Damage(Box::new(DamageOverTime {
        start: death,
        end: none.clone(),
        tick: none,
        ..over_time()
    }));
    let burst = apply(&["flower_blasting", "flower_aura"]);
    let heals = apply(&["flower_whole", "flower_eighth"]);
    let made =
        |name: &str, kind, duration, detail| effect(&path(name), kind, duration, &[], detail);
    let prefabs = vec![
        made("bloom_trigger", 0x12C, -1.0, throws),
        made("bloom_seeding", 0x11A, f32::MIN, seeding),
        seed,
        flower,
        made("flower_catch", 0x1B4, -1.0, catch),
        made("flower_boost", 0x1D6, 0.1, heal(1.0)),
        full_trigger(&path("flower_full"), &path("flower_burst")),
        made("flower_burst", 0x5C, f32::MIN, burst),
        spawner(&path("flower_blasting"), FLOWER_BLAST, &[]),
        blast(FLOWER_BLAST, 5.0, 100),
        aura,
        made("flower_heals", 0x5C, f32::MIN, heals),
        whole,
        made("flower_eighth", 0x1D6, 0.1, heal(0.125)),
        end,
        made("flower_death", 0x138, 0.1, death),
    ];
    let worn = AbilityUse {
        path: prefab_key(BLOOM),
        components: vec![0x12A],
        kind: UseKind::ItemEffects(ItemEffects {
            effects: vec![path("bloom_trigger")],
            casts: false,
        }),
        ..AbilityUse::default()
    };
    turret_garden(prefabs, vec![worn])
}

/// When session 1 was told what `what` takes among `ticks`, each tick's time with its events.
fn when(ticks: &[(u64, Vec<Outgoing>)], what: impl Fn(&WorldEvent) -> bool) -> Vec<u64> {
    let told = ticks
        .iter()
        .flat_map(|(ms, events)| to(events, 1).into_iter().map(move |event| (*ms, event)));
    told.filter(|(_, event)| what(event))
        .map(|(ms, _)| ms)
        .collect()
}

/// A mob that stands still and never dies.
fn still_mob() -> MobSeed {
    MobSeed {
        boss: true,
        ..MobSeed::new("testmob", Data::builtin(), 1e9)
    }
}

#[test]
fn a_basic_hit_throws_a_seed_from_its_wearer_that_grows_a_flower_where_it_lands_and_a_plants_hit_throws_one_too()
 {
    let mut rig = bloom_rig();
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    rig.join(2);
    let mob = rig.mob_at(still_mob(), 8.5, 0.5);
    rig.place(2, 30.5, 60.5);
    // Alice wears Mini Bloom and sows a turret between her and the mob; her shots heal it as they
    // pass and hit the mob, at 0, 0.6 s and 4.6 s.
    let worn = vec![(7, prefab_key(BLOOM))];
    let mut ticks = vec![(
        0,
        rig.registry.wear(SessionId(1), worn, Vec::new(), rig.at(0)),
    )];
    ticks[0]
        .1
        .extend(sow(&mut rig, 1, 4.5, [0.0, -1.0, 0.0], 0));
    rig.place(1, 0.5, 0.5);
    let shoot =
        |rig: &mut Rig, draw, ms| rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], draw, ms);
    ticks[0].1.extend(shoot(&mut rig, 1, 0));
    for ms in (40..=6_000).step_by(40) {
        let mut events = rig.tick(ms);
        match ms {
            600 => events.extend(shoot(&mut rig, 2, ms)),
            4_600 => events.extend(shoot(&mut rig, 3, ms)),
            _ => {}
        }
        ticks.push((ms, events));
    }
    let hits = when(
        &ticks,
        |event| matches!(event, WorldEvent::MobHit { mob: m, attacker, .. } if *m == mob && *attacker == alice),
    );
    let plants = when(
        &ticks,
        |event| matches!(event, WorldEvent::MobHit { mob: m, owner: Some(_), .. } if *m == mob),
    );
    let seeds: Vec<(u64, &AbilityEntityView)> = ticks
        .iter()
        .flat_map(|(ms, events)| born(events).into_iter().map(move |view| (*ms, view)))
        .filter(|(_, view)| view.prefab == prefab_key(BLOOM_SEED))
        .collect();
    // A seed at the tick after the first hit, none for the second within the cooldown, one for a
    // plant's after it, its owner's, and none for the third within its cooldown.
    assert_eq!(hits.len(), 3, "{hits:?}");
    let times: Vec<u64> = seeds.iter().map(|(ms, _)| *ms).collect();
    assert!(
        matches!(times[..], [first, plant] if first == hits[0] + 40
        && plant < hits[2] && plants.contains(&(plant - 40))),
        "{times:?} {plants:?}"
    );
    for (ms, seed) in seeds {
        // Alice's, from 2 above her, thrown 2.75 up for each 1.75 ahead, times 1 to 1.5.
        assert_eq!((seed.caster, seed.parent), (alice, Some(alice)));
        assert_eq!(seed.position, [0.5, GROUND + 2.0, 0.5]);
        let [x, up, z] = seed.velocity.unwrap();
        assert!((2.75..=4.125).contains(&up) && near(up * 1.75, x.hypot(z) * 2.75));
        // Its flower stands where it came to rest.
        let rest = ticks
            .iter()
            .flat_map(|(_, events)| gone(events))
            .find(|(entity, _)| *entity == seed.entity)
            .map(|(_, at)| at)
            .unwrap();
        let flower = ticks
            .iter()
            .filter(|(at, _)| *at > ms)
            .flat_map(|(_, events)| sown(events))
            .find(|view| view.prefab == prefab_key(FLOWER))
            .unwrap();
        let at = flower.position;
        assert!(near(at[0], rest[0]) && near(at[2], rest[2]) && near(at[1], GROUND + 0.001));
    }
}

#[test]
fn a_healing_hit_on_a_flower_bursts_it_on_the_foes_within_5_heals_a_tagged_plant_whole_a_hurt_friend_an_eighth_and_kills_it()
 {
    let mut rig = bloom_rig();
    let (alice, bob) = (rig.join(1), rig.join(2));
    // Alice's strike hurts Bob in a moment of PvP.
    rig.pvp();
    let blow = flat_hit(300);
    let now = rig.at(0);
    rig.registry
        .strike(SessionId(1), Strike::Ability, Some(&blow), now, &|_| true)
        .unwrap();
    let world = rig.world;
    rig.registry
        .set_pvp(&mut rig.store, ADMIN, world, false, None)
        .unwrap();
    let most = rig.registry.player_health(SessionId(2)).unwrap().max;
    let near_mob = rig.mob_at(still_mob(), 4.5, 4.5);
    let far_mob = rig.mob_at(still_mob(), 8.5, 4.5);
    // Alice's flower at (0.5, 4.5), Bob and his plant 4.5 from it.
    let spawned = rig.spawn(EntitySpawn::new(FLOWER, [0.5, GROUND, 4.5], alice), 0);
    let flower = sown(&spawned)[0].entity;
    let mut ticks = vec![(0, sow(&mut rig, 2, 2.5, [0.0, -1.0, 0.0], 0))];
    rig.place(1, 0.5, 5.5);
    for ms in (40..=1_000).step_by(40) {
        let mut events = rig.tick(ms);
        if ms == 400 {
            events.extend(rig.fire(alice, [0.5, 33.2, 4.5], [0.0, -1.0, 0.0], 1, ms));
        }
        ticks.push((ms, events));
    }
    let plant = ticks
        .iter()
        .flat_map(|(_, events)| sown(events))
        .find(|view| view.owner == bob)
        .unwrap()
        .entity;
    // Alice's shot makes it whole; at the next tick it bursts and a hit cast by no one kills it.
    let whole = when(
        &ticks,
        |event| matches!(event, WorldEvent::Healed { target, health_after, .. } if *target == flower && *health_after == 100.0),
    );
    let [full] = whole[..] else {
        panic!("{whole:?}")
    };
    let burst = full + 40;
    let healed = when(
        &ticks,
        |event| matches!(event, WorldEvent::Healed { target, healer, health_after, .. } if *target == plant && *healer == alice && *health_after == 100.0),
    );
    assert_eq!(healed, [burst]);
    // Bob, untagged, gets an eighth of his most, once.
    let bobs: Vec<(u64, f64)> = ticks
        .iter()
        .flat_map(|(ms, events)| {
            to(events, 1)
                .into_iter()
                .filter_map(move |event| match event {
                    WorldEvent::Healed { target, amount, .. } if *target == bob => {
                        Some((*ms, *amount))
                    }
                    _ => None,
                })
        })
        .collect();
    assert_eq!(bobs, [(burst, most / 8.0)]);
    let died = when(
        &ticks,
        |event| matches!(event, WorldEvent::MobHit { mob, attacker: EntityId(0), died: true, form: HitForm::Effect { names_holder: true, .. }, .. } if *mob == flower),
    );
    assert_eq!(died, [burst]);
    let blast = when(
        &ticks,
        |event| matches!(event, WorldEvent::AbilityEntitySpawned(view) if view.prefab == prefab_key(FLOWER_BLAST) && view.caster == alice && view.parent == Some(flower)),
    );
    assert_eq!(blast, [burst]);
    // The blast hits the mob within 5 of it a tick later, the other none; the flower goes the
    // tick after.
    let hit = |mob: EntityId| {
        when(
            &ticks,
            |event| matches!(event, WorldEvent::MobHit { mob: m, attacker, .. } if *m == mob && *attacker == alice),
        )
    };
    assert_eq!(
        (hit(near_mob), hit(far_mob)),
        (vec![burst + 40], Vec::new())
    );
    let gone_at = when(
        &ticks,
        |event| matches!(event, WorldEvent::AbilityEntityGone { entity, .. } if *entity == flower),
    );
    assert_eq!(gone_at, [burst + 80]);
}

// launchers

#[test]
fn a_launchers_shell_flies_its_lifted_aim_under_f4_and_its_blast_wears_the_ground() {
    const LAUNCHER: &str = "abilities/test/Cannon";
    const SHELL: &str = "abilities/test/cannon_projectile";
    const SHELL_BLAST: &str = "abilities/test/cannon_explosion";
    // A launcher of f3 10, f4 −20, f6 1.2, f11 −0.25 and f16 1.5. Its shell falls at 0 and lives
    // 9 s of its own, and spawns a blast of power 500 and 300 a block in a sphere of 2 where it
    // lands.
    let launcher = AbilityUse {
        path: prefab_key(LAUNCHER),
        components: vec![LAUNCHER_USE],
        kind: UseKind::Launcher(Launcher {
            bullet: prefab_key(SHELL),
            cost: 0.0,
            speed: 10.0,
            gravity: -20.0,
            cooldown: 1.2,
            bone: String::new(),
            lift: -0.25,
            repeat: false,
            life: Some(1.5),
            mask: Vec::new(),
        }),
        ..AbilityUse::default()
    };
    let mut shell = icicle();
    shell.path = prefab_key(SHELL);
    shell.gravity = Some(0.0);
    if let Some(spawner) = &mut shell.spawner {
        spawner.prefab = prefab_key(SHELL_BLAST);
    }
    let mut boom = blast(SHELL_BLAST, 2.0, 100);
    if let Some(explosion) = &mut boom.explosion {
        explosion.hit.hit.power = Some(500);
        explosion.hit.hit.block_damage = 300;
    }
    let mut rig = Rig::new(vec![launcher], vec![shell, boom]);
    let alice = rig.join(1);
    // A tap, then its SetProjectileOrigin from 6.5 blocks over her stand-in, which a shooter's
    // √10 would replace, aimed 36.87° down along +x.
    let path = LAUNCHER.to_owned();
    let (item, counter, hit) = (77, 1, ShotHit::Full);
    let begin = AbilityInput::Begin {
        item,
        counter,
        path: path.clone(),
        hit,
    };
    assert!(rig.input(1, 0, begin).is_empty(), "no other player");
    let end = end(counter, &path);
    assert!(rig.input(1, 0, end).is_empty());
    let aim = [4.0, -3.0, 0.0];
    let origin = [0.5, 39.5, 0.5];
    let shot = AbilityInput::Shot {
        counter,
        origin,
        direction: aim,
    };
    let mut events = rig.input(1, 10, shot);
    // Its f6 starts, and the shell flies with the one draw its shot took.
    let told = to(&events, 1);
    let draw = Prediction::new(alice.0).next_u64();
    let [
        WorldEvent::CooldownStarted { started, .. },
        WorldEvent::BulletFired {
            owner,
            draw: d,
            origin: from,
            velocity,
            gravity,
            life,
            ..
        },
    ] = told[..]
    else {
        panic!("{told:?}");
    };
    assert_eq!(
        (started.path.as_str(), started.cooldown.duration),
        (prefab_key(LAUNCHER).as_str(), f64::from(1.2f32))
    );
    assert_eq!((*owner, *d, *from), (alice, draw, origin));
    let lasts = Duration::from_millis(1500);
    assert_eq!((*gravity, *life), (Some(-20.0), lasts));
    // At f3, its pitch the aim's less atan 0.25 and its yaw the aim's.
    let velocity = *velocity;
    let pitch = |way: [f32; 3]| way[1].atan2(way[0].hypot(way[2])).to_degrees();
    assert!(
        near(distance([0.0; 3], velocity), 10.0) && velocity[2] == 0.0,
        "{velocity:?}"
    );
    assert!(
        near(pitch(velocity) - pitch(aim), -14.036_243),
        "{velocity:?}"
    );
    // f4's −20 brings it onto the ground's top at x 3.975; its prefab's 0 would take it on to
    // x 6.59. It explodes there, and at the next tick the blast wears the cell below.
    for ms in (40..=720).step_by(40) {
        events.extend(rig.tick(ms));
    }
    let blasts: Vec<[f32; 3]> = born(&events)
        .iter()
        .filter(|view| view.prefab == prefab_key(SHELL_BLAST))
        .map(|view| view.position)
        .collect();
    let [at] = blasts[..] else {
        panic!("{events:?}");
    };
    assert!(
        near(at[0], 3.974_95) && near(at[1], GROUND) && at[2] == 0.5,
        "{at:?}"
    );
    let below = BlockPos::new(3, 31, 0);
    let worn = to(&events, 1).into_iter().any(|event| {
        matches!(event, WorldEvent::BlockDamaged { pos, power: 500, hitter, .. }
            if *pos == below && *hitter == alice)
    });
    assert!(worn, "{events:?}");
    // A later shot's origin 12 blocks over her stand-in, past the reach and trvd's allowance,
    // gives way to the stand-in.
    let far = AbilityInput::Shot {
        counter,
        origin: [0.5, GROUND + BONE_HEIGHT + 12.0, 0.5],
        direction: aim,
    };
    let fired = to(&rig.input(1, 800, far), 1)
        .into_iter()
        .find_map(|event| match event {
            WorldEvent::BulletFired { origin, .. } => Some(*origin),
            _ => None,
        });
    assert_eq!(fired, Some([0.5, GROUND + BONE_HEIGHT, 0.5]));
}

// the returner, 0x22A

/// A 0x22A [`BULLET`] that turns past `distance` blocks, hitting by `out` and from its turn on by
/// `back`, whose impact is [`BLAST`].
fn returner(distance: f32, out: DamageParameters, back: DamageParameters) -> Prefab {
    let mut prefab = projectile(BULLET, 0x40F, None, out, 0.0);
    prefab.components = vec![0x2E, 0x22A, 0x146];
    prefab.spawner = Some(Box::new(Spawner {
        prefab: prefab_key(BLAST),
        ..Spawner::default()
    }));
    if let Some(projectile) = &mut prefab.projectile {
        projectile.returner = Some(Returner {
            distance,
            back_hit: back,
            turns_on: 0,
            turns: 1,
            mode: 2,
            speed_factor: 1.0,
        });
    }
    prefab
}

/// A hit that deals nothing, wearing a block by `block_damage`.
fn no_damage(block_damage: i64) -> DamageParameters {
    let mut parameters = hit(0, "");
    parameters.hit.power = Some(200);
    parameters.hit.block_damage = block_damage;
    parameters
}

/// The 0x22A turns among `events` to session 1.
fn turns(events: &[Outgoing]) -> Vec<&WorldEvent> {
    let turn = |event: &&WorldEvent| matches!(event, WorldEvent::BulletTurned { .. });
    to(events, 1).into_iter().filter(turn).collect()
}

/// The ticks from `from` ms, every 40 ms, up to `until`, their events in one list.
fn ticks(rig: &mut Rig, from: u64, until: u64) -> Vec<Outgoing> {
    let mut events = Vec::new();
    for ms in (from..=until).step_by(40) {
        events.extend(rig.tick(ms));
    }
    events
}

#[test]
fn a_returner_turns_at_the_mob_it_hits_flies_to_its_owner_past_that_mob_and_explodes_on_its_owner()
{
    let mut rig = Rig::new(
        vec![shooter(30.0, 3.0)],
        vec![
            returner(15.0, hit(100, ""), hit(40, "")),
            blast(BLAST, 0.5, 1),
        ],
    );
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(testmob(), 6.5, 0.5);
    rig.place(2, 60.5, 60.5);
    let shot = rig.fire(alice, [0.5, 33.0, 0.5], [1.0, 0.0, 0.0], 1, 0);
    assert!(matches!(
        to(&shot, 2)[..],
        [WorldEvent::BulletFired { returner: Some(spawn), .. }]
            if spawn.pierce == 0 && spawn.turns_on == 0x40F && spawn.start == [0.5, 33.0, 0.5]
    ));
    let bullet = fired(&shot);
    // The tick its impact is born, within 0.5 s, and what the ones up to it told.
    let mut flown = Vec::new();
    let mut caught = 0;
    while born(&flown).is_empty() && caught < 500 {
        caught += 40;
        flown.extend(rig.tick(caught));
    }
    let hits: Vec<&WorldEvent> = to(&flown, 1)
        .into_iter()
        .filter(|event| matches!(event, WorldEvent::MobHit { .. }))
        .collect();
    assert!(
        matches!(hits[..], [WorldEvent::MobHit { mob: hit, amount, .. }]
            if *hit == mob && *amount == 100.0),
        "{hits:?}"
    );
    let told = turns(&flown);
    assert!(
        matches!(told[..], [WorldEvent::BulletTurned { bullet: turned, pierce: -2, from, to }]
            if *turned == bullet && from.flat == 100 && to.flat == 40),
        "{told:?}"
    );
    let told = to(&flown, 1);
    assert!(
        !told
            .iter()
            .any(|event| matches!(event, WorldEvent::BulletStopped { .. }))
    );
    // Its impact at its owner's body, 0.6 off its axis, and it goes a tick later.
    let [view] = born(&flown)[..] else {
        panic!("{flown:?}");
    };
    assert_eq!(view.prefab, prefab_key(BLAST));
    assert!(
        near(view.position[0], 1.1 + REST_OFFSET) && near(view.position[2], 0.5),
        "{view:?}"
    );
    assert!(gone(&flown).is_empty(), "{flown:?}");
    assert!(
        gone(&rig.tick(caught + 40))
            .iter()
            .any(|(entity, _)| *entity == bullet)
    );
}

#[test]
fn a_returner_with_f17_passes_a_mob_turns_at_its_distance_and_a_block_on_its_way_back_stops_it() {
    let prefabs = vec![
        returner(10.0, no_damage(3), no_damage(5)),
        blast(BLAST, 0.5, 1),
    ];
    let mut rig = Rig::new(vec![piercer(7.0, 4.2)], prefabs);
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    rig.mob_at(testmob(), 3.5, 0.5);
    rig.place(2, 60.5, 60.5);
    let aim = ([0.5, 33.0, 0.5], [1.0, 0.0, 0.0]);
    let pierced = rig.outside(0, |instance, now| {
        instance.fire(shot(alice, PIERCER, 1, aim, now), now)
    });
    assert!(matches!(
        to(&pierced, 1)[..],
        [WorldEvent::BulletFired { returner: Some(spawn), .. }] if spawn.pierce == 0x40E
    ));
    // Past the mob with nothing dealt, and no turn until 10 blocks out, 1.43 s on.
    let out = ticks(&mut rig, 40, 1360);
    let dealt = |event: &&&WorldEvent| {
        matches!(
            event,
            WorldEvent::MobHit { .. } | WorldEvent::NothingDealt { .. }
        )
    };
    assert_eq!(to(&out, 1).iter().filter(dealt).count(), 0, "{out:?}");
    assert!(turns(&out).is_empty());
    let turned = ticks(&mut rig, 1400, 1440);
    assert!(
        matches!(turns(&turned)[..], [WorldEvent::BulletTurned { pierce: -2, from, to, .. }]
            if from.block_damage == 3 && to.block_damage == 5),
        "{turned:?}"
    );
    // A wall goes up on its way back: it stops at its face and explodes, wearing it by the hit
    // then in force.
    rig.wall(&[[5, 32, 0], [5, 33, 0]]);
    let back = ticks(&mut rig, 1480, 2400);
    assert!(
        matches!(born(&back)[..], [view] if near(view.position[0], 6.0)),
        "{back:?}"
    );
    let worn = |event: &&&WorldEvent| matches!(event, WorldEvent::BlockDamaged { amount: 5, .. });
    assert_eq!(to(&back, 1).iter().filter(worn).count(), 1, "{back:?}");
    assert!(
        gone(&back)
            .iter()
            .any(|(entity, _)| *entity == fired(&pierced))
    );
}

/// The sweep looks a tick ahead, but its viewers hear of the turn at its time: 16 steps of 1/30 s
/// take it past 15 blocks at 30 blocks a second.
#[test]
fn a_returners_turn_is_not_told_before_its_time() {
    let prefabs = vec![
        returner(15.0, no_damage(0), no_damage(0)),
        blast(BLAST, 0.5, 1),
    ];
    let mut rig = Rig::new(vec![shooter(30.0, 3.0)], prefabs);
    let alice = rig.join(1);
    rig.place(1, 0.5, 0.5);
    rig.fire(alice, [0.5, 33.0, 0.5], [0.0, 0.0, 1.0], 1, 0);
    assert!(turns(&ticks(&mut rig, 40, 520)).is_empty());
    assert_eq!(turns(&rig.tick(560)).len(), 1);
    assert!(turns(&rig.tick(600)).is_empty());
}

#[test]
fn a_returner_whose_owner_walks_off_after_its_turn_flies_out_its_life_with_no_impact() {
    let prefabs = vec![
        returner(10.0, no_damage(0), no_damage(0)),
        blast(BLAST, 0.5, 1),
    ];
    let mut rig = Rig::new(vec![shooter(7.0, 3.0)], prefabs);
    let alice = rig.join(1);
    rig.place(1, 0.5, 0.5);
    let bullet = fired(&rig.fire(alice, [0.5, 33.0, 0.5], [0.0, 0.0, 1.0], 1, 0));
    assert_eq!(turns(&ticks(&mut rig, 40, 1480)).len(), 1);
    // Close enough that a boomerang re-aiming at its owner would reach it.
    rig.place(1, 3.5, 0.5);
    let flown = ticks(&mut rig, 1520, 3080);
    assert!(born(&flown).is_empty(), "{flown:?}");
    assert!(gone(&flown).iter().any(|(entity, _)| *entity == bullet));
}

#[test]
fn a_returner_turns_at_a_wall_it_meets_on_its_way_out_and_passes_a_plant() {
    let prefabs = vec![
        returner(15.0, hit(100, ""), hit(40, "")),
        blast(BLAST, 0.5, 1),
    ];
    let mut rig = Rig::new(vec![shooter(30.0, 3.0)], prefabs);
    let alice = rig.join(1);
    rig.place(1, 0.5, 0.5);
    rig.blocks(&[[3, 33, 0]], PLANT);
    rig.wall(&[[6, 33, 0]]);
    let bullet = fired(&rig.fire(alice, [0.5, 33.0, 0.5], [1.0, 0.0, 0.0], 1, 0));
    let flown = ticks(&mut rig, 40, 480);
    assert_eq!(turns(&flown).len(), 1, "{flown:?}");
    assert!(
        matches!(born(&flown)[..], [view] if near(view.position[0], 1.1 + REST_OFFSET)),
        "{flown:?}"
    );
    assert!(gone(&flown).iter().any(|(entity, _)| *entity == bullet));
}

// the fan, 0x2FC

/// A fan of three yaws takes a draw per bullet from a stock of four, and a fifth cast is refused.
#[test]
fn a_fans_one_shot_draws_and_fires_a_bullet_per_yaw_from_a_stock_of_four() {
    let mut fan = shooter(30.0, 3.0);
    if let UseKind::Shooter(shooter) = fan.kind {
        fan.components = vec![FAN_USE];
        fan.kind = UseKind::Fan(Fan {
            shooter: Shooter {
                cooldown: 25.0,
                charges: 4,
                ..shooter
            },
            yaws: vec![5.0, 0.0, -5.0],
            unread: false,
        });
    }
    let mut rig = Rig::new(vec![fan], vec![bullet(0.5, "")]);
    let alice = rig.join(1);
    let mut client = Prediction::new(alice.0);
    let path = prefab_key(SHOOTER);
    let origin = [0.5, 33.0, 0.5];
    let cast = |rig: &mut Rig, ms, counter| {
        let path = path.clone();
        let (item, direction) = (7, [0.0, 0.0, 1.0]);
        let begin = begin(item, counter, &path);
        let shot = AbilityInput::FanShot {
            item,
            path: path.clone(),
            counter,
            origin,
            direction,
        };
        let mut events = rig.input(1, ms, begin);
        events.extend(rig.input(1, ms, shot));
        events.extend(rig.input(1, ms, end(counter, &path)));
        events
    };
    let (sin, cos) = (
        30.0 * 5f32.to_radians().sin(),
        30.0 * 5f32.to_radians().cos(),
    );
    for counter in 1..=4 {
        let events = cast(&mut rig, 400 * (counter as u64 - 1), counter);
        let told = to(&events, 1);
        let fired: Vec<(u64, [f32; 3], [f32; 3])> = told
            .iter()
            .filter_map(|event| match event {
                WorldEvent::BulletFired {
                    draw,
                    origin,
                    velocity,
                    ..
                } => Some((*draw, *origin, *velocity)),
                _ => None,
            })
            .collect();
        let draws = [client.next_u64(), client.next_u64(), client.next_u64()];
        let ways = [[sin, 0.0, cos], [0.0, 0.0, 30.0], [-sin, 0.0, cos]];
        assert_eq!(fired.len(), 3, "{told:?}");
        for (bullet, (draw, way)) in fired.iter().zip(draws.into_iter().zip(ways)) {
            assert_eq!((bullet.0, bullet.1), (draw, origin));
            assert!(
                (0..3).all(|axis| near(bullet.2[axis], way[axis])),
                "{bullet:?}"
            );
        }
        let left = told.iter().find_map(|event| match event {
            WorldEvent::CooldownStarted { started, .. } if counter == 1 => {
                Some(started.cooldown.charges)
            }
            WorldEvent::CooldownChanged { charges, .. } if counter > 1 => *charges,
            _ => None,
        });
        assert_eq!(left, Some(4 - counter as i32));
    }
    let mut fifth = cast(&mut rig, 2_000, 5);
    fifth.extend(ticks(&mut rig, 2_040, 3_000));
    let told = to(&fifth, 1);
    let fired = |event: &&WorldEvent| matches!(event, WorldEvent::BulletFired { .. });
    let refused =
        |event: &&WorldEvent| matches!(event, WorldEvent::InteractionCancelled { counter: 5, .. });
    assert!(!told.iter().any(fired), "{told:?}");
    assert!(told.iter().any(refused), "{told:?}");
}

// a boomerang's aura and catch

/// What the aura of [`aura_bullet`] puts on a mob: a start hit of 100, once.
const ENTRY: &str = "abilities/test/entry";

/// A 0x22A [`BULLET`] that turns past 10 blocks and deals nothing itself, holding from its birth
/// an inline 0x108 of an upright capsule of 1.75, every 0.25 s, cast by its owner: [`ENTRY`].
fn aura_bullet() -> Prefab {
    let pulse = Pulse {
        applies: Applies {
            effect: prefab_key(ENTRY),
            by_holder: true,
            ..Applies::default()
        },
        period: 0.25,
        shape: Some(MeleeShape::Upright {
            radius: 1.75,
            length: 3.0,
        }),
        ..still_pulse()
    };
    let held = effect(
        &format!("{BULLET}#0"),
        0x108,
        f32::MIN,
        &[],
        EffectDetail::Pulse(pulse),
    );
    let mut bullet = returner(10.0, no_damage(0), no_damage(0));
    bullet.components.push(0x140);
    bullet.at_spawn = Some(AtSpawn {
        inline: vec![InlineEffect {
            class: "aoeeffectspawner".to_owned(),
            effects: Vec::new(),
            prefab: Some(Box::new(held)),
        }],
        effects: Vec::new(),
    });
    bullet
}

#[test]
fn a_boomerangs_aura_hits_what_its_shape_meets_at_once_and_leaves_a_held_entry_alone() {
    let mut none = hit(0, "");
    none.hit.damage_type = NEVER_APPLIED;
    let entry = EffectDetail::Damage(Box::new(DamageOverTime {
        start: hit(100, ""),
        end: none.clone(),
        tick: none,
        interval: 0.5,
        ..over_time()
    }));
    let prefabs = vec![
        aura_bullet(),
        effect(ENTRY, 0x138, 0.5, &[], entry),
        Prefab {
            path: prefab_key(BLAST),
            ..impact(0.1, None)
        },
    ];
    let mut rig = Rig::new(vec![piercer(7.0, 9.0)], prefabs);
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(testmob(), 1.5, 0.5);
    rig.mob_at(testmob(), 2.5, 6.5);
    rig.place(2, 60.5, 60.5);
    let aim = ([0.5, 33.0, 0.5], [1.0, 0.0, 0.0]);
    let shot = rig.outside(0, |instance, now| {
        instance.fire(shot(alice, PIERCER, 1, aim, now), now)
    });
    // In the shot's own frame, on the mob in the shape alone, in its map f0, and nothing told of
    // the bullet's own.
    assert_eq!(mobs_hit(&shot), [mob], "{shot:?}");
    let adds: Vec<(EntityId, EffectMap, EntityId)> = to(&shot, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::EffectAdded {
                holder,
                map,
                caster,
                ..
            } => Some((*holder, *map, *caster)),
            _ => None,
        })
        .collect();
    assert_eq!(adds, [(mob, EffectMap::F0, alice)]);
    let held = |rig: &Rig| -> Vec<(Instant, Option<Instant>)> {
        let effects = rig.view().effects();
        effects
            .on(mob)
            .filter(|held| held.prefab == prefab_key(ENTRY))
            .map(|held| (held.start, held.end))
            .collect()
    };
    let first = held(&rig);
    assert_eq!(first.len(), 1);
    // Its fire 0.25 s on, the mob still in the shape, leaves the entry as it was.
    let again = ticks(&mut rig, 40, 480);
    assert!(mobs_hit(&again).is_empty(), "{again:?}");
    assert_eq!(held(&rig), first);
    let refreshed = |event: &&&WorldEvent| matches!(event, WorldEvent::EffectRefreshed { .. });
    assert_eq!(to(&again, 1).iter().filter(refreshed).count(), 0);
    // It ends, the bullet has flown on; on the way back the mob takes one more.
    let rest = ticks(&mut rig, 520, 3200);
    assert!(!born(&rest).is_empty(), "{rest:?}");
    let on_it = mobs_hit(&rest).iter().filter(|hit| **hit == mob).count();
    assert_eq!(on_it, 1, "{rest:?}");
}

#[test]
fn a_catch_buffs_its_owner_within_its_finder_alone_and_a_second_refreshes_and_cuts_again() {
    const GATE: &str = "zq_catcher";
    const CHARM: &str = "abilities/test/catcher";
    const MARKED: &str = "abilities/test/catcher_mark";
    const MOVE: &str = "abilities/test/catch_move";
    const POWER: &str = "abilities/test/catch_power";
    const CUT: &str = "abilities/test/catch_cut";
    const COOLED: &str = "abilities/test/cooled";
    let gated = |prefab: Prefab| Prefab {
        requirements: Some(Requirements {
            conditions: vec![Condition::Tags(vec![GATE.to_owned()])],
            of_controller: false,
        }),
        ..prefab
    };
    let buff = |path: &str, stat| {
        let stats = StatEffect {
            modifiers: vec![modifier(stat, 1, 30.0, path)],
            holder_is_source: false,
        };
        gated(refreshable(effect(
            path,
            0x110,
            6.5,
            &[],
            EffectDetail::Stats(stats),
        )))
    };
    let cut = CooldownChange {
        add: -7.0,
        multiply: 1.0,
        slots: Vec::new(),
        may_lengthen: false,
        except: Vec::new(),
    };
    let spawner_of = |name: &str, applies: &str| {
        let pulse = Pulse {
            applies: Applies {
                effect: prefab_key(applies),
                by_holder: true,
                ..Applies::default()
            },
            period: 100.0,
            ..still_pulse()
        };
        Prefab {
            finder: Some(Box::new(finder_of(-1, 1.0, &[IS_OWNER], NONE))),
            ..effect(name, 0x108, f32::MIN, &[], EffectDetail::Pulse(pulse))
        }
    };
    let spawners = [
        spawner_of("abilities/test/spawn_move", MOVE),
        spawner_of("abilities/test/spawn_power", POWER),
        spawner_of("abilities/test/spawn_cut", CUT),
    ];
    let catch = Prefab {
        path: prefab_key(BLAST),
        ..impact(
            0.1,
            Some(AtSpawn {
                inline: Vec::new(),
                effects: spawners.iter().map(|held| held.path.clone()).collect(),
            }),
        )
    };
    let mark = Prefab {
        tags: vec![GATE.to_owned()],
        ..bare(MARKED, -1.0)
    };
    let mut prefabs = vec![
        returner(10.0, no_damage(0), no_damage(0)),
        catch,
        buff(MOVE, 8),
        buff(POWER, 0),
        gated(effect(
            CUT,
            0x22C,
            0.0,
            &[],
            EffectDetail::CooldownChange(cut),
        )),
        mark,
    ];
    prefabs.extend(spawners);
    let uses = vec![
        shooter(30.0, 3.0),
        AbilityUse {
            path: prefab_key(COOLED),
            slot_type: Some(9),
            ..stock(1)
        },
        AbilityUse {
            path: prefab_key(CHARM),
            components: vec![ITEM_EFFECTS_USE],
            kind: UseKind::ItemEffects(ItemEffects {
                effects: vec![prefab_key(MARKED)],
                casts: false,
            }),
            ..AbilityUse::default()
        },
    ];
    let mut rig = Rig::new(uses, prefabs);
    let alice = rig.join(1);
    rig.place(1, 0.5, 0.5);
    // What a catch told of: the buffs added, the buffs refreshed, the cut's time remaining.
    let told = |events: &[Outgoing]| {
        let (mut added, mut refreshed, mut cuts) = (Vec::new(), 0, Vec::new());
        for event in to(events, 1) {
            match event {
                WorldEvent::EffectAdded {
                    holder,
                    prefab,
                    map: EffectMap::F0,
                    caster,
                    ..
                } if *holder == alice && *caster == alice && *prefab != prefab_key(CUT) => {
                    added.push(prefab.clone());
                }
                WorldEvent::EffectRefreshed { holder, .. } if *holder == alice => refreshed += 1,
                WorldEvent::CooldownChanged { remaining, .. } => cuts.push(*remaining),
                _ => {}
            }
        }
        (added, refreshed, cuts)
    };
    let catch_at = |x: f32| EntitySpawn::new(BLAST, [x, 32.0, 0.5], alice);
    // Without its tag, nothing goes on.
    assert_eq!(
        told(&rig.spawn(catch_at(0.5), 0)),
        (Vec::new(), 0, Vec::new())
    );
    let now = rig.at(0);
    rig.registry
        .wear(SessionId(1), vec![(1, prefab_key(CHARM))], Vec::new(), now);
    let cooling = rig
        .registry
        .switch_cooldowns(SessionId(1), &[prefab_key(COOLED)]);
    assert_eq!(cooling.len(), 1);
    // A boomerang comes home: both buffs, the cut, and no 0x102 on the explosion's spawn.
    rig.fire(alice, [0.5, 33.0, 0.5], [1.0, 0.0, 0.0], 1, 0);
    let flown = ticks(&mut rig, 40, 1000);
    let [view] = born(&flown)[..] else {
        panic!("{flown:?}");
    };
    assert!(view.effects.is_empty(), "{view:?}");
    let (added, refreshed, cuts) = told(&flown);
    assert_eq!(added, [prefab_key(MOVE), prefab_key(POWER)]);
    assert_eq!(refreshed, 0);
    assert_eq!(cuts, [13.0]);
    // At 3 blocks from her, nobody.
    assert_eq!(
        told(&rig.spawn(catch_at(3.5), 1040)),
        (Vec::new(), 0, Vec::new())
    );
    // Within 1 of her, again: refreshed, and cut again.
    let (added, refreshed, cuts) = told(&rig.spawn(catch_at(1.4), 1080));
    assert!(added.is_empty(), "{added:?}");
    assert_eq!((refreshed, cuts), (2, vec![6.0]));
}

/// The charm [`worn_key`] wears.
const CHARM: &str = "abilities/test/charm";

/// A slow of ×0.8 on stat 8, as the Boomeranger's weapons hold it.
fn cast_slow() -> Modifier {
    modifier(8, 4, 0.8, "zq_slow")
}

/// The items and prefabs of a worn 0x278, `key` applying `applies`, on the charm [`CHARM`].
fn worn_key(key: &str, applies: &str) -> (AbilityUse, Prefab) {
    const CHARM_KEYS: &str = "abilities/test/charm_keys";
    let keys = vec![TextKey {
        key: key.to_owned(),
        effect: prefab_key(applies),
    }];
    let charm = AbilityUse {
        path: prefab_key(CHARM),
        components: vec![ITEM_EFFECTS_USE],
        kind: UseKind::ItemEffects(ItemEffects {
            effects: vec![prefab_key(CHARM_KEYS)],
            casts: false,
        }),
        ..AbilityUse::default()
    };
    let detail = EffectDetail::Keys(keys);
    (charm, effect(CHARM_KEYS, 0x278, f32::MIN, &[], detail))
}

/// The stat 8 modifiers `events` to session `to_session` add and remove.
fn cast_changes(events: &[Outgoing], to_session: u64) -> (usize, usize) {
    let changes = to(events, to_session)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::StatsChanged { change, .. } => Some(change),
            _ => None,
        });
    changes.fold((0, 0), |(added, removed), change| {
        let slows = change.added.iter().filter(|(_, m)| m.stat == 8).count();
        (added + slows, removed + change.removed.len())
    })
}

/// A hold's shots play its state's keys in turn, and its f11 slows from begin to end.
#[test]
fn a_holds_shots_play_its_keys_in_turn_and_its_slow_lasts_from_begin_to_end() {
    const COOLED: &str = "abilities/test/cooled";
    const CUT: &str = "abilities/test/cut";
    let mut bow = shooter(30.0, 1.0);
    if let UseKind::Shooter(fields) = &mut bow.kind {
        fields.cast_modifiers = vec![cast_slow()];
    }
    let (charm, keys) = worn_key("Shoot_Left", CUT);
    let cooled = AbilityUse {
        path: prefab_key(COOLED),
        slot_type: Some(9),
        ..stock(1)
    };
    let cut = CooldownChange {
        add: -1.0,
        multiply: 1.0,
        slots: vec![9],
        may_lengthen: false,
        except: Vec::new(),
    };
    let detail = EffectDetail::CooldownChange(cut);
    let prefabs = vec![
        bullet(0.25, ""),
        keys,
        effect(CUT, 0x22C, 0.0, &[], detail),
        icicle(),
    ];
    let turn = ["shoot", "shoot", "shoot", "shoot_right", "shoot_left"].map(str::to_owned);
    let mut rig = Rig::with_content(vec![bow, charm, cooled], prefabs, |mut content| {
        content.shot_keys = [(SHOOTER.to_owned(), turn.to_vec())].into_iter().collect();
        content
    });
    rig.join(1);
    rig.join(2);
    let now = rig.at(0);
    let worn = rig
        .registry
        .wear(SessionId(1), vec![(1, prefab_key(CHARM))], Vec::new(), now);
    assert!(worn.is_empty(), "{worn:?}");
    let switched = rig
        .registry
        .switch_cooldowns(SessionId(1), &[prefab_key(COOLED)]);
    assert_eq!(switched.len(), 1);
    let cuts = |events: &[Outgoing]| {
        to(events, 1)
            .iter()
            .filter(|event| matches!(event, WorldEvent::CooldownChanged { .. }))
            .count()
    };
    let begin = |counter, hit| AbilityInput::Begin {
        item: 77,
        counter,
        path: SHOOTER.into(),
        hit,
    };
    let end = |counter| end(counter, SHOOTER);
    let fire = |rig: &mut Rig, counter, ms| {
        let shot = AbilityInput::Shot {
            counter,
            origin: [0.5, GROUND, 0.5],
            direction: [1.0, 0.0, 0.0],
        };
        cuts(&rig.input(1, ms, shot))
    };
    assert_eq!(
        cast_changes(&rig.input(1, 10, begin(1, ShotHit::Full)), 2),
        (1, 0)
    );
    let hold: Vec<usize> = (0..7).map(|n| fire(&mut rig, 1, 20 + n * 10)).collect();
    assert_eq!(hold, [0, 0, 0, 0, 1, 0, 0]);
    assert_eq!(cast_changes(&rig.input(1, 100, end(1)), 2), (0, 1));
    // A new begin starts again; the fifth arrives after its end.
    rig.input(1, 110, begin(2, ShotHit::Full));
    let hold: Vec<usize> = (0..4).map(|n| fire(&mut rig, 2, 120 + n * 10)).collect();
    assert_eq!(hold, [0, 0, 0, 0]);
    rig.input(1, 160, end(2));
    assert_eq!(fire(&mut rig, 2, 170), 1);
    // Bullets alone fly for a class the engine does not run: no slow.
    assert_eq!(
        cast_changes(&rig.input(1, 180, begin(3, ShotHit::DamageOnly)), 2),
        (0, 0)
    );
}

/// A picked melee's f19 slows until its end, and its key applies what is worn.
#[test]
fn a_picked_melee_slows_from_begin_to_end_and_a_key_applies_what_is_worn() {
    const BLADE: &str = "abilities/test/blade";
    const BUFF: &str = "abilities/test/buff";
    let (charm, keys) = worn_key("VFX_burst", BUFF);
    let blade = AbilityUse {
        path: prefab_key(BLADE),
        components: vec![MELEE_COMPONENT],
        slot_type: Some(19),
        kind: UseKind::Melee(Melee {
            cast_modifiers: vec![cast_slow()],
            ..Melee::default()
        }),
        ..AbilityUse::default()
    };
    let mut rig = Rig::new(vec![blade, charm], vec![keys, bare(BUFF, 2.0)]);
    let alice = rig.join(1);
    rig.join(2);
    let begin = |counter| AbilityInput::Picked {
        item: 77,
        counter,
        path: BLADE.into(),
        hit: ShotHit::Full,
        picker: PickedBy {
            item: 55,
            path: "abilities/test/picker".into(),
            fuel: None,
        },
    };
    let told = rig.input(1, 10, begin(1));
    assert_eq!(cast_changes(&told, 2), (1, 0));
    let started = WorldEvent::InteractionStarted {
        player: alice,
        item: 55,
    };
    assert!(to(&told, 2).contains(&&started), "{told:?}");
    let end = end(1, BLADE);
    let told = rig.input(1, 20, end);
    assert_eq!(cast_changes(&told, 2), (0, 1));
    let ended = WorldEvent::InteractionEnded { player: alice };
    assert!(to(&told, 2).contains(&&ended), "{told:?}");
    rig.input(1, 30, begin(2));
    let told = rig.input(1, 40, AbilityInput::Cancel { counter: 2 });
    assert_eq!(cast_changes(&told, 2), (0, 1));
    // The key does nothing until it is worn, nor another key after.
    let key = |rig: &mut Rig, key: &str, ms| {
        let now = rig.at(ms);
        rig.registry.text_key(SessionId(1), key, now)
    };
    assert!(key(&mut rig, "VFX_burst", 50).is_empty());
    let now = rig.at(60);
    rig.registry
        .wear(SessionId(1), vec![(1, prefab_key(CHARM))], Vec::new(), now);
    assert!(key(&mut rig, "shoot", 70).is_empty());
    let told = key(&mut rig, "vfx_burst", 80);
    let added = |event: &&WorldEvent| matches!(event, WorldEvent::EffectAdded { prefab, .. } if prefab == &prefab_key(BUFF));
    assert!(to(&told, 2).iter().any(added), "{told:?}");
}

const THROWN: &str = "abilities/test/thrown";
const THROW_RING: &str = "abilities/test/throw_ring";
const RING_KEY: &str = "zq_burst";
/// A `Ring` whose spawns stand and stay, about the holder at `radius`.
const fn still_ring(radius: f32) -> Ring {
    Ring {
        radius,
        velocity: [0.0; 3],
        offset: [0.0; 3],
    }
}

/// A rig whose player 1 wears [`RING_KEY`] applying a `Ring` of `ring` that spawns `count` of
/// [`THROWN`], `also` beside it, its prefab `spawned` with `life` seconds and a fall.
fn wearing_ring(
    (ring, count): (Ring, usize),
    (spawned, life): (Prefab, f64),
    also: (&[&str], Vec<Prefab>),
) -> (Rig, EntityId) {
    wearing_ring_in(
        (ring, count),
        (spawned, life),
        also,
        (&[], |content| content),
    )
}

/// [`wearing_ring`] with its spawns' f14 `mods` and its content changed by `change`.
fn wearing_ring_in(
    (ring, count): (Ring, usize),
    (spawned, life): (Prefab, f64),
    also: (&[&str], Vec<Prefab>),
    (mods, change): (&[&str], impl FnOnce(WorldContent) -> WorldContent),
) -> (Rig, EntityId) {
    let spawn = SpawnPrefabs {
        place: "Ring".to_owned(),
        ring: Some(ring),
        prefabs: vec![prefab_key(THROWN); count],
        stats: vec![1],
        field_14: mods.iter().map(|path| prefab_key(path)).collect(),
        flags: [true, true, true, false, false, false],
        ..SpawnPrefabs::default()
    };
    let spawn = effect(THROW_RING, 0x11A, f32::MIN, &[], EffectDetail::Spawn(spawn));
    let spawned = Prefab {
        path: prefab_key(THROWN),
        gravity: Some(-10.0),
        lifetime: Some(life),
        ..spawned
    };
    let (mut charm, keys) = worn_key(RING_KEY, THROW_RING);
    if let UseKind::ItemEffects(worn) = &mut charm.kind {
        worn.effects
            .extend(also.0.iter().map(|path| prefab_key(path)));
    }
    let prefabs = [vec![keys, spawn, spawned], also.1].concat();
    let mut rig = Rig::with_content(vec![charm], prefabs, change);
    let alice = rig.join(1);
    let now = rig.at(0);
    rig.registry
        .wear(SessionId(1), vec![(1, prefab_key(CHARM))], Vec::new(), now);
    (rig, alice)
}

/// `who` fires [`RING_KEY`] at `ms`.
fn ring_key(rig: &mut Rig, who: EntityId, ms: u64) -> Vec<Outgoing> {
    rig.outside(ms, |instance, now| instance.text_key(who, RING_KEY, now))
}

/// A `Ring` of three stands its spawns 120° apart about their holder, each thrown on its way out
/// and told its velocity; each falls to the ground and goes from there.
#[test]
fn a_ring_stands_its_spawns_evenly_round_their_holder_and_they_fall_on_their_way_out() {
    let ring = Ring {
        radius: 1.0,
        velocity: [0.0, 4.0, 3.0],
        offset: [0.0, 0.5, 0.0],
    };
    let (mut rig, alice) = wearing_ring((ring, 3), (Prefab::default(), 1.2), (&[], Vec::new()));
    let told = ring_key(&mut rig, alice, 10);
    let views = born(&told);
    assert_eq!(views.len(), 3, "{told:?}");
    let centre = 0.5;
    let mut ways = Vec::new();
    for view in &views {
        let [dx, dy, dz] = view.position;
        let (dx, dz) = (dx - centre, dz - centre);
        assert!(
            near(dx.hypot(dz), 1.0) && near(dy, GROUND + 0.5),
            "{view:?}"
        );
        let [vx, vy, vz] = view.velocity.unwrap();
        assert!(near(vy, 4.0) && near(vx, 3.0 * dx) && near(vz, 3.0 * dz));
        assert_eq!(
            (view.caster, view.parent, view.flies),
            (alice, Some(alice), false)
        );
        ways.push(dx.atan2(dz).to_degrees().rem_euclid(360.0));
    }
    ways.sort_by(f32::total_cmp);
    assert!((ways[1] - ways[0] - 120.0).abs() < 0.01, "{ways:?}");
    assert!((ways[2] - ways[1] - 120.0).abs() < 0.01, "{ways:?}");
    // They land 0.91 s on, 3 × 0.91 further out, and go from there at the end of their life.
    let left = (1..40)
        .map(|tick| gone(&rig.tick(10 + tick * 40)))
        .find(|left| !left.is_empty());
    let left = left.unwrap();
    assert_eq!(left.len(), 3);
    for (_, [px, py, pz]) in left {
        assert!(near(py, GROUND) && ((px - centre).hypot(pz - centre) - 3.73).abs() < 0.1);
    }
}

/// A 0x244 beam pulses at its first tick and each period, and a cap of three takes the oldest.
#[test]
fn a_beam_pulses_at_its_first_tick_and_each_period_as_it_grows_and_a_cap_takes_the_oldest() {
    let pulsing = hit(5, "");
    let beam = Prefab {
        beam: Some(Box::new(Beam {
            period: 0.1,
            grow: 0.1,
            stays: true,
            shape: Some(MeleeShape::Upright {
                radius: 4.0,
                length: 6.0,
            }),
            hit: DamageParameters {
                hit: DamageInfo {
                    text: 0,
                    ..pulsing.hit
                },
                ..pulsing
            },
        })),
        area_cap: Some(AreaCap {
            count: 3,
            radius: 30.0,
            same_owner: true,
            tag: String::new(),
            raised: Vec::new(),
        }),
        ..Prefab::default()
    };
    let (mut rig, alice) = wearing_ring((still_ring(0.0), 1), (beam, 0.2), (&[], Vec::new()));
    rig.join(2);
    let close = rig.mob_at(testmob(), 2.5, 0.5);
    let grown = rig.mob_at(testmob(), 4.5, 0.5);
    rig.mob_at(testmob(), 10.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let spawned = born(&told)[0].entity;
    // Its first tick, 0.04 s old and four tenths grown: the close mob alone.
    let first = rig.tick(50);
    assert_eq!(mobs_hit(&first), [close], "{first:?}");
    assert!(
        to(&first, 1)
            .iter()
            .any(|event| matches!(event, WorldEvent::MobHit { text: 0, .. }))
    );
    // Not 0.1 s from there yet; then whole, on both, and on again.
    assert!(mobs_hit(&rig.tick(90)).is_empty());
    assert!(mobs_hit(&rig.tick(130)).is_empty());
    assert_eq!(mobs_hit(&rig.tick(170)), [close, grown]);
    assert!(mobs_hit(&rig.tick(210)).is_empty());
    assert_eq!(gone(&rig.tick(250))[0].0, spawned);
    let oldest = born(&ring_key(&mut rig, alice, 260))[0].entity;
    assert!(gone(&ring_key(&mut rig, alice, 261)).is_empty());
    assert!(gone(&ring_key(&mut rig, alice, 262)).is_empty());
    let fourth: Vec<EntityId> = gone(&ring_key(&mut rig, alice, 263))
        .iter()
        .map(|gone| gone.0)
        .collect();
    assert_eq!(fourth, [oldest]);
}

/// A trap's flame burns the player in it at each pulse and spares the mob in it.
#[test]
fn a_trap_s_flame_burns_the_player_in_it_at_each_pulse_and_spares_the_mob_in_it() {
    const FLAME: &str = "abilities/environment/trap_flamethrower";
    const FLAME_BURN: &str = "abilities/environment/trap_flamethrower_damage";
    let flame = Prefab {
        path: prefab_key(FLAME),
        components: vec![0x2E, 0x158, 0x142],
        lifetime: Some(1.5),
        area_effect: Some(libretrv_content::tables::AreaEffect {
            effect: prefab_key(FLAME_BURN),
            by_holder: false,
            period: 0.25,
            delay: 0.5,
            shape: Some(MeleeShape::Lengthwise {
                radius: 0.5,
                length: 5.5,
            }),
        }),
        ..Prefab::default()
    };
    // 5 % of most health at once and every 0.5 s for 1.5 s.
    let share = DamageParameters {
        hit: DamageInfo {
            health_share: 0.05,
            ..DamageInfo::DEFAULT
        },
        ..hit(0, "")
    };
    let damage = DamageOverTime {
        start: share.clone(),
        tick: share,
        interval: 0.5,
        ..over_time()
    };
    let detail = EffectDetail::Damage(Box::new(damage));
    let burn = effect(FLAME_BURN, 0x138, 1.5, &[], detail);
    let mut rig = Rig::new(vec![], vec![flame, burn]);
    let alice = rig.join(1);
    rig.join(2);
    // On one line at z 0.5: the flame at x 0.5 facing +x, a mob that swings for nothing at 2.5,
    // Alice at 4.5; Bob far behind it.
    let harmless = MobSeed {
        swing: DamageInfo::DEFAULT,
        ..testmob()
    };
    let mob = rig.mob_at(harmless, 2.5, 0.5);
    rig.place(2, -20.5, 0.5);
    rig.place(1, 4.5, 0.5);
    let spawn = EntitySpawn {
        yaw: Some(std::f32::consts::FRAC_PI_2),
        mask: Some(0xB),
        trap: true,
        ..EntitySpawn::new(FLAME, [0.5, GROUND + 0.5, 0.5], NO_CASTER)
    };
    let mut told = rig.spawn(spawn, 0);
    for ms in (1..=80).map(|k| 40 * k) {
        told.extend(rig.tick(ms));
    }
    let max = rig.registry.player_health(SessionId(1)).unwrap().max;
    let burns: Vec<EntityId> = to(&told, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::EffectAdded { holder, prefab, .. } if *prefab == prefab_key(FLAME_BURN) => {
                Some(*holder)
            }
            _ => None,
        })
        .collect();
    let hurts: Vec<f64> = to(&told, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::PlayerHurt {
                victim,
                attacker: EntityId(0),
                kind: HitKind::Trap,
                form:
                    HitForm::Effect {
                        names_holder: true,
                        flags: 1,
                    },
                amount,
                ..
            } if *victim == alice => Some((amount / max * 100.0).round()),
            _ => None,
        })
        .collect();
    // One burn at each of its four pulses (0.52, 0.8, 1.08 and 1.36 s), each its start hit and
    // two ticks: of those 12 hits the 5 out of her hit window land, at 0.52, 1.04, 1.36, 1.8 and
    // 2.36 s.
    assert_eq!(burns, [alice; 4]);
    assert_eq!(hurts, [5.0; 5]);
    assert!(mobs_hit(&told).is_empty(), "{told:?}");
    let at = rig.view().sim.at(mob, rig.at(3_200)).unwrap();
    let in_flame = (1.0..=6.0).contains(&at[0]) && (at[2] - 0.5).abs() < 0.5;
    assert!(in_flame, "{at:?}");
}

/// What a player wears as a mode 5 catch of a key's 0x11A comes with the first spawn, a unique
/// effect, and is left alone by the next, whose spawn still goes, until it ends.
#[test]
fn a_catch_on_a_player_buffs_with_the_first_spawn_and_a_second_leaves_the_buff() {
    const CATCH: &str = "abilities/test/ring_catch";
    const GUARD: &str = "abilities/test/ring_guard";
    let catch = Intercept {
        mode: 5,
        removes: false,
        own_caster: false,
        entries: vec![InterceptEntry {
            into: prefab_key(GUARD),
            intercepts: vec![prefab_key(THROW_RING)],
        }],
        cast: true,
        sourced: false,
    };
    let catch = effect(CATCH, 0x1B4, f32::MIN, &[], EffectDetail::Intercept(catch));
    let mut guard = bare(GUARD, 3.0);
    if let Some(component) = &mut guard.effect {
        component.base.unique = true;
    }
    let (mut rig, alice) = wearing_ring(
        (still_ring(1.0), 1),
        (Prefab::default(), 0.5),
        (&[CATCH], vec![catch, guard]),
    );
    let adds = |event: &WorldEvent| matches!(event, WorldEvent::EffectAdded { .. });
    let first = ring_key(&mut rig, alice, 10);
    assert_eq!(told_of(&first, 1, adds).len(), 1, "{first:?}");
    assert_eq!(born(&first).len(), 1);
    let second = ring_key(&mut rig, alice, 20);
    assert_eq!(born(&second).len(), 1, "{second:?}");
    assert!(told_of(&second, 1, adds).is_empty());
    let refreshes = |event: &WorldEvent| matches!(event, WorldEvent::EffectRefreshed { .. });
    assert!(told_of(&second, 1, refreshes).is_empty());
    let removes = |event: &WorldEvent| matches!(event, WorldEvent::EffectRemoved { .. });
    assert!(told_of(&rig.tick(3000), 1, removes).is_empty());
    assert_eq!(told_of(&rig.tick(3050), 1, removes).len(), 1);
}

// Final Fairy, the stun and the familiar

const STUN_TAG: &str = "test_stun";
const STUN: &str = "abilities/test/stun";
const ON_DEALT: &str = "abilities/test/on_dealt";
const ON_SAVE: &str = "abilities/test/on_save";
const PAYLOAD: &str = "abilities/test/payload";
const CURE: &str = "abilities/test/cure";
const HIDE: &str = "abilities/test/hide";
const FAIRY: &str = "abilities/test/fairy";
const FAIRY_NPC: &str = "abilities/test/fairy_npc";

/// A charm wearing the 0x12C `path` of `applies`, its event set by `hears`, and that 0x12C.
fn worn_trigger(
    path: &str,
    applies: &str,
    hears: impl FnOnce(&mut Trigger),
) -> (AbilityUse, Prefab) {
    let mut prefab = full_trigger(path, applies);
    if let Some(Component {
        detail: EffectDetail::Trigger(trigger),
        ..
    }) = &mut prefab.effect
    {
        trigger.on_healed = false;
        hears(trigger);
    }
    let charm = AbilityUse {
        path: prefab_key(CHARM),
        components: vec![ITEM_EFFECTS_USE],
        kind: UseKind::ItemEffects(ItemEffects {
            effects: vec![prefab_key(path)],
            casts: false,
        }),
        ..AbilityUse::default()
    };
    (charm, prefab)
}

/// Whether a shot of `bullet`, with `also`, stuns a mob 1.5 blocks off through a worn trigger of a
/// hit tagged [`STUN_TAG`].
fn stuns(mut bullet: Prefab, also: Prefab) -> bool {
    let (charm, on_dealt) = worn_trigger(ON_DEALT, STUN, |heard| {
        (heard.on_dealt, heard.on_holder) = (true, false);
        heard.dealt_tag = STUN_TAG.to_owned();
    });
    let stun = EffectDetail::Stun(Stun {
        freezes_animation: true,
        field_3: false,
    });
    bullet.path = prefab_key(BULLET);
    let prefabs = vec![
        bullet,
        also,
        on_dealt,
        effect(STUN, 0x1E4, 1.0, &[], stun),
        Prefab {
            path: prefab_key(BLAST),
            ..impact(0.1, None)
        },
    ];
    let mut rig = Rig::new(vec![piercer(7.0, 9.0), charm], prefabs);
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(testmob(), 1.5, 0.5);
    let now = rig.at(0);
    rig.registry
        .wear(SessionId(1), vec![(1, prefab_key(CHARM))], Vec::new(), now);
    let aim = ([0.5, 33.0, 0.5], [1.0, 0.0, 0.0]);
    rig.outside(0, |instance, now| {
        instance.fire(shot(alice, PIERCER, 1, aim, now), now)
    });
    to(&ticks(&mut rig, 40, 400), 1).into_iter().any(|event| {
        matches!(event, WorldEvent::EffectAdded { holder, prefab, .. }
            if *holder == mob && *prefab == prefab_key(STUN))
    })
}

/// A hit of a 0x22A with the tag and an aura's 0x138 with it can each stun; neither without it.
#[test]
fn a_tagged_hit_stuns_by_a_worn_trigger_from_a_bullet_or_an_effect_alike() {
    let tagged = |mut prefab: Prefab, tag: bool| {
        prefab.tags = if tag {
            vec![STUN_TAG.to_owned()]
        } else {
            Vec::new()
        };
        prefab
    };
    let plain = || returner(10.0, hit(100, ""), no_damage(0));
    let mut none = hit(0, "");
    none.hit.damage_type = NEVER_APPLIED;
    let entry = || {
        let detail = EffectDetail::Damage(Box::new(DamageOverTime {
            start: hit(100, ""),
            end: none.clone(),
            tick: none.clone(),
            interval: 0.5,
            ..over_time()
        }));
        effect(ENTRY, 0x138, 0.5, &[], detail)
    };
    assert!(stuns(tagged(plain(), true), Prefab::default()));
    assert!(!stuns(tagged(plain(), false), Prefab::default()));
    assert!(stuns(aura_bullet(), tagged(entry(), true)));
    assert!(!stuns(aura_bullet(), tagged(entry(), false)));
}

/// A rig of a charm whose 0x12C fires at a save and a familiar for slot type 28, Alice and Bob in a
/// PvP world.
fn fairy_rig() -> (Rig, EntityId, EntityId) {
    let (charm, on_save) = worn_trigger(ON_SAVE, PAYLOAD, |heard| {
        (heard.on_saved, heard.cooldown) = (true, 20.0);
    });
    let payload = EffectDetail::Apply(ApplyEffects {
        effects: [SHIELD, CURE, HIDE].map(prefab_key).to_vec(),
        ..ApplyEffects::default()
    });
    let cure = EffectDetail::Heal {
        heal: HealingParameters {
            health_share: 0.5,
            ..HealingParameters::default()
        },
        resets_save: false,
    };
    let hide = EffectDetail::SlotHide(SlotHide {
        slot: 28,
        reason: 1,
        hides: true,
    });
    let prefabs = vec![
        on_save,
        effect(PAYLOAD, 0x5C, f32::MIN, &[], payload),
        effect(SHIELD, 0x1D2, 5.0, &[], EffectDetail::Bare),
        effect(CURE, 0x1D6, f32::MIN, &[], cure),
        effect(HIDE, 0x298, 2.0, &[], hide),
    ];
    let fairy = AbilityUse {
        path: prefab_key(FAIRY),
        components: vec![0x9A],
        slot_type: Some(28),
        kind: UseKind::Other(0x9A),
        familiar: Some(prefab_key(FAIRY_NPC)),
        ..AbilityUse::default()
    };
    let mut rig = Rig::new(vec![charm, fairy], prefabs);
    let (alice, bob) = (rig.join(1), rig.join(2));
    pvp(&mut rig.registry, &mut rig.store, rig.world);
    (rig, alice, bob)
}

/// `from` lands a blow that kills at `ms`: the next tick's events, what they add to `holder`.
fn lethal_blow(
    rig: &mut Rig,
    from: u64,
    holder: EntityId,
    ms: u64,
) -> (Vec<Outgoing>, Vec<String>) {
    let lethal = flat_hit(1_000_000);
    let now = rig.at(ms);
    rig.registry
        .strike(
            SessionId(from),
            Strike::Ability,
            Some(&lethal),
            now,
            &|_| true,
        )
        .unwrap();
    let events = rig.registry.tick(rig.at(ms + 40));
    let adds = to(&events, 2).into_iter().filter_map(|event| match event {
        WorldEvent::EffectAdded {
            holder: on, prefab, ..
        } if *on == holder => Some(prefab.clone()),
        _ => None,
    });
    let adds = adds.collect();
    (events, adds)
}

/// Final Fairy, made up: a save on a wearer brings its payload; another inside its cooldown saves
/// alone; a save on one who wears nothing brings nothing.
#[test]
fn a_death_save_brings_a_wearers_payload_at_most_once_in_its_cooldown() {
    let (mut rig, alice, bob) = fairy_rig();
    let now = rig.at(0);
    rig.registry
        .wear(SessionId(1), vec![(1, prefab_key(CHARM))], Vec::new(), now);
    let share = |rig: &Rig, session| {
        let health = rig.registry.player_health(SessionId(session)).unwrap();
        health.now / health.max
    };
    let hidden = |events: &[Outgoing]| -> Vec<i64> {
        let told = to(events, 2).into_iter();
        told.filter_map(|event| match event {
            WorldEvent::SlotHidden {
                player,
                slot: 28,
                mask,
            } if *player == alice => Some(*mask),
            _ => None,
        })
        .collect()
    };
    let (events, adds) = lethal_blow(&mut rig, 2, alice, 10);
    assert_eq!(adds, [SHIELD, CURE, HIDE].map(prefab_key), "{events:?}");
    assert!(share(&rig, 1) >= 0.5, "the heal");
    assert_eq!(hidden(&events), [1]);
    // From half health, saved again inside 20 s: 1 health and nothing more.
    let (again, adds) = lethal_blow(&mut rig, 2, alice, 1_000);
    assert!(adds.is_empty(), "{again:?}");
    assert!((0.0..0.5).contains(&share(&rig, 1)) && share(&rig, 1) > 0.0);
    // The hide ends with its life, and its flags go.
    assert_eq!(hidden(&ticks(&mut rig, 2_000, 2_200)), [0]);
    // Bob wears nothing: saved, and no payload.
    let (saved, adds) = lethal_blow(&mut rig, 1, bob, 2_300);
    assert!(adds.is_empty(), "{saved:?}");
    assert!(share(&rig, 2) > 0.0);
}

/// A familiar follows beside a pet, goes for a hide and comes back, and goes off the bar.
#[test]
fn a_familiar_follows_beside_a_pet_and_goes_for_a_hide_and_off_the_bar() {
    let (mut rig, alice, _) = fairy_rig();
    let spawned = |events: &[Outgoing]| -> Vec<EntityId> {
        let told = to(events, 2).into_iter();
        told.filter_map(|event| match event {
            WorldEvent::AllySpawned(view) if view.npc == prefab_key(FAIRY_NPC) => Some(view.ally),
            _ => None,
        })
        .collect()
    };
    let gone = |events: &[Outgoing]| -> Vec<EntityId> {
        let told = to(events, 2).into_iter();
        told.filter_map(|event| match event {
            WorldEvent::AllyGone { ally, .. } => Some(*ally),
            _ => None,
        })
        .collect()
    };
    let worn = vec![(2, prefab_key(FAIRY))];
    rig.registry.wear(SessionId(1), worn, Vec::new(), rig.at(0));
    let [fairy] = spawned(&rig.tick(40))[..] else {
        panic!("one familiar");
    };
    assert!(spawned(&rig.tick(80)).is_empty());
    // A pet stands beside it, and a newcomer is shown both; its player walks off, and both go.
    let npc = Some("collections/pet/zq_npc".to_owned());
    let (pet, _) = rig
        .registry
        .set_ally(SessionId(1), npc, rig.at(100))
        .unwrap();
    let pet = pet.unwrap();
    let shown = rig.registry.show_allies(SessionId(2), rig.at(100)).unwrap();
    assert_eq!((spawned(&shown), shown.len()), (vec![fairy], 2));
    rig.place(1, 15.5, 0.5);
    let moved = rig.tick(140);
    let set_off = |who: EntityId| {
        let told = to(&moved, 2);
        told.iter()
            .any(|event| matches!(event, WorldEvent::AllyMoved { ally, .. } if *ally == who))
    };
    assert!(set_off(fairy) && set_off(pet), "{moved:?}");
    // The hide takes it away, not the pet, and its end brings a new one.
    rig.outside(200, |instance, now| {
        instance.apply_effect((alice, alice, None), HIDE, Via::Applier, now)
    });
    assert_eq!(gone(&rig.tick(240)), [fairy]);
    let back = ticks(&mut rig, 280, 2_400);
    let [fairy] = spawned(&back)[..] else {
        panic!("it came back: {back:?}");
    };
    assert!(gone(&back).is_empty());
    // A leave takes both; back and off the bar it goes.
    let left = rig.registry.leave(&mut rig.store, SessionId(1)).unwrap();
    assert_eq!(gone(&left.events), [pet, fairy]);
    rig.join(1);
    let worn = vec![(2, prefab_key(FAIRY))];
    rig.registry
        .wear(SessionId(1), worn, Vec::new(), rig.at(2_500));
    let [fairy] = spawned(&rig.tick(2_540))[..] else {
        panic!("one familiar");
    };
    rig.registry
        .wear(SessionId(1), Vec::new(), Vec::new(), rig.at(2_600));
    assert_eq!(gone(&rig.tick(2_640)), [fairy]);
}

// a walking minion

use super::turret::NO_AGGRO;
use crate::data::Ai;
use crate::mobs::MobState;

/// A rig whose player 1 wears [`RING_KEY`] throwing one chicken: a `meleeBasic` minion, full at its
/// birth, of made-up numbers, alive 12 s.
fn chicken_rig() -> (Rig, EntityId) {
    wearing_chicken(&[], Vec::new(), |content| content)
}

/// [`chicken_rig`] with the f14 `mods`, `also` beside it and its content changed by `change`.
fn wearing_chicken(
    mods: &[&str],
    also: Vec<Prefab>,
    change: impl FnOnce(WorldContent) -> WorldContent,
) -> (Rig, EntityId) {
    let ring = Ring {
        radius: 1.0,
        velocity: [0.0, 4.0, 3.0],
        offset: [0.0, 0.5, 0.0],
    };
    wearing_ring_in((ring, 1), (chicken(), 12.0), (&[], also), (mods, change))
}

/// A `meleeBasic` minion, full at its birth, of made-up numbers.
fn chicken() -> Prefab {
    let mut stats = vec![0.0; STAT_COUNT];
    stats[0] = 50.0;
    stats[2] = 100.0;
    stats[8] = 60.0;
    stats[12] = 1.0;
    stats[24] = 1.0;
    stats[27] = 1.0;
    Prefab {
        kind: 0x58,
        components: vec![0x02, 0x0E, 0x16, 0x2A, 0x2E, 0x56, 0x142, 0xDE],
        health: Some(-1.0),
        stats: Some(stats),
        bounds: Some([0.5, 1.0, 0.5]),
        behaviour: Some(Behaviour {
            class: "meleeBasic".into(),
            reach: 2.0,
            give_up: 1.0,
            ..Behaviour::DEFAULT
        }),
        search: Some(14.0),
        action_time: Some(0.5),
        slots: Some(16),
        sequences: vec![Sequence {
            abilities: vec!["abilities/test/chicken_peck".into()],
            weight: 1,
            condition: None,
        }],
        tags: vec![NO_AGGRO.into()],
        ..Prefab::default()
    }
}

/// A [`standing_mob`] of 1e9 health.
fn unhurt_standing_mob() -> MobSeed {
    MobSeed {
        max_health: 1e9,
        ..standing_mob()
    }
}

/// [`testmob`] that stands where it is born, whoever comes near.
fn standing_mob() -> MobSeed {
    let seed = testmob();
    MobSeed {
        search: 0.0,
        ai: Ai {
            p_start: 0.0,
            p_turn: 0.0,
            ..seed.ai
        },
        ..seed
    }
}

/// The path of a use of `ability` at the feet, of `duration` and the text `events`.
fn swing_path(ability: &str, duration: f32, events: &[(f32, &str)]) -> SwingPath {
    let pose = |time| SwingSample {
        time,
        position: [0.0; 3],
        orientation: [0.0, 0.0, 0.0, 1.0],
    };
    SwingPath {
        ability: prefab_key(ability),
        state: "melee".into(),
        variant: "melee".into(),
        animation: String::new(),
        bone: String::new(),
        duration,
        at_attack_speed: false,
        events: events.iter().map(|&(at, e)| (at, e.to_owned())).collect(),
        samples: vec![pose(0.0), pose(duration)],
    }
}

/// A brain's melee `ability`, off a bone, of the hit `hit` in `shape`.
fn brain_swing(ability: &str, hit: DamageInfo, shape: MeleeShape, cooldown: f64) -> Prefab {
    let hit = DamageParameters {
        hit,
        on_hit: String::new(),
        second_effect: String::new(),
    };
    Prefab {
        path: prefab_key(ability),
        hits: vec![(0x6C, 0, hit)],
        melee: Some(MeleeVolume { shape, bone: None }),
        swing: Some(Box::new(BrainSwing {
            state: "melee".into(),
            cooldown,
            ..BrainSwing::default()
        })),
        ..Prefab::default()
    }
}

/// A sequence of `abilities` of `weight`.
fn brain_sequence(abilities: &[&str], weight: u32) -> Sequence {
    Sequence {
        abilities: abilities.iter().map(|&path| path.to_owned()).collect(),
        weight,
        condition: None,
    }
}

/// What a rig told session 1 of a walker (at, ...).
#[derive(Default)]
struct WalkerRun {
    /// Its uses, by slot.
    uses: Vec<(u64, u8)>,
    /// Its abilities told cooled.
    cooled: Vec<(u64, String)>,
    /// Its hits: the target and the amount.
    hits: Vec<(u64, EntityId, f64)>,
    /// Its bullets' births: their velocity.
    shots: Vec<(u64, [f32; 3])>,
    /// The blocks worn.
    worn: Vec<BlockPos>,
    /// Who took an effect of it.
    marked: Vec<EntityId>,
    /// The highest its feet were told, −∞ if never.
    highest: f32,
}

/// [`WalkerRun`] of the walker `id`, `ticks` each 40 ms, its dice landing at `roll` at each.
fn walker_run(rig: &mut Rig, id: EntityId, roll: f32, ticks: std::ops::Range<u64>) -> WalkerRun {
    let mut run = WalkerRun {
        highest: f32::NEG_INFINITY,
        ..WalkerRun::default()
    };
    for tick in ticks {
        let ms = 10 + tick * 40;
        rig.instance().sim.dice = Dice::landing_at(roll);
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::MinionUsed { minion, slot } if *minion == id => {
                    run.uses.push((ms, *slot));
                }
                WorldEvent::MinionCooled { minion, path } if *minion == id => {
                    run.cooled.push((ms, path.clone()));
                }
                WorldEvent::MobHit {
                    mob,
                    attacker,
                    amount,
                    ..
                } if *attacker == id => run.hits.push((ms, *mob, *amount)),
                WorldEvent::BulletFired {
                    owner, velocity, ..
                } if *owner == id => run.shots.push((ms, *velocity)),
                WorldEvent::BlockDamaged { pos, .. } => run.worn.push(*pos),
                WorldEvent::EffectAdded { holder, caster, .. } if *caster == id => {
                    run.marked.push(*holder);
                }
                WorldEvent::MobMoved { mob, position, .. } if *mob == id => {
                    run.highest = run.highest.max(position[1]);
                }
                _ => {}
            }
        }
    }
    run
}

/// A chicken walks to the nearest foe past a `noaggro` one, stops at its reach, goes at 12 s.
#[test]
fn a_chicken_falls_walks_to_the_nearest_foe_stops_at_its_reach_and_goes_with_its_life() {
    let (mut rig, alice) = chicken_rig();
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let ignored = MobSeed {
        prefab: Some(Arc::new(Prefab {
            path: "npc/test/ignored".into(),
            tags: vec![NO_AGGRO.into()],
            ..Prefab::default()
        })),
        ..standing_mob()
    };
    rig.mob_at(ignored, 5.5, 0.5);
    let far = rig.mob_at(standing_mob(), 12.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let view = sown(&told)[0].clone();
    assert_ne!(view.velocity, [0.0; 3]);
    assert_eq!((view.health, view.start), (Some(100.0), None));
    let id = view.entity;
    let (mut chases, mut stops, mut used, mut rose) = (Vec::new(), Vec::new(), 0, false);
    let (mut nearer, mut gone_at) = (None, None);
    for tick in 1..320u64 {
        // A mob comes nearer than the one it stands at.
        if tick == 150 {
            nearer = Some(rig.mob_at(standing_mob(), 10.5, 0.5));
        }
        let ms = 10 + tick * 40;
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::WalkerState { minion, state, .. } if *minion == id => {
                    chases.push(*state);
                }
                WorldEvent::MobVelocity { mob, velocity } if *mob == id => {
                    rose |= velocity[1] > 0.0;
                }
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    ..
                } if *mob == id && *velocity == [0.0; 3] => stops.push(*position),
                WorldEvent::MinionUsed { minion, .. } if *minion == id => used += 1,
                WorldEvent::AbilityEntityGone { entity, .. } if *entity == id => {
                    gone_at.get_or_insert(ms);
                }
                _ => {}
            }
        }
    }
    assert!(rose, "told its velocity on its way up");
    let chase = |target| MobState::Chase { target };
    assert_eq!(chases, [chase(far), chase(nearer.unwrap())]);
    let stop = stops
        .iter()
        .find(|at| (at[0] - 12.5).hypot(at[2] - 0.5) <= 2.0);
    assert!(stop.is_some_and(|at| near(at[1], GROUND)), "{stops:?}");
    assert!(used > 2, "one use a 0.5 s action, {used}");
    assert!(
        (12_000..12_100).contains(&(gone_at.unwrap() - 10)),
        "{gone_at:?}"
    );
}

/// A chicken beside another player makes no target of a player: with no mob near, it wanders at a
/// walk and fights no one, in a world without PvP.
#[test]
fn a_chicken_makes_no_foe_of_a_player_and_wanders_at_a_walk() {
    let (mut rig, alice) = chicken_rig();
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    rig.place(2, 4.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let id = sown(&told)[0].entity;
    let mut walked = false;
    for tick in 1..290u64 {
        for event in to(&rig.tick(10 + tick * 40), 1) {
            match event {
                WorldEvent::WalkerState { minion, .. }
                | WorldEvent::MinionUsed { minion, .. }
                | WorldEvent::PlayerHurt {
                    attacker: minion, ..
                } => {
                    assert_ne!(*minion, id, "{event:?}");
                }
                WorldEvent::MobMoved { mob, velocity, .. }
                    if *mob == id && *velocity != [0.0; 3] =>
                {
                    assert!(near(velocity[0].hypot(velocity[2]), 6.0 * 0.3));
                    walked = true;
                }
                _ => {}
            }
        }
    }
    assert!(walked);
}

/// A walker nearer its target than its 0xDE f0 backs away, then stands at or under its hold.
#[test]
fn a_walker_too_near_its_target_backs_away_and_stands_within_its_hold() {
    let creature = Prefab {
        behaviour: Some(Behaviour {
            class: "meleeBasic".into(),
            reach: 2.0,
            near: 1.5,
            give_up: 1.0,
            ..Behaviour::DEFAULT
        }),
        ..chicken()
    };
    let ring = still_ring(1.0);
    let (mut rig, alice) = wearing_ring_in(
        (ring, 1),
        (creature, 12.0),
        (&[], Vec::new()),
        (&[], |content: WorldContent| content),
    );
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let view = sown(&told)[0].clone();
    let mob = rig.mob_at(standing_mob(), view.position[0] + 0.5, view.position[2]);
    let now = rig.at(0);
    let foe = rig.instance().sim.at(mob, now).unwrap();
    assert!(crate::mobs::distance(view.position, foe) < 1.5);
    let (mut backed, mut stood) = (false, None);
    for tick in 1..100u64 {
        for event in to(&rig.tick(10 + tick * 40), 1) {
            if let WorldEvent::MobMoved {
                mob,
                position,
                velocity,
                ..
            } = event
                && *mob == view.entity
            {
                backed |= velocity[0] < 0.0;
                stood = (*velocity == [0.0; 3]).then_some(*position);
            }
        }
    }
    assert!(backed, "it moves off the mob");
    let stood = stood.expect("it stops");
    let away = crate::mobs::distance(stood, foe);
    // Its hold, reach² − 0.3 × (reach² − near²).
    assert!((1.5..=3.475f32.sqrt()).contains(&away), "{away}");
}

/// EV14: a `minionShooter` (the Tomb Raiser's pet3, f0 3, f1 6, f3 0) runs into its f1 and there
/// stands or circles its target as a `shootattack` does, never running off past it.
#[test]
fn pet3_circles_its_target_within_f1() {
    let creature = Prefab {
        behaviour: Some(Behaviour {
            class: Behaviour::MINION_SHOOTER.into(),
            near: 3.0,
            reach: 6.0,
            give_up: 5.0,
            back_away: 0.0,
            follow: 1.0,
            wide: None,
        }),
        ..chicken()
    };
    let (mut rig, alice) = wearing_ring_in(
        (still_ring(1.0), 1),
        (creature, 60.0),
        (&[], Vec::new()),
        (&[], |content: WorldContent| content),
    );
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let view = sown(&told)[0].clone();
    let mob = rig.mob_at(
        unhurt_standing_mob(),
        view.position[0] + 12.0,
        view.position[2],
    );
    let now = rig.at(0);
    let foe = rig.instance().sim.at(mob, now).unwrap();
    let (mut within, mut sideways, mut farthest) = (false, 0, 0.0f32);
    for tick in 1..1_000u64 {
        for event in to(&rig.tick(10 + tick * 40), 1) {
            let WorldEvent::MobMoved {
                mob: moved,
                position,
                velocity,
                ..
            } = event
            else {
                continue;
            };
            if *moved != view.entity {
                continue;
            }
            let away = crate::mobs::distance(*position, foe);
            within |= away <= 6.0;
            if !within {
                continue;
            }
            farthest = farthest.max(away);
            // Moving at a right angle to the line to its target: circling.
            let speed = velocity[0].hypot(velocity[2]);
            let (dx, dz) = (foe[0] - position[0], foe[2] - position[2]);
            let along = (velocity[0] * dx + velocity[2] * dz) / (speed * dx.hypot(dz));
            if speed > 0.0 && along.abs() < 0.3 {
                sideways += 1;
            }
        }
    }
    assert!(within, "it runs into its f1");
    assert!(sideways > 0, "it circles its target");
    assert!(farthest <= 6.5, "it keeps within its f1: {farthest}");
}

/// A chicken's use hits each mob in its shape once per use, with its stats under its spawn's mod.
#[test]
fn a_chicken_hits_what_its_use_reaches_once_a_use_with_its_stats_under_its_spawns_mod() {
    const MOD: &str = "abilities/test/chicken_mod";
    const PECK: &str = "abilities/test/chicken_peck";
    let modifier = modifier(12, 1, 1.0, "minionmod");
    let stats = EffectDetail::Stats(StatEffect {
        modifiers: vec![modifier],
        holder_is_source: false,
    });
    let hit = DamageInfo {
        damage_type: 0,
        factor: 2.0,
        text: 4,
        ..DamageInfo::DEFAULT
    };
    let peck = Prefab {
        path: prefab_key(PECK),
        hits: vec![(
            0x6C,
            0,
            DamageParameters {
                hit,
                on_hit: String::new(),
                second_effect: String::new(),
            },
        )],
        melee: Some(MeleeVolume {
            shape: MeleeShape::Sphere { radius: 2.0 },
            bone: None,
        }),
        swing: Some(Box::new(BrainSwing {
            state: "melee".into(),
            slow: Some(0.5),
            ..BrainSwing::default()
        })),
        ..Prefab::default()
    };
    let path = swing_path(PECK, 0.8, &[(0.2, "hit_begin"), (0.6, "hit_end")]);
    let (mut rig, alice) = wearing_chicken(
        &[MOD],
        vec![effect(MOD, 0x110, -1.0, &[], stats), peck],
        |mut content| {
            let key = (prefab_key(THROWN), prefab_key(PECK));
            // Another creature's swing of the same ability, with no window, is not this one's.
            let other = (prefab_key("abilities/other"), prefab_key(PECK));
            let others = swing_path(PECK, 0.8, &[]);
            content.swings = [(key, path), (other, others)].into_iter().collect();
            content
        },
    );
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(standing_mob(), 6.5, 0.5);
    let far = rig.mob_at(standing_mob(), 60.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let id = sown(&told)[0].entity;
    let sheet = to(&told, 1).into_iter().find_map(|event| match event {
        WorldEvent::MobSheetChanged { mob, change } if *mob == id => Some(change.clone()),
        _ => None,
    });
    let sheet = sheet.expect("told in its birth's frame");
    assert_eq!((sheet.added[0].0, sheet.size), (2, 1));
    assert_eq!(sheet.added[0].1.modifier.stat, 12);
    let (mut uses, mut slows, mut hits) = (Vec::new(), Vec::new(), Vec::new());
    for tick in 1..150u64 {
        let ms = 10 + tick * 40;
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::MinionUsed { minion, .. } if *minion == id => uses.push(ms),
                WorldEvent::MobCast { mob, slow, .. } if *mob == id => slows.push((ms, *slow)),
                WorldEvent::MobHit {
                    mob,
                    attacker,
                    amount,
                    text,
                    owner,
                    ..
                } if *attacker == id => {
                    assert_eq!((*text, *owner), (4, Some(alice)));
                    hits.push((ms, *mob, *amount));
                }
                _ => {}
            }
        }
    }
    assert!(uses.len() >= 2, "{uses:?}");
    assert!(uses[1] - uses[0] >= 800, "a use plays out: {uses:?}");
    assert_eq!(slows[0], (uses[0], Some(0.5)));
    assert_eq!(slows[1].1, None);
    assert!((800..880).contains(&(slows[1].0 - uses[0])), "{slows:?}");
    let in_use = |use_at: u64| {
        hits.iter()
            .filter(move |hit| (use_at..use_at + 800).contains(&hit.0))
    };
    let first: Vec<_> = in_use(uses[0]).collect();
    assert_eq!(first.len(), 1, "{hits:?}");
    assert!((200..=240).contains(&(first[0].0 - uses[0])), "{hits:?}");
    assert_eq!(first[0].1, mob);
    assert!(hits.iter().all(|hit| hit.1 != far));
    assert_eq!(in_use(uses[1]).count(), 1, "{hits:?}");
    // Its stat 0 × f12 × stat 12, its 1 and the mod's 1.
    assert_eq!(first[0].2, 200.0, "{hits:?}");
}

/// A creature draws a sequence by weight and uses each ability in turn in its own slot.
#[test]
fn a_creature_draws_a_sequence_by_weight_and_uses_each_ability_in_turn_in_its_slot() {
    const CUT: &str = "abilities/test/creature_cut";
    const STOMP: &str = "abilities/test/creature_stomp";
    const FLING: &str = "abilities/test/creature_fling";
    const STAR: &str = "abilities/test/creature_star";
    let damage = |factor| DamageInfo {
        damage_type: 0,
        factor,
        text: 4,
        ..DamageInfo::DEFAULT
    };
    let stomped = DamageInfo {
        block_damage: 10,
        power: Some(500),
        ..damage(3.0)
    };
    let wedge = MeleeShape::Wedge {
        near: 4.0,
        far: 4.0,
        length: 8.0,
        height: 2.0,
    };
    let cut = brain_swing(CUT, damage(2.0), MeleeShape::Sphere { radius: 6.0 }, 0.0);
    let UseKind::Shooter(thrower) = shooter(10.0, 2.0).kind else {
        unreachable!()
    };
    let fling = Prefab {
        path: prefab_key(FLING),
        shooter: Some(Box::new(Shooter {
            bullets: vec![STAR.into()],
            ..thrower
        })),
        ..Prefab::default()
    };
    let star = projectile(STAR, 0x40F, None, hit(0, ""), 0.0);
    let run = |roll, mobs: bool| {
        let creature = Prefab {
            sequences: vec![
                brain_sequence(&[CUT, STOMP], 2),
                brain_sequence(&[CUT], 1),
                brain_sequence(&[FLING], 1),
            ],
            ..chicken()
        };
        let ring = still_ring(1.0);
        let stomp = brain_swing(STOMP, stomped, wedge, 0.0);
        let swings = [
            (
                CUT,
                swing_path(CUT, 0.4, &[(0.1, "hit_begin"), (0.2, "hit_end")]),
            ),
            (STOMP, swing_path(STOMP, 0.8, &[(0.2, "hit"), (0.4, "hit")])),
        ];
        let shot = ShotEvent {
            time: 0.2,
            origin: [0.0, 1.0, 0.0],
        };
        let times = ShotTimes {
            duration: 0.5,
            interruptible: None,
            shots: vec![shot],
            sides: false,
        };
        let (mut rig, alice) = wearing_ring_in(
            (ring, 1),
            (creature, 12.0),
            (&[], vec![cut.clone(), stomp, fling.clone(), star.clone()]),
            (&[], |mut content: WorldContent| {
                content.swings = swings
                    .into_iter()
                    .map(|(ability, path)| ((prefab_key(THROWN), prefab_key(ability)), path))
                    .collect();
                content.shots = [((prefab_key(THROWN), prefab_key(FLING)), times)]
                    .into_iter()
                    .collect();
                content
            }),
        );
        rig.join(2);
        rig.place(1, 0.5, 0.5);
        let mob = rig.mob_at(standing_mob(), 4.5, 0.5);
        let told = if mobs {
            rig.spawn(EntitySpawn::new(THROWN, [2.5, GROUND, 0.5], mob), 10)
        } else {
            ring_key(&mut rig, alice, 10)
        };
        let view = sown(&told)[0].clone();
        let filled: Vec<&str> = view.items.iter().map(|(_, path)| path.as_str()).collect();
        assert_eq!(
            (filled.as_slice(), view.slots),
            (&[CUT, STOMP, FLING][..], 16)
        );
        let run = walker_run(&mut rig, view.entity, roll, 1..100);
        (mob, run)
    };
    // 0.1 × 4 lands in the first, of weight 2.
    let (mob, first) = run(0.1, false);
    let uses = &first.uses;
    assert_eq!(
        uses[..4].iter().map(|used| used.1).collect::<Vec<_>>(),
        [0, 1, 0, 1]
    );
    assert!((400..480).contains(&(uses[1].0 - uses[0].0)), "{uses:?}");
    assert!(first.shots.is_empty(), "{:?}", first.shots);
    let within = |from: u64, to: u64| {
        first
            .hits
            .iter()
            .filter(move |hit| (from..to).contains(&hit.0))
            .map(|hit| (hit.1, hit.2))
            .collect::<Vec<_>>()
    };
    assert_eq!(within(uses[0].0, uses[1].0), [(mob, 100.0)]);
    // Its two `hit`s take the mob once; a player's walker wears no block.
    assert_eq!(within(uses[1].0, uses[2].0), [(mob, 150.0)]);
    assert!(first.worn.is_empty(), "{:?}", first.worn);
    // The same creature cast by a mob wears each block of its stomp once.
    let (_, mobs) = run(0.1, true);
    let stomps = mobs.uses.iter().filter(|used| used.1 == 1).count();
    let in_stomp = mobs.worn.len() / stomps.max(1);
    assert!(in_stomp > 0, "{:?} {:?}", mobs.uses, mobs.worn);
    let once: BTreeSet<_> = mobs.worn.iter().take(in_stomp).collect();
    assert_eq!(once.len(), in_stomp, "{:?}", mobs.worn);
    // 0.6 × 4 in the second.
    let (_, second) = run(0.6, false);
    assert!(second.uses.iter().take(4).all(|used| used.1 == 0));
    assert!(second.shots.is_empty() && second.worn.is_empty());
    // 0.9 × 4 in the third: its one bullet at its shot event, at the mob.
    let (_, third) = run(0.9, false);
    assert!(third.uses.iter().take(3).all(|used| used.1 == 2));
    assert!(third.hits.is_empty(), "{:?}", third.hits);
    let shots = &third.shots;
    assert_eq!(
        shots.iter().filter(|shot| shot.0 < third.uses[1].0).count(),
        1,
        "{shots:?}"
    );
    assert!((200..=240).contains(&(shots[0].0 - third.uses[0].0)));
    assert!(shots[0].1[0] > 9.0, "at the mob: {shots:?}");
}

/// A `minionMelee` of `also` beside its usual components with a 1.5 s type-4 strike at a mob 4
/// blocks from its owner: what it told, and the mob.
fn cooling_creature(also: &[u64]) -> (WalkerRun, EntityId) {
    const STRIKE: &str = "abilities/test/creature_strike";
    let strike = DamageInfo {
        damage_type: 4,
        factor: 2.0,
        text: 4,
        ..DamageInfo::DEFAULT
    };
    let mut swing = brain_swing(STRIKE, strike, MeleeShape::Sphere { radius: 6.0 }, 1.5);
    swing.hits[0].2.on_hit = prefab_key(MARK);
    let marks = EffectDetail::Stats(StatEffect {
        modifiers: Vec::new(),
        holder_is_source: false,
    });
    let mark = effect(MARK, 0x110, 5.0, &[], marks);
    let base = chicken();
    let creature = Prefab {
        components: [base.components.as_slice(), also].concat(),
        behaviour: Some(Behaviour {
            class: "minionMelee".into(),
            reach: 2.0,
            give_up: 1.0,
            ..Behaviour::DEFAULT
        }),
        sequences: vec![brain_sequence(&[STRIKE], 1)],
        ..base
    };
    let path = swing_path(STRIKE, 0.3, &[(0.1, "hit")]);
    let ring = still_ring(1.0);
    let gear = ClassGear {
        preferred_damage_type: Some(0),
        ..ClassGear::default()
    };
    let (mut rig, alice) = wearing_ring_in(
        (ring, 1),
        (creature, 12.0),
        (&[], vec![swing, mark]),
        (&[], |mut content: WorldContent| {
            content.swings = [((prefab_key(THROWN), prefab_key(STRIKE)), path)]
                .into_iter()
                .collect();
            content.with_class_gear([("knight".to_owned(), gear)].into_iter().collect())
        }),
    );
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(standing_mob(), 4.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let id = sown(&told)[0].entity;
    (walker_run(&mut rig, id, 0.5, 1..120), mob)
}

/// A minion's type-4 hit is its owner's class's, and an f23 cooling holds its next use.
#[test]
fn a_cooling_ability_holds_the_creature_and_a_type_4_hit_lands_as_its_owners_class() {
    let (run, mob) = cooling_creature(&[0x112]);
    assert!(run.uses.len() >= 2, "{:?}", run.uses);
    for (pair, cooled) in run.uses.windows(2).zip(&run.cooled) {
        assert!(
            (1500..1640).contains(&(pair[1].0 - pair[0].0)),
            "{:?}",
            run.uses
        );
        assert!(
            cooled.0 - pair[0].0 >= 1500 && cooled.0 <= pair[1].0,
            "{cooled:?}"
        );
        assert_eq!(cooled.1, "abilities/test/creature_strike");
    }
    assert!(run.cooled.len() + 1 >= run.uses.len(), "{:?}", run.cooled);
    assert_eq!((run.hits[0].1, run.hits[0].2), (mob, 100.0));
    assert_eq!(run.marked[0], mob);
    let (run, _) = cooling_creature(&[]);
    assert!(
        run.uses.len() >= 2 && run.cooled.is_empty(),
        "{:?}",
        run.cooled
    );
}

// a walker's channel and its drain

use libretrv_content::tables::{BrainShape, ChannelUse, Drain};

const FLAME: &str = "abilities/test/minion_flame";
const DRAIN: &str = "abilities/test/minion_drain";

/// A `minionMelee` channelling flames, tagged `tags`, with a drain of 8 a second, and a mob if
/// `mob`: the rig and the minion.
fn flaming_creature(tags: &[&str], mob: bool, more: Vec<Prefab>) -> (Rig, EntityId) {
    let hit = DamageParameters {
        hit: DamageInfo {
            damage_type: 0,
            factor: 0.1,
            ..DamageInfo::DEFAULT
        },
        on_hit: String::new(),
        second_effect: String::new(),
    };
    let flame = Prefab {
        path: prefab_key(FLAME),
        components: vec![0x184],
        hits: vec![(0x184, 6, hit)],
        channel: Some(Box::new(ChannelUse {
            state: "melee".into(),
            volume: Some(MeleeVolume {
                shape: MeleeShape::Sphere { radius: 3.0 },
                bone: None,
            }),
            period: 0.25,
            mods: Vec::new(),
            cooldown: 0.0,
            at_event: true,
            most: 50,
            heal: HealingParameters::default(),
            unread: false,
        })),
        ..Prefab::default()
    };
    let drain = Drain {
        period: 1.0,
        health: 8,
        ..Drain::default()
    };
    let drain = effect(DRAIN, 0x25E, -1.0, &[], EffectDetail::Drain(drain));
    let base = chicken();
    let creature = Prefab {
        components: [base.components.as_slice(), &[0x140]].concat(),
        behaviour: Some(Behaviour {
            class: "minionMelee".into(),
            reach: 2.0,
            give_up: 1.0,
            ..Behaviour::DEFAULT
        }),
        sequences: vec![brain_sequence(&[FLAME], 1)],
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: vec![prefab_key(DRAIN)],
        }),
        tags: [&[NO_AGGRO][..], tags]
            .concat()
            .iter()
            .map(|&t| t.into())
            .collect(),
        ..base
    };
    let path = swing_path(FLAME, 10.0, &[(0.1, "start_fire")]);
    let ring = still_ring(1.0);
    let (mut rig, alice) = wearing_ring_in(
        (ring, 1),
        (creature, 30.0),
        (&[], [vec![flame, drain], more].concat()),
        (&[], |mut content: WorldContent| {
            content.swings = [((prefab_key(THROWN), prefab_key(FLAME)), path)]
                .into_iter()
                .collect();
            content
        }),
    );
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    if mob {
        rig.mob_at(standing_mob(), 4.5, 0.5);
    }
    let told = ring_key(&mut rig, alice, 10);
    let id = sown(&told)[0].entity;
    (rig, id)
}

/// A walker channels flames within its reach, and its drain kills it at 12 s.
#[test]
fn a_walkers_channel_flames_within_its_reach_and_its_drain_ends_it_at_12_s() {
    let (mut rig, id) = flaming_creature(&[], true, Vec::new());
    assert!(rig.view().content().abilities.engine_ready(CHARM));
    let (mut used, mut hits, mut health, mut deaths, mut gone) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), None);
    for tick in 1..340u64 {
        let ms = 10 + tick * 40;
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::MinionUsed { minion, .. } if *minion == id => used.push(ms),
                WorldEvent::MobHit { attacker, .. } if *attacker == id => hits.push(ms),
                WorldEvent::MobHealth { mob, health: now } if *mob == id => {
                    health.push((ms, *now));
                }
                WorldEvent::MobHit { mob, died, .. } if *mob == id => deaths.push((ms, *died)),
                WorldEvent::AbilityEntityGone { entity, .. } if *entity == id => {
                    gone.get_or_insert(ms);
                }
                WorldEvent::ExperienceGained { .. } => panic!("a kill at {ms}"),
                _ => {}
            }
        }
    }
    // The channel: 14 ticks of its first use, 0.25 s apart from 0.1 s in, none from 3.6 s on.
    assert!(used.len() >= 2, "{used:?}");
    let first: Vec<u64> = (hits.iter())
        .map(|&ms| ms - used[0])
        .filter(|&since| since < used[1] - used[0])
        .collect();
    assert_eq!(first.len(), 14, "{first:?}");
    assert!((100..140).contains(&first[0]), "{first:?}");
    assert!(
        first
            .windows(2)
            .all(|pair| (210..=290).contains(&(pair[1] - pair[0])))
    );
    assert!(used[1] - used[0] >= 3_600, "{used:?}");
    // The drain: 92 at its birth, 84 at 1 s down to 4 at 11 s, then its death at 12 s, told once.
    let born = 10;
    let expected: Vec<(u64, f64)> = (1..=11)
        .map(|n: u32| (born + 1_000 * u64::from(n), 92.0 - 8.0 * f64::from(n)))
        .collect();
    assert_eq!(health, expected);
    assert_eq!(deaths, [(born + 12_000, true)]);
    assert_eq!(gone, Some(born + 12_080));
    // Tagged `nodrain`, it is untouched at 20 s.
    let (mut rig, id) = flaming_creature(&["nodrain"], false, Vec::new());
    for tick in 1..510u64 {
        for event in to(&rig.tick(10 + tick * 40), 1) {
            let drained = matches!(event, WorldEvent::MobHealth { mob, .. }
                | WorldEvent::MobHit { mob, .. } if *mob == id);
            assert!(!drained, "{event:?}");
        }
    }
    assert!(
        rig.view()
            .sim
            .ents
            .vitals
            .get(&id)
            .is_some_and(|v| v.alive())
    );
    // On a player the same drain takes nothing.
    let player = rig.registry.player(SessionId(1)).unwrap().entity;
    let applied = rig.outside(20_410, |instance, now| {
        instance
            .sim
            .apply((player, player, None), DRAIN, Via::Applier, now)
    });
    // Held, and told to no one.
    assert!(applied.events.is_empty() && matches!(applied.outcome(), Some(Outcome::Added(_))));
    for tick in 0..100u64 {
        for event in to(&rig.tick(20_450 + tick * 40), 1) {
            let hurt = matches!(
                event,
                WorldEvent::PlayerHurt { .. } | WorldEvent::MobHealth { .. }
            );
            assert!(!hurt, "{event:?}");
        }
    }
}

// a walker's self-cast on touch

const EXPLODE: &str = "abilities/test/ft7_explode";
const EXPLODE_SPAWNER: &str = "abilities/test/ft7_explosion_spawner";
const EXPLOSION: &str = "abilities/test/ft7_explosion";
const EXPLODE_END: &str = "abilities/test/ft7_lifetime";

/// A `minionMelee` whose one use, behind `gate`, explodes at itself, and a mob 7 off: the rig, the
/// walker and the mob.
fn exploding_walker(gate: BrainShape) -> (Rig, EntityId, EntityId) {
    let cast = SelfCast {
        state: "ranged_shoot".into(),
        effects: vec![prefab_key(EXPLODE_SPAWNER), prefab_key(EXPLODE_END)],
        cooldown: 0.0,
        cooldown_vfx: String::new(),
        cooldown_sound: String::new(),
        cost: 0,
        field_8: true,
        deferred: false,
        consumes: false,
        field_11: true,
        weapon_check: false,
        field_16: false,
        toggle: false,
        toggle_wait: 0.0,
        field_19: f64::MIN,
        field_20: true,
        charges: 1,
    };
    let explode = Prefab {
        path: prefab_key(EXPLODE),
        components: vec![SELF_CAST_USE, 0x11E],
        self_cast: Some(Box::new(cast)),
        brain_use: Some("AreaPhysics".into()),
        brain_shape: Some(gate),
        ..Prefab::default()
    };
    let end = Prefab {
        path: prefab_key(EXPLODE_END),
        components: vec![0x220],
        sets_removal: Some(0.001),
        ..Prefab::default()
    };
    let base = chicken();
    // Its 0x140 makes it a holder, as the decoy's.
    let creature = Prefab {
        components: [base.components.as_slice(), &[0x140]].concat(),
        behaviour: Some(Behaviour {
            class: "minionMelee".into(),
            reach: 2.0,
            give_up: 5.0,
            ..Behaviour::DEFAULT
        }),
        sequences: vec![brain_sequence(&[EXPLODE], 1)],
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: Vec::new(),
        }),
        ..base
    };
    let ring = still_ring(1.0);
    let more = vec![
        explode,
        end,
        spawner(EXPLODE_SPAWNER, EXPLOSION, &[]),
        blast(EXPLOSION, 3.0, 10),
    ];
    let (mut rig, alice) = wearing_ring((ring, 1), (creature, 30.0), (&[], more));
    assert!(rig.view().content().abilities.engine_ready(CHARM));
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(standing_mob(), 7.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let id = sown(&told)[0].entity;
    (rig, id, mob)
}

/// A walker's self-cast on touch explodes once at the mob and removes it.
#[test]
fn a_walkers_self_cast_on_touch_explodes_once_at_the_mob_and_removes_it() {
    let at_bone = BrainShape {
        shape: MeleeShape::Sphere { radius: 1.0 },
        bone: Some("VFX_muzzle_right".into()),
        offset: [0.0; 3],
    };
    let (mut rig, id, mob) = exploding_walker(at_bone);
    let (mut used, mut hits, mut gone, mut death) = (Vec::new(), Vec::new(), None, false);
    for tick in 1..100u64 {
        let ms = 10 + tick * 40;
        let before = rig.view().sim.at(id, rig.at(ms));
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::MinionUsed { minion, .. } if *minion == id => {
                    used.push((ms, before));
                }
                WorldEvent::MobHit { mob: hit, .. } if *hit == mob => hits.push(ms),
                WorldEvent::MobHit { mob, died, .. } if *mob == id => death |= *died,
                WorldEvent::AbilityEntityGone { entity, .. } if *entity == id => {
                    gone.get_or_insert(ms);
                }
                _ => {}
            }
        }
    }
    assert_eq!(used.len(), 1, "{used:?}");
    let (at, place) = used[0];
    // It walked from beside its owner to within its hand's reach of the mob.
    let x = place.expect("placed")[0];
    assert!(at > 500 && (5.0..7.5).contains(&x), "{at} {x}");
    // Its explosion hits at its first tick, the use's next.
    assert_eq!(hits, [at + 40], "{hits:?}");
    assert_eq!(gone, Some(at + 40));
    assert!(!death);
    // At its feet, 0.1 wide: it closes within its reach of 2, asking, but not to the gate's 0.6.
    let at_feet = BrainShape {
        shape: MeleeShape::Sphere { radius: 0.1 },
        bone: None,
        offset: [0.0; 3],
    };
    let (mut rig, id, _) = exploding_walker(at_feet);
    let mut nearest = f32::MIN;
    for tick in 1..100u64 {
        let ms = 10 + tick * 40;
        for event in to(&rig.tick(ms), 1) {
            let acts = match event {
                WorldEvent::MinionUsed { minion, .. } => *minion == id,
                WorldEvent::AbilityEntityGone { entity, .. } => *entity == id,
                _ => false,
            };
            assert!(!acts, "{event:?}");
        }
        nearest = nearest.max(rig.view().sim.at(id, rig.at(ms)).expect("placed")[0]);
    }
    assert!((5.5..6.9).contains(&nearest), "{nearest}");
}

// a walker's draw gate: shape and playable state

const GL11_SWING: &str = "abilities/test/gl11_swing";
const GL11_UNPLAYED: &str = "abilities/test/gl11_unplayed";

/// A skeleton's swing at `path`: a 0x6C capsule r 0.2 × 2.45 behind an `AreaPhysics` 0x11E
/// capsule r 0.5 × 2.5, both at an `AP_damage` its rig lacks (FACT, the install's skeleton).
fn skeleton_swing(path: &str) -> Prefab {
    let bone = Some("AP_damage".to_owned());
    let hit = DamageInfo {
        damage_type: 0,
        factor: 1.0,
        text: 4,
        ..DamageInfo::DEFAULT
    };
    let shape = MeleeShape::Lengthwise {
        radius: 0.2,
        length: 2.45,
    };
    let swing = brain_swing(path, hit, shape, 0.0);
    let gate = BrainShape {
        shape: MeleeShape::Lengthwise {
            radius: 0.5,
            length: 2.5,
        },
        bone: bone.clone(),
        offset: [0.0; 3],
    };
    Prefab {
        brain_use: Some("AreaPhysics".into()),
        brain_shape: Some(gate),
        melee: Some(MeleeVolume { shape, bone }),
        ..swing
    }
}

/// A `minionMelee` of [`GL11_SWING`] and [`GL11_UNPLAYED`] by a mob on a step `step` high: what it
/// told over `ticks`, and the mob.
fn gated_walker(
    sequences: Vec<Sequence>,
    step: i32,
    ticks: std::ops::Range<u64>,
) -> (WalkerRun, EntityId) {
    use libretrv_content::tables::CreatureSwings;
    let base = chicken();
    let creature = Prefab {
        behaviour: Some(Behaviour {
            class: "minionMelee".into(),
            reach: 2.0,
            give_up: 5.0,
            ..Behaviour::DEFAULT
        }),
        sequences,
        ..base
    };
    let ring = still_ring(1.0);
    let swings = vec![skeleton_swing(GL11_SWING), skeleton_swing(GL11_UNPLAYED)];
    let (mut rig, alice) = wearing_ring_in(
        (ring, 1),
        (creature, 30.0),
        (&[], swings),
        (&[], |mut content: WorldContent| {
            let path = swing_path(GL11_SWING, 0.4, &[(0.1, "hit_begin"), (0.3, "hit_end")]);
            let swings: CreatureSwings = [((prefab_key(THROWN), prefab_key(GL11_SWING)), path)]
                .into_iter()
                .collect();
            content.swings = swings.with_absent(THROWN, GL11_UNPLAYED);
            content
        }),
    );
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let cells: Vec<[i32; 3]> = (0..step).map(|y| [7, 32 + y, 0]).collect();
    rig.wall(&cells);
    let top = GROUND + step as f32;
    let (place, still) = (Position::new(4.5, top, 0.5), Rotation::default());
    let moved = rig
        .registry
        .move_player(SessionId(2), place, still, [0.0; 3]);
    moved.unwrap();
    let body = Body {
        shape: Shape::Capsule(Capsule::of_prefab(0.8, 2.2)),
        ..Body::MOB
    };
    let seed = MobSeed {
        body,
        ..standing_mob()
    };
    let mob = rig.mobs(2, seed, 1)[0];
    let feet = rig.view().sim.at(mob, rig.at(0)).expect("born");
    assert!(near(feet[0], 7.5) && near(feet[1], top), "{feet:?}");
    let told = ring_key(&mut rig, alice, 10);
    let id = sown(&told)[0].entity;
    (walker_run(&mut rig, id, 0.5, ticks), mob)
}

/// A walker uses only what its gate finds and a state its rig plays.
#[test]
fn a_walker_draws_only_what_its_gate_finds_and_its_rig_plays() {
    let (run, mob) = gated_walker(vec![brain_sequence(&[GL11_SWING], 1)], 1, 1..75);
    assert!(
        run.hits.iter().any(|&(_, hit, _)| hit == mob),
        "{:?}",
        run.hits
    );
    let highest = run.highest;
    assert!((GROUND - 0.1..GROUND + 0.5).contains(&highest), "{highest}");
    let (run, _) = gated_walker(vec![brain_sequence(&[GL11_SWING], 1)], 2, 1..75);
    assert!(run.uses.is_empty(), "{:?}", run.uses);
    let both = vec![
        brain_sequence(&[GL11_UNPLAYED], 5),
        brain_sequence(&[GL11_SWING], 1),
    ];
    // Twelve action times of 0.5 s.
    let (run, mob) = gated_walker(both, 0, 1..150);
    assert!(run.uses.len() >= 6, "{:?}", run.uses);
    for (k, &(at, slot)) in run.uses.iter().enumerate() {
        assert_eq!(slot, 1, "{:?}", run.uses);
        let next = run.uses.get(k + 1).map_or(u64::MAX, |&(next, _)| next);
        let after = |&(when, hit, _): &(u64, EntityId, f64)| hit == mob && when >= at;
        let after = |hit: &(u64, EntityId, f64)| after(hit) && hit.0 < next;
        assert!(run.hits.iter().any(after), "{at}: {:?}", run.hits);
    }
    let (run, _) = gated_walker(vec![brain_sequence(&[GL11_UNPLAYED], 5)], 0, 1..150);
    assert!(run.uses.is_empty(), "{:?}", run.uses);
}

// the drain on a player's energy and on any minion

/// A drain takes a player's energy to 0 and ends its parent, and another chained on kills a minion.
#[test]
fn a_drain_takes_a_players_energy_to_0_and_ends_its_parent_and_another_chains_kills_a_minion() {
    let path = |name: &str| prefab_key(&format!("abilities/test/tr4_{name}"));
    let (p, s, d, kill) = ["p", "s", "d", "kill"].map(path).into();
    let (debt, share, stop) = ["debt", "share", "stop"].map(path).into();
    let list = ApplyEffects {
        effects: vec![s.clone(), d.clone()],
        field_7: vec![d.clone()],
        held: true,
        ends_children: true,
        ..ApplyEffects::default()
    };
    let stat = |stat, op, amount| Modifier {
        stat,
        op,
        amount,
        ..cast_slow()
    };
    let no_regen = StatEffect {
        modifiers: vec![stat(ENERGY_REGEN as i64, 4, 0.0)],
        holder_is_source: false,
    };
    let drain = |period, health, energy| {
        EffectDetail::Drain(Drain {
            period,
            health,
            energy,
            ..Drain::default()
        })
    };
    let more = vec![
        effect(&p, 0x5C, -1.0, &[], EffectDetail::Apply(list)),
        effect(&s, 0x110, -1.0, &[], EffectDetail::Stats(no_regen)),
        effect(&d, 0x25E, -1.0, &[], drain(0.1, 0, (5, 0.0, true))),
        effect(&kill, 0x25E, -1.0, &[], drain(1.0, 40, (0, 0.0, false))),
        effect(&debt, 0x25E, 1.2, &[], drain(0.5, 0, (20, 0.0, false))),
        effect(&share, 0x25E, 0.05, &[], drain(0.1, 0, (0, 1.0, false))),
        effect(&stop, 0x25E, -1.0, &[], drain(0.1, 0, (5, 0.0, true))),
    ];
    let (mut rig, minion) = flaming_creature(&[], false, more);
    let alice = rig.registry.player(SessionId(1)).unwrap().entity;
    let mut applied = rig.outside(100, |instance, now| {
        let player = instance.sim.players.get_mut(&SessionId(1)).unwrap();
        let _ = (player.stats).set(Source::Class, vec![stat(MAX_ENERGY as i64, 1, 100.0)]);
        let stats = player.energy_stats();
        let _ = player.energy(now).set(50, stats);
        let sim = &mut instance.sim;
        sim.apply((alice, alice, None), &p, Via::Applier, now)
    });
    let (mut energy, mut ended, mut deaths) = (Vec::new(), Vec::new(), Vec::new());
    for tick in 3..100u64 {
        let ms = 10 + tick * 40;
        // 84 at 1 s and 76 at 2 s of its own, the other's 40 at 2.5 s; 28 at 3 s, then its death.
        if ms == 2_530 {
            let kills =
                |sim: &mut Sim, now| sim.apply((minion, alice, None), &kill, Via::Applier, now);
            applied = rig.outside(2_500, |instance, now| kills(&mut instance.sim, now));
        }
        let events = [applied.events.split_off(0), rig.tick(ms)].concat();
        for (to, event) in events.iter().map(|out| (out.to.0, &out.event)) {
            match event {
                WorldEvent::EnergySet { energy: left, .. } => energy.push((to, ms, *left)),
                WorldEvent::EffectStatsChanged { .. } if to == 2 => ended.push(ms),
                WorldEvent::MobHit { mob, died, .. } if *died && *mob == minion => deaths.push(ms),
                _ => {}
            }
        }
    }
    // A take each 0.1 s from its add, the first tick at or past each, 45 down to 0, then the end.
    let late = |n: u64, &(to, ms, _): &(u64, u64, i32)| {
        to == 1 && ms.checked_sub(100 * n).is_some_and(|late| late < 40)
    };
    assert!((1..).zip(&energy).all(|(n, take)| late(n, take)));
    let left: Vec<i32> = energy.iter().map(|(_, _, left)| *left).collect();
    assert_eq!(left, [45, 40, 35, 30, 25, 20, 15, 10, 5, 0]);
    assert!(matches!(ended[..], [_, 1_100..1_140]), "{ended:?}");
    assert!(!rig.view().effects().on(alice).any(|held| held.prefab == p));
    assert_eq!(deaths, [3_530, 3_530]);
    // Each drain on alone, regenerating nothing, from `start` energy at `from`: what it sets.
    let sets = |rig: &mut Rig, from: u64, start: i32, drain: &str| {
        let applied = rig.outside(from, |instance, now| {
            let player = instance.sim.players.get_mut(&SessionId(1)).unwrap();
            let stats = player.energy_stats();
            let _ = player.energy(now).set(start, stats);
            let sim = &mut instance.sim;
            let _ = sim.apply((alice, alice, None), &s, Via::Applier, now);
            sim.apply((alice, alice, None), drain, Via::Applier, now)
        });
        let ticks = (1..40).flat_map(|tick| rig.tick(from + tick * 40));
        let events = applied.events.into_iter().chain(ticks.collect::<Vec<_>>());
        let set = |out: Outgoing| match out.event {
            WorldEvent::EnergySet { energy, .. } if out.to.0 == 1 => Some(energy),
            _ => None,
        };
        events.filter_map(set).collect::<Vec<i32>>()
    };
    assert_eq!(sets(&mut rig, 4_000, 50, &debt), [30, 10, -10]);
    assert_eq!(sets(&mut rig, 6_000, 100, &share), [0]);
    assert!(sets(&mut rig, 8_000, 0, &stop).is_empty());
    assert!(
        !rig.view()
            .effects()
            .on(alice)
            .any(|held| held.prefab == stop)
    );
}

// the finder tree

/// A 0x108's finder tests owners, sets and tags, and an owner-tested finder takes past its count.
#[test]
fn a_finders_tree_tests_owners_sets_and_tags_and_an_owner_test_takes_past_its_count() {
    use libretrv_content::tables::{HAS_TAG, PREVENT_FILTER_TAG, TagOwner};
    let path = |name: &str| prefab_key(&format!("abilities/test/tr5_{name}"));
    let tag = |tag: &str, owner| Filter::Class {
        name: HAS_TAG.to_owned(),
        tag: tag.to_owned(),
        owner,
    };
    let set = |all, members| Filter::Set { all, members };
    let in_ten = |count, filter| Finder {
        filter,
        ..finder_of(count, 10.0, &[], NONE)
    };
    let owned = || tag("t", TagOwner::Searcher);
    let owned_or_owner = || set(false, vec![owned(), Filter::class(IS_OWNER)]);
    let unpossessed = Filter::Class {
        name: PREVENT_FILTER_TAG.to_owned(),
        tag: "p".to_owned(),
        owner: TagOwner::Any,
    };
    let find_owner = Finder {
        shape: None,
        types: vec![0],
        everywhere: true,
        ..in_ten(-1, Filter::class(IS_OWNER))
    };
    let pulses = [
        ("owned", false, in_ten(3, owned_or_owner())),
        ("owned_kept", true, in_ten(3, owned_or_owner())),
        ("foe", false, in_ten(1, Filter::class(HOSTILE))),
        (
            "unpossessed",
            false,
            in_ten(-1, set(true, vec![owned(), unpossessed])),
        ),
        ("shared", false, in_ten(-1, tag("t", TagOwner::Shared))),
        ("owner", false, in_ten(-1, owned_or_owner())),
        ("far_owner", false, find_owner),
    ];
    let mut prefabs = vec![
        Prefab {
            path: path("minion"),
            tags: vec!["t".into()],
            at_spawn: Some(AtSpawn {
                inline: Vec::new(),
                effects: Vec::new(),
            }),
            lifetime: None,
            ..decoy()
        },
        Prefab {
            tags: vec!["p".into()],
            ..bare(&path("p"), -1.0)
        },
    ];
    for (name, keeps_holder, finder) in pulses {
        let pulse = Pulse {
            applies: Applies {
                effect: path(&format!("{name}_mark")),
                ..Applies::default()
            },
            period: 100.0,
            keeps_holder,
            ..still_pulse()
        };
        prefabs.push(Prefab {
            finder: Some(Box::new(finder)),
            ..effect(&path(name), 0x108, -1.0, &[], EffectDetail::Pulse(pulse))
        });
        prefabs.push(bare(&path(&format!("{name}_mark")), -1.0));
    }
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    let bob = rig.join(2);
    rig.place(1, 0.5, 0.5);
    rig.place(2, 2.5, 0.5);
    let mobs: BTreeSet<EntityId> = [(4.5, 0.5), (0.5, 4.5)]
        .map(|(x, z)| rig.mob_at(standing_mob(), x, z))
        .into();
    let minion_path = path("minion");
    let born = |rig: &mut Rig, owner, x: f32, ms| {
        let events = rig.spawn(EntitySpawn::new(&minion_path, [x, GROUND, 2.5], owner), ms);
        sown(&events)[0].entity
    };
    let a = [1.5, 2.5, 3.5, 4.5].map(|x| born(&mut rig, alice, x, 100));
    // Bob's b1, tagged `t` too.
    born(&mut rig, bob, 0.5, 100);
    rig.outside(140, |instance, now| {
        instance
            .sim
            .apply((a[1], alice, None), &path("p"), Via::Applier, now)
    });
    let mut ms = 200;
    let mut marks = |rig: &mut Rig, holder: EntityId, name: &str| -> BTreeSet<EntityId> {
        ms += 80;
        let applied = rig.outside(ms, |instance, now| {
            instance
                .sim
                .apply((holder, holder, None), &path(name), Via::Applier, now)
        });
        let events = [applied.events, rig.tick(ms + 40)].concat();
        let mark = path(&format!("{name}_mark"));
        holders(&to(&events, 1), &mark).into_iter().collect()
    };
    let all_a: BTreeSet<EntityId> = a.into();
    // All four of Alice's, past the count of 3, not Bob's; Alice herself only with s2.f4.
    assert_eq!(marks(&mut rig, alice, "owned"), all_a);
    let with_alice = all_a.iter().copied().chain([alice]).collect();
    assert_eq!(marks(&mut rig, alice, "owned_kept"), with_alice);
    // Another finder keeps its cut: one mob of the two.
    let foe = marks(&mut rig, alice, "foe");
    assert!(foe.len() == 1 && foe.is_subset(&mobs), "{foe:?}");
    // Hers that do not hold `p`.
    assert_eq!(
        marks(&mut rig, alice, "unpossessed"),
        [a[0], a[2], a[3]].into()
    );
    // a1's: those of its owner but itself, not Bob's; then its owner alone.
    assert_eq!(marks(&mut rig, a[0], "shared"), [a[1], a[2], a[3]].into());
    assert_eq!(marks(&mut rig, a[0], "owner"), [alice].into());
    // Kind 0 over a `Chunk` f1 of type 0: the owner anywhere.
    rig.place(1, 40.5, 0.5);
    assert_eq!(marks(&mut rig, a[1], "far_owner"), [alice].into());
}

/// An `EntityType` sort orders a finder's finds by its list before the cut.
#[test]
fn an_entity_type_sort_orders_a_finders_finds_by_its_list_before_the_cut() {
    use libretrv_content::tables::{HAS_TAG, TagOwner};
    let path = |name: &str| prefab_key(&format!("abilities/test/so6_{name}"));
    let owned_or_owner = Filter::Set {
        all: false,
        members: vec![
            Filter::Class {
                name: HAS_TAG.to_owned(),
                tag: "t".to_owned(),
                owner: TagOwner::Searcher,
            },
            Filter::class(IS_OWNER),
        ],
    };
    let sorted = |count, filter: &Filter, types: [i64; 2]| Finder {
        filter: filter.clone(),
        sort_types: types.into(),
        ..finder_of(count, 10.0, &[], finder::ENTITY_TYPE)
    };
    let friendly = Filter::class(FRIENDLY);
    let pulses = [
        ("minions_first", true, sorted(-1, &owned_or_owner, [44, 0])),
        ("players_first", true, sorted(-1, &owned_or_owner, [0, 44])),
        ("one_creature", true, sorted(1, &friendly, [44, 0])),
        ("friends", false, finder_of(-1, 10.0, &[FRIENDLY], NONE)),
    ];
    let mut prefabs = vec![Prefab {
        path: path("minion"),
        tags: vec!["t".into()],
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: Vec::new(),
        }),
        lifetime: None,
        ..decoy()
    }];
    for (name, keeps_holder, finder) in pulses {
        let pulse = Pulse {
            applies: Applies {
                effect: path(&format!("{name}_mark")),
                ..Applies::default()
            },
            period: 100.0,
            keeps_holder,
            ..still_pulse()
        };
        prefabs.push(Prefab {
            finder: Some(Box::new(finder)),
            ..effect(&path(name), 0x108, -1.0, &[], EffectDetail::Pulse(pulse))
        });
        prefabs.push(bare(&path(&format!("{name}_mark")), -1.0));
    }
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    let bob = rig.join(2);
    rig.place(1, 0.5, 0.5);
    rig.place(2, 2.5, 0.5);
    let minion = path("minion");
    let mut born = |owner, x: f32| {
        let events = rig.spawn(EntitySpawn::new(&minion, [x, GROUND, 2.5], owner), 100);
        sown(&events)[0].entity
    };
    let (m1, m2) = (born(alice, 1.5), born(bob, 3.5));
    let mut ms = 200;
    let mut marks = |holder: EntityId, name: &str| -> Vec<EntityId> {
        ms += 80;
        let applied = rig.outside(ms, |instance, now| {
            instance
                .sim
                .apply((holder, holder, None), &path(name), Via::Applier, now)
        });
        let events = [applied.events, rig.tick(ms + 40)].concat();
        let mark = path(&format!("{name}_mark"));
        holders(&to(&events, 1), &mark).into_iter().collect()
    };
    // Hers and herself, in the list's order; neither Bob nor his.
    assert_eq!(marks(alice, "minions_first"), [m1, alice]);
    assert_eq!(marks(alice, "players_first"), [alice, m1]);
    // Sorted before the cut: of Alice, Bob, m1 and m2, a minion.
    assert_eq!(marks(alice, "one_creature"), [m1]);
    // m1's finds its owner, and leaves out itself alone.
    let friends = marks(m1, "friends");
    assert!(friends.contains(&alice) && friends.contains(&m2) && !friends.contains(&m1));
}

/// A taunt's finder turns its caster's walkers to its holder, and its end clears it.
#[test]
fn a_taunts_finder_turns_its_casters_walkers_to_its_holder_and_its_end_clears_the_holders() {
    use libretrv_content::tables::{HAS_TAG, TAUNT_COMPONENT, TagOwner, Taunt};
    const FOCUS: &str = "abilities/test/so7_focus";
    let walker = Prefab {
        path: prefab_key("abilities/test/so7_walker"),
        behaviour: Some(Behaviour {
            class: "minionMelee".into(),
            reach: 2.0,
            give_up: 1.0,
            ..Behaviour::DEFAULT
        }),
        sequences: Vec::new(),
        tags: vec![NO_AGGRO.into(), "t".into()],
        // A holder of effects, so of its tags.
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: Vec::new(),
        }),
        ..chicken()
    };
    let focus = Prefab {
        finder: Some(Box::new(Finder {
            types: vec![44],
            filter: Filter::Class {
                name: HAS_TAG.to_owned(),
                tag: "t".to_owned(),
                owner: TagOwner::Searcher,
            },
            ..finder_of(-1, 25.0, &[], NONE)
        })),
        ..effect(
            FOCUS,
            TAUNT_COMPONENT,
            2.0,
            &[],
            EffectDetail::Taunt(Taunt { taunter: 0 }),
        )
    };
    let mut rig = Rig::new(vec![item_burst(FOCUS)], vec![walker.clone(), focus]);
    assert!(rig.view().content().abilities.engine_ready(BURST));
    let (alice, bob, carol) = (rig.join(1), rig.join(2), rig.join(3));
    rig.place(1, 0.5, 0.5);
    rig.place(2, 12.5, 0.5);
    rig.place(3, -9.5, 0.5);
    let b = rig.mob_at(standing_mob(), 4.5, 0.5);
    let a = rig.mob_at(testmob(), -7.5, 0.5);
    let mut born = |owner, x: f32| {
        let events = rig.spawn(EntitySpawn::new(&walker.path, [x, GROUND, 0.5], owner), 100);
        sown(&events)[0].entity
    };
    let (w, w2) = (born(alice, 1.5), born(bob, 11.5));
    // The states told of each of `ids` in the ticks of `span`, with their times.
    let run = |rig: &mut Rig, span: std::ops::RangeInclusive<u64>| {
        let mut seen: BTreeMap<EntityId, Vec<(u64, MobState)>> = BTreeMap::new();
        for ms in span.step_by(40) {
            for event in to(&rig.tick(ms), 1) {
                let (id, state) = match event {
                    WorldEvent::WalkerState { minion, state, .. } => (*minion, *state),
                    WorldEvent::MobState { mob, state } => (*mob, *state),
                    _ => continue,
                };
                seen.entry(id).or_default().push((ms, state));
            }
        }
        seen
    };
    let chase = |target| MobState::Chase { target };
    let last = |seen: &BTreeMap<EntityId, Vec<(u64, MobState)>>, id| {
        seen.get(&id)
            .and_then(|states| states.last())
            .map(|&(_, state)| state)
    };
    let before = run(&mut rig, 140..=960);
    assert_eq!(last(&before, w), Some(chase(b)), "{before:?}");
    assert_eq!(last(&before, w2), Some(chase(b)), "{before:?}");
    assert_eq!(last(&before, a), Some(chase(carol)), "{before:?}");
    rig.outside(1_000, |instance, now| {
        let put = instance.sim.apply((a, alice, None), FOCUS, Via::Hit, now);
        assert!(matches!(put.outcome(), Some(Outcome::Added(_))));
    });
    let mut during = run(&mut rig, 1_040..=1_960);
    // Alice beside a, on its far side from Carol, before the end.
    let at = rig.outside(2_000, |instance, now| {
        instance.sim.ents.brain[&a].ai.position(now)
    });
    rig.place(1, at[0] + 0.4, at[2]);
    for (id, states) in run(&mut rig, 2_000..=2_960) {
        during.entry(id).or_default().extend(states);
    }
    let w_states = during.remove(&w).unwrap_or_default();
    assert!(
        matches!(w_states[..], [(ms, state)] if ms <= 1_080 && state == chase(a)),
        "{w_states:?}"
    );
    assert!(
        !during.contains_key(&w2) && !during.contains_key(&a),
        "{during:?}"
    );
    let after = run(&mut rig, 3_000..=3_080);
    assert_eq!(
        after.get(&a).map(Vec::as_slice),
        Some(&[(3_040, chase(alice))][..])
    );
}

/// Mobs fight a player's minion of 0x02 f6, its lure first, and never one without.
#[test]
fn mobs_fight_a_players_minion_of_0x02_f6_its_lure_first_and_never_one_without() {
    use crate::mobs::{MobAttack, firefly_attack, firefly_bullet};

    let path = |name: &str| prefab_key(&format!("abilities/test/so8_{name}"));
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 1000.0;
    stats[crate::combat::INCOMING_DAMAGE] = 1.0;
    let dying = EffectDetail::Trigger(Trigger {
        on_death: true,
        ..hearing(Applies {
            effect: path("fall"),
            by_holder: true,
            ..Applies::default()
        })
    });
    // Each of a mob's body (`Body::MOB`).
    let minion = |name: &str, hittable, inline: Vec<InlineEffect>, effects: Vec<String>| Prefab {
        path: path(name),
        hittable,
        health: Some(100.0),
        stats: Some(stats.clone()),
        rigid_body: Some(RigidBody {
            mask: 208,
            group: 4,
            aabb: None,
            capsule: Some(BodyCapsule {
                radius: 0.8,
                height: 1.8,
            }),
            parts: Vec::new(),
        }),
        at_spawn: Some(AtSpawn { inline, effects }),
        lifetime: None,
        ..decoy()
    };
    let dying = InlineEffect {
        class: "combateventeffectspawner".into(),
        effects: Vec::new(),
        prefab: Some(Box::new(effect(
            &format!("{}#0", path("w")),
            0x12C,
            -1.0,
            &[],
            dying,
        ))),
    };
    let half = StatEffect {
        modifiers: vec![modifier(
            crate::combat::INCOMING_DAMAGE as i64,
            crate::stats::op::MULTIPLY,
            0.5,
            "half",
        )],
        holder_is_source: false,
    };
    let burn = |name: &str, flat| {
        let damage = DamageOverTime {
            start: hit(flat, ""),
            ..over_time()
        };
        effect(
            &path(name),
            0x138,
            0.1,
            &[],
            EffectDetail::Damage(Box::new(damage)),
        )
    };
    let prefabs = vec![
        minion("w", true, vec![dying], vec![path("half")]),
        minion("l", false, Vec::new(), Vec::new()),
        minion("remains", false, Vec::new(), Vec::new()),
        effect(&path("half"), 0x110, -1.0, &[], EffectDetail::Stats(half)),
        spawner(&path("fall"), &path("remains"), &[]),
        Prefab {
            tags: vec![NO_AGGRO.into()],
            ..bare(&path("calm"), 4.0)
        },
        burn("burn", 10),
        burn("lethal", 1_000),
        decoy(),
        firefly_bullet(),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    // Both mobs of physical damage 30: a swing or a bullet deals 30 (its stat 0 times 1).
    let hitting = |seed: MobSeed| {
        let mut values: [f32; crate::stats::STAT_COUNT] =
            std::array::from_fn(|stat| seed.stats.stat(stat));
        values[crate::combat::PHYSICAL_DAMAGE] = 30.0;
        MobSeed {
            stats: crate::combat::CombatStats::from_values(values),
            ..seed
        }
    };
    let m = rig.mob_at(hitting(testmob()), 8.5, 0.5);
    let shooting = standing_mob().with_attack(MobAttack::Ranged(firefly_attack()));
    let shooter = rig.mob_at(hitting(shooting), 12.5, 6.5);
    // Bob far off, out of the fight.
    rig.place(2, -40.5, 0.5);
    let born = |rig: &mut Rig, prefab: &str, x: f32, ms| {
        let events = rig.spawn(EntitySpawn::new(prefab, [x, GROUND, 0.5], alice), ms);
        sown(&events)[0].entity
    };
    let (w, l) = (
        born(&mut rig, &path("w"), 5.5, 0),
        born(&mut rig, &path("l"), 9.5, 0),
    );
    // m's chases and its landings on `of`, told to Alice at each tick of `span`.
    let run = |rig: &mut Rig, span: std::ops::RangeInclusive<u64>, of: EntityId| {
        let (mut chased, mut landed) = (Vec::new(), Vec::new());
        for ms in span.step_by(40) {
            for event in to(&rig.tick(ms), 1) {
                match event {
                    WorldEvent::MobState {
                        mob,
                        state: MobState::Chase { target },
                    } if *mob == m => chased.push(*target),
                    WorldEvent::MobHit {
                        mob,
                        attacker,
                        amount,
                        ..
                    } if *mob == of && *attacker == m => landed.push((ms, *amount)),
                    _ => {}
                }
            }
        }
        (chased, landed)
    };
    let (chased, landed) = run(&mut rig, 40..=3_000, w);
    let mut all = chased.clone();
    assert_eq!(chased, [w]);
    // Its 30, at half.
    let Some(&(first, 15.0)) = landed.first() else {
        panic!("{landed:?}");
    };
    let apply = |rig: &mut Rig, holder, name: &str, caster, ms| {
        rig.outside(ms, |instance, now| {
            let put = instance
                .sim
                .apply((holder, caster, None), &path(name), Via::Applier, now);
            put.events
        })
    };
    let calm = first + 40;
    apply(&mut rig, w, "calm", alice, calm);
    let (chased, landed) = run(&mut rig, calm + 40..=calm + 2_400, w);
    all.extend(&chased);
    assert_eq!((&chased[..], &landed[..]), (&[alice][..], &[][..]));
    let at_lure = calm + 2_440;
    let lured = rig.spawn(EntitySpawn::new(DECOY, [1.5, GROUND, 0.5], alice), at_lure);
    let lure = sown(&lured)[0].entity;
    let pulled = to(&lured, 1).into_iter().any(|event| {
        matches!(event, WorldEvent::MobState { mob, state: MobState::Chase { target } }
            if *mob == m && *target == lure)
    });
    assert!(pulled, "{lured:?}");
    // m's damage over time: nothing on l, and w killed once its calm is over.
    let hurt = |events: &[Outgoing], of: EntityId| {
        to(events, 1).into_iter().find_map(|event| match event {
            WorldEvent::MobHit { mob, died, .. } if *mob == of => Some(*died),
            _ => None,
        })
    };
    let after = calm + 4_040;
    let on_l = [apply(&mut rig, l, "burn", m, after), rig.tick(after + 40)].concat();
    assert_eq!(hurt(&on_l, l), None);
    // The shooter's bullet along −x at w's middle: it passes l and lands on w at half.
    let speed = firefly_attack().speed;
    let mut shot = rig.outside(after + 80, |instance, now| {
        let (sim, blocks) = instance.sim_and_blocks();
        let way = (shooter, [12.5, GROUND + 0.55, 0.5], [-speed, 0.0, 0.0]);
        sim.mob_shot(&blocks, way, now)
    });
    for ms in (after + 120..=after + 360).step_by(40) {
        shot.extend(rig.tick(ms));
    }
    let landings: Vec<(EntityId, f64)> = to(&shot, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::MobHit {
                mob,
                attacker,
                amount,
                ..
            } if *attacker == shooter => Some((*mob, *amount)),
            _ => None,
        })
        .collect();
    assert_eq!(landings, [(w, 15.0)], "{shot:?}");
    let on_w = apply(&mut rig, w, "lethal", m, after + 400);
    assert_eq!(hurt(&on_w, w), Some(true));
    let fell = rig.outside(after + 400, |instance, _| instance.sim.ents.place[&w].at);
    let spawned = rig.tick(after + 440);
    let remains = sown(&spawned);
    let [remains] = remains[..] else {
        panic!("{remains:?}");
    };
    assert_eq!(remains.prefab, path("remains"));
    assert_eq!(
        (remains.position[0], remains.position[2]),
        (fell[0], fell[2])
    );
    all.extend(run(&mut rig, after + 480..=after + 1_320, w).0);
    assert!(!all.contains(&l), "{all:?}");
}

/// A minion's hits are its owner's, and her spawn of f9 false is born `noloot`.
#[test]
fn a_minions_hits_are_its_owners_and_her_spawn_of_f9_false_is_born_noloot() {
    use libretrv_content::tables::{FuelDef, FuelDefs, FuelMode};
    let path = |name: &str| prefab_key(&format!("abilities/test/so9_{name}"));
    let hears = EffectDetail::Trigger(Trigger {
        on_dealt: true,
        dealt_tag: "t".into(),
        ..hearing(Applies {
            effect: path("gain"),
            ..Applies::default()
        })
    });
    let mut born = spawner(&path("born"), &path("w"), &[]);
    if let Some(EffectDetail::Spawn(spawn)) = born.effect.as_mut().map(|e| &mut e.detail) {
        spawn.flags[1] = false;
    }
    let burn = DamageOverTime {
        tick: hit(10, ""),
        interval: 0.5,
        ..over_time()
    };
    // Of a mob's outgoing factor, which its hits read.
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 1.0;
    stats[crate::combat::OUTGOING_DAMAGE] = 1.0;
    let prefabs = vec![
        Prefab {
            path: path("w"),
            stats: Some(stats),
            at_spawn: None,
            lifetime: None,
            ..decoy()
        },
        effect(&path("hears"), 0x12C, -1.0, &[], hears),
        effect(
            &path("gain"),
            0x20C,
            0.0,
            &[],
            EffectDetail::Fuel {
                kind: 9,
                amount: 1.0,
            },
        ),
        born,
        Prefab {
            tags: vec!["t".into()],
            ..effect(
                &path("burn"),
                0x138,
                2.0,
                &[],
                EffectDetail::Damage(Box::new(burn)),
            )
        },
    ];
    let pool = FuelDef {
        max: 5.0,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let fuels = FuelDefs::from_defs([(9, pool)]);
    let mut rig = Rig::with_content(Vec::new(), prefabs, |content| content.with_fuels(fuels));
    let (alice, _) = (rig.join(1), rig.join(2));
    let mob = rig.mob_at(standing_mob(), 4.5, 0.5);
    rig.place(1, 0.5, 0.5);
    rig.place(2, -40.5, 0.5);
    let apply = |rig: &mut Rig, (holder, caster), name: &str, ms| {
        rig.outside(ms, |instance, now| {
            instance.apply_effect((holder, caster, None), &path(name), Via::Hit, now)
        })
    };
    apply(&mut rig, (alice, alice), "hears", 0);
    let hers = apply(&mut rig, (alice, alice), "born", 0);
    let [w] = sown(&hers)[..] else {
        panic!("{hers:?}");
    };
    assert_eq!(w.tags, [NO_LOOT]);
    let w = w.entity;
    let theirs = apply(&mut rig, (mob, mob), "born", 0);
    let [kept] = sown(&theirs)[..] else {
        panic!("{theirs:?}");
    };
    assert!(kept.tags.is_empty());
    let kept = kept.entity;
    // Alice's pool 9 as each of `events` changes it.
    let changes = |events: &[Outgoing]| -> Vec<(f32, f32)> {
        let changed = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::FuelChanged {
                entity,
                kind: 9,
                old,
                new,
                ..
            } if *entity == alice => Some((*old, *new)),
            _ => None,
        });
        changed.collect()
    };
    let burnt = apply(&mut rig, (mob, w), "burn", 100);
    assert!(changes(&burnt).is_empty());
    apply(&mut rig, (alice, kept), "burn", 100);
    let mut seen = Vec::new();
    for ms in (140..=680).step_by(40) {
        let events = rig.tick(ms);
        let landed = to(&events, 1).into_iter().any(|event| {
            matches!(event, WorldEvent::MobHit { mob: m, attacker, .. } if *m == mob && *attacker == w)
        });
        let theirs = to(&events, 1).into_iter().any(
            |event| matches!(event, WorldEvent::PlayerHurt { attacker, .. } if *attacker == kept),
        );
        assert!(!theirs, "{events:?}");
        seen.push((ms, landed, changes(&events)));
    }
    let first = seen
        .iter()
        .position(|(_, landed, _)| *landed)
        .expect("a tick");
    let gained: Vec<(f32, f32)> = seen.iter().flat_map(|(_, _, c)| c.clone()).collect();
    assert_eq!(gained, [(0.0, 1.0)], "{seen:?}");
    assert_eq!(seen[first + 1].2, [(0.0, 1.0)], "{seen:?}");
}

/// The Pirate Lord's passive on Alice, a mob 4 blocks along +x, Bob far off: a dealt hit's
/// trigger (f4 30 s) puts a `Basic` spawner on the victim, f9 0 and f12 1, whose shell falls from
/// 5 above at 15 and blasts as her hit. The rig, Alice, the mob and the paths' maker.
fn pirate_lord_rig() -> (Rig, EntityId, EntityId) {
    use libretrv_content::tables::BoneLaunch;
    let path = |name: &str| prefab_key(&format!("abilities/test/pl_{name}"));
    let hears = EffectDetail::Trigger(Trigger {
        on_dealt: true,
        on_holder: false,
        cooldown: 30.0,
        // Cast by its holder (s1.f6 true), as the Pirate Lord's.
        ..hearing(by_holder(&path("spawner")))
    });
    let mut spawner = spawner(&path("spawner"), &path("shell"), &[]);
    if let Some(EffectDetail::Spawn(spawn)) = spawner.effect.as_mut().map(|e| &mut e.detail) {
        // The Pirate Lord's: f9 0, no stats, 5 up and 15 down.
        (spawn.flags[1], spawn.stats, spawn.offset) = (false, Vec::new(), [0.0, 5.0, 0.0]);
        spawn.launch = Some(BoneLaunch {
            velocity: [0.0, -15.0, 0.0],
            factor: [1.0; 2],
            yaw: [0.0; 2],
            level: false,
        });
    }
    let nothing = DamageParameters {
        hit: DamageInfo::DEFAULT,
        on_hit: String::new(),
        second_effect: String::new(),
    };
    let mut shell = projectile(&path("shell"), 0x40F, None, nothing, -14.0);
    shell.spawner = Some(Box::new(Spawner {
        prefab: path("blast"),
        ..Spawner::default()
    }));
    let prefabs = vec![
        projectile(
            BULLET,
            0x40F,
            Some(MeleeShape::Sphere { radius: 0.25 }),
            hit(1, ""),
            0.0,
        ),
        effect(&path("hears"), 0x12C, -1.0, &[], hears),
        spawner,
        shell,
        explosion(&path("blast"), typed("")),
    ];
    let mut rig = Rig::preferring(vec![shooter(30.0, 1.0)], prefabs, Some(0));
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[PHYSICAL_DAMAGE] = PHYSICAL;
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    rig.join(2);
    let mob = rig.mob_at(unhurt_standing_mob(), 4.5, 0.5);
    rig.place(1, 0.5, 0.5);
    rig.place(2, -40.5, 0.5);
    rig.outside(0, |instance, now| {
        instance.apply_effect((alice, alice, None), &path("hears"), Via::Hit, now)
    });
    (rig, alice, mob)
}

/// The shells `ticks` told session 1 of, by [`pirate_lord_rig`]'s path.
fn shells_of(ticks: &[Vec<Outgoing>]) -> Vec<&AbilityEntityView> {
    let shell = prefab_key("abilities/test/pl_shell");
    let all = ticks.iter().flatten();
    all.filter_map(|out| match &out.event {
        WorldEvent::AbilityEntitySpawned(view) if out.to == SessionId(1) => Some(view),
        _ => None,
    })
    .filter(|view| view.prefab == shell)
    .collect()
}

/// The Pirate Lord's passive: a dealt hit's trigger puts a `Basic` spawner on the victim whose
/// f15.f1.f0 is its shell's start velocity (FACT `FUN_14086bfc0`), the shell falls from 5 above,
/// its own contact deals nothing and its blast is its caster's hit.
#[test]
fn a_basic_place_with_a_velocity_drops_its_shell_on_the_victim_and_its_impact_blasts() {
    let (mut rig, alice, mob) = pirate_lord_rig();
    let feet = rig.view().sim.at(mob, rig.at(0)).expect("born");
    let mut ticks = Vec::new();
    for ms in (0..=2_000).step_by(40) {
        if [0, 1_000].contains(&ms) {
            ticks.push(rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, ms));
        }
        ticks.push(rig.tick(ms + 40));
    }
    let all: Vec<&Outgoing> = ticks.iter().flatten().collect();
    let shells = shells_of(&ticks);
    // One shell, 5 above the mob, falling at 15, for both bullets' hits and the blast's.
    let [shell] = shells[..] else {
        panic!("{shells:?}");
    };
    let above = [feet[0], feet[1] + 5.0, feet[2]];
    assert!(
        (0..3).all(|k| near(shell.position[k], above[k])),
        "{shell:?}"
    );
    assert_eq!(shell.velocity, Some([0.0, -15.0, 0.0]));
    assert_eq!(shell.caster, alice);
    // The mob's hits: the two bullets' and the blast's at its class's stat, all alice's.
    let landed: Vec<(EntityId, EntityId, f64)> = all
        .iter()
        .filter(|out| out.to == SessionId(1))
        .filter_map(|out| match &out.event {
            WorldEvent::MobHit {
                mob,
                attacker,
                amount,
                ..
            } => Some((*mob, *attacker, *amount)),
            _ => None,
        })
        .collect();
    let blast = f64::from(PHYSICAL);
    assert_eq!(
        landed,
        [(mob, alice, 1.0), (mob, alice, blast), (mob, alice, 1.0)],
        "{landed:?}"
    );
}

/// EV11: the trigger's 30 s cooldown, started at its instant 0x11A's add (INFERRED: the exe
/// removes the 0x11A only at the next world update, FACT `FUN_14092e000`, after the fire's look-up
/// of it, `FUN_1406bf230`), lets one shell fall in 30 s: a hit 1 s after the first drops none, one
/// past 30 s the second. Each shell is born on its player's team by the spawner's f12 (FACT
/// `FUN_1407954b0`), not its victim's.
#[test]
fn a_second_pirate_lord_shell_waits_out_its_cooldown() {
    let (mut rig, alice, mob) = pirate_lord_rig();
    let mut ticks = Vec::new();
    for ms in (0..=32_000).step_by(40) {
        if [0, 1_000, 29_000, 31_000].contains(&ms) {
            ticks.push(rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, ms));
        }
        ticks.push(rig.tick(ms + 40));
    }
    let born: Vec<u64> = shells_of(&ticks)
        .iter()
        .map(|view| view.start.duration_since(rig.at(0)).as_millis() as u64)
        .collect();
    assert_eq!(born.len(), 2, "{born:?}");
    assert!(born[0] < 1_000 && born[1] >= 31_000, "{born:?}");
    let teams = rig.outside(0, |instance, _| {
        [alice, mob].map(|entity| instance.sim.ents.team(entity))
    });
    assert_ne!(teams[0], teams[1]);
    let shells = shells_of(&ticks);
    assert!(
        shells.iter().all(|shell| shell.team == teams[0]),
        "{shells:?}"
    );
}

// the install and its readiness checks

/// The classes the engine list holds, the Tomb Raiser last.
const LISTED: [&str; 8] = [
    "icemage",
    "chloromancer",
    "adventurer",
    "neonninja",
    "gunslinger",
    "dracolyte",
    "knight",
    "tombraiser",
];

/// Whether `path` is an item of a listed class other than the Tomb Raiser, whose ready set must
/// not change.
fn kept(path: &str) -> bool {
    let class = class_of(path);
    class != "tombraiser" && LISTED.contains(&class)
}

/// The install's world content, or `None` without `TRV_INSTALL` (printed).
fn installed() -> Option<WorldContent> {
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return None;
    };
    let install = libretrv_content::Install::open(root).unwrap();
    Some(WorldContent::from_install(&install, "en").unwrap())
}

/// The class of the ability or gem at `path`, its second part.
fn class_of(path: &str) -> &str {
    path.split('/').nth(1).unwrap_or_default()
}

/// What [`turned_ready`] finds.
struct Turned<'a> {
    /// The ready abilities and gems.
    uses: Vec<&'a str>,
    /// The ready brain uses.
    brain: Vec<&'a str>,
    /// The mobs' own effects that are ready.
    own: Vec<&'a str>,
}

/// [`ready_reaching`], printed, asserting that no listed class's ability or gem but the Tomb
/// Raiser's is among them.
fn turned_ready(real: &WorldContent, before: impl Fn(&[&Prefab]) -> bool) -> Turned<'_> {
    let turned = ready_reaching(real, before);
    for path in &turned.uses {
        assert!(!kept(path), "{path}");
    }
    eprintln!("abilities and gems turned ready: {:?}", turned.uses);
    eprintln!("brain uses turned ready: {:?}", turned.brain);
    eprintln!("mobs' own effects turned ready: {:?}", turned.own);
    turned
}

/// The ready abilities and gems, brain uses and mobs' own effects whose reach `before` takes.
fn ready_reaching(real: &WorldContent, before: impl Fn(&[&Prefab]) -> bool) -> Turned<'_> {
    use libretrv_content::tables::Readiness;
    let (uses, prefabs) = (&real.abilities, &real.prefabs);
    let reach_of = |path: &str| prefabs.reach(uses.get(path).expect("held").reaches());
    let flipped: Vec<&str> = (uses.iter().map(|held| held.path.as_str()))
        .filter(|path| uses.engine_ready(path) && before(&reach_of(path).prefabs))
        .collect();
    let brain_uses: BTreeSet<&str> = (prefabs.iter())
        .flat_map(|prefab| prefab.sequences.iter().flat_map(|s| &s.abilities))
        .map(String::as_str)
        .collect();
    let brain: Vec<&str> = (brain_uses.into_iter())
        .filter(|path| {
            Readiness::of_brain_use(path, prefabs).chain_ready()
                && before(&prefabs.reach_mob([*path]).prefabs)
        })
        .collect();
    let own = (real.mob_kinds.values())
        .filter_map(|kind| kind.prefab.at_spawn.as_ref())
        .flat_map(|at_spawn| spawn_effects(at_spawn, true));
    let own: BTreeSet<&str> = own
        .map(String::as_str)
        .filter(|path| {
            Readiness::of_chain(path, prefabs).chain_ready()
                && before(&prefabs.reach_mob([*path]).prefabs)
        })
        .collect();
    Turned {
        uses: flipped,
        brain,
        own: own.into_iter().collect(),
    }
}

// deaths near a holder and of it

/// A hostile death near the holder and a minion's drain death fire their triggers.
#[test]
fn a_hostile_death_near_its_holder_and_a_minions_drain_death_fire_their_triggers() {
    use libretrv_content::tables::{Drain, FuelDef, FuelDefs, FuelMode};
    let path = |name: &str| prefab_key(&format!("abilities/test/tr6_{name}"));
    let fuel = |kind, amount| EffectDetail::Fuel { kind, amount };
    let trigger = |effect: &str, on_death, on_near_death| {
        EffectDetail::Trigger(Trigger {
            on_death,
            on_near_death,
            ..hearing(Applies {
                effect: path(effect),
                ..Applies::default()
            })
        })
    };
    let find = Pulse {
        applies: Applies {
            effect: path("spend"),
            ..Applies::default()
        },
        period: 100.0,
        ..still_pulse()
    };
    let owner = Finder {
        shape: None,
        types: vec![0],
        everywhere: true,
        ..finder_of(1, 1.0, &[IS_OWNER], NONE)
    };
    let drain = Drain {
        period: 1.0,
        health: 1_000,
        ..Drain::default()
    };
    let prefabs = vec![
        Prefab {
            path: path("minion"),
            lifetime: None,
            ..decoy()
        },
        effect(&path("near"), 0x12C, -1.0, &[], {
            let mut near = trigger("soul", false, true);
            if let EffectDetail::Trigger(near) = &mut near {
                near.blocked_tags = vec!["noxp".into()];
            }
            near
        }),
        effect(&path("soul"), 0x20C, 0.0, &[], fuel(6, 1.0)),
        effect(
            &path("dying"),
            0x12C,
            -1.0,
            &[],
            trigger("find", true, false),
        ),
        Prefab {
            finder: Some(Box::new(owner)),
            ..effect(&path("find"), 0x108, -1.0, &[], EffectDetail::Pulse(find))
        },
        effect(&path("spend"), 0x20C, 0.0, &[], fuel(1, -1.0)),
        effect(&path("drain"), 0x25E, -1.0, &[], EffectDetail::Drain(drain)),
        bare(&path("mark"), -1.0),
    ];
    let pool = |max| FuelDef {
        max,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let fuels = FuelDefs::from_defs([(1, pool(6.0)), (6, pool(3.0))]);
    let mut rig = Rig::with_content(Vec::new(), prefabs, |content| content.with_fuels(fuels));
    let (alice, _) = (rig.join(1), rig.join(2));
    let near = rig.mob_at(standing_mob(), 15.5, 0.5);
    let far = rig.mob_at(standing_mob(), 25.5, 0.5);
    let noxp = MobSeed {
        prefab: Some(Arc::default()),
        tags: vec!["noxp".into()],
        ..standing_mob()
    };
    let tagged = rig.mob_at(noxp, 8.5, 0.5);
    rig.place(1, 0.5, 0.5);
    let spawned = rig.spawn(
        EntitySpawn::new(&path("minion"), [0.5, GROUND, 2.5], alice),
        0,
    );
    let minion = sown(&spawned)[0].entity;
    let apply = |rig: &mut Rig, holder, name: &str, ms| {
        rig.outside(ms, |instance, now| {
            let sim = &mut instance.sim;
            sim.apply((holder, alice, None), &path(name), Via::Applier, now)
        })
    };
    apply(&mut rig, alice, "near", 100);
    apply(&mut rig, minion, "dying", 100);
    rig.outside(100, |instance, now| {
        instance.sim.change_fuel(alice, 1, 3.0, now)
    });
    // Alice's pools as each of `events` changes them.
    let changes = |events: &[Outgoing]| -> Vec<(u32, f32, f32)> {
        let changed = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::FuelChanged {
                entity,
                kind,
                old,
                new,
                ..
            } if *entity == alice => Some((*kind, *old, *new)),
            _ => None,
        });
        changed.collect()
    };
    let blow = flat_hit(1_000_000_000);
    // The `noxp` mob's death is heard too: f30 is not read on a death (FACT `FUN_140655a20`, its
    // tests in the hit gate `FUN_1406551e0` alone).
    for (mob, x, ms, gained) in [
        (near, 16.5, 200, vec![(6, 0.0, 1.0)]),
        (far, 26.5, 300, vec![]),
        (tagged, 9.5, 350, vec![(6, 1.0, 2.0)]),
    ] {
        rig.place(2, x, 0.5);
        let now = rig.at(ms);
        let struck = rig
            .registry
            .strike(SessionId(2), Strike::Ability, Some(&blow), now, &|_| true);
        let struck = struck.unwrap().events;
        let died = |e: &&WorldEvent| matches!(e, WorldEvent::MobHit { died: true, mob: m, .. } if *m == mob);
        assert!(to(&struck, 1).iter().any(died));
        assert!(changes(&struck).is_empty());
        assert_eq!(changes(&rig.tick(ms + 40)), gained, "{ms}");
    }
    // The drain's death: her pool 1 down at the next tick, once.
    let drained = apply(&mut rig, minion, "drain", 400).events;
    assert!(changes(&drained).is_empty());
    let dead = apply(&mut rig, minion, "mark", 420);
    assert_eq!(dead.outcome(), Some(&Outcome::Refused(Refusal::NoHolder)));
    assert_eq!(changes(&rig.tick(440)), [(1, 3.0, 2.0)]);
    let later: Vec<Outgoing> = (12..20).flat_map(|tick| rig.tick(tick * 40)).collect();
    assert!(changes(&later).is_empty());
    let gone = apply(&mut rig, minion, "mark", 820);
    assert_eq!(gone.outcome(), Some(&Outcome::Refused(Refusal::NoHolder)));
}

/// The Tomb Raiser's passive: an f17 trigger hears its holder's kill of a mob, by its own hit, its
/// bullet or its damage over time, but not its minion's (FACT `FUN_140655a20`: the killer is the
/// holder), and f22 gates on the dead mob's tags.
#[test]
fn a_kill_fires_its_killers_f17_trigger_unless_a_minion_made_it_and_f22_gates_the_dead() {
    use libretrv_content::tables::{FuelDef, FuelDefs, FuelMode};
    let path = |name: &str| prefab_key(&format!("abilities/test/sp3_{name}"));
    let kills = |gain: &str, dead_tag: &str| {
        EffectDetail::Trigger(Trigger {
            on_kill: true,
            dead_tag: dead_tag.into(),
            ..hearing(by_holder(&path(gain)))
        })
    };
    let fuel = |kind| EffectDetail::Fuel { kind, amount: 1.0 };
    let lethal = 1_000_000_000;
    let burn = DamageOverTime {
        tick: hit(lethal, ""),
        interval: 0.5,
        ..over_time()
    };
    let drain = Drain {
        period: 1.0,
        health: 1_000,
        ..Drain::default()
    };
    // Of a mob's outgoing factor, which its minion's hits read.
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 1.0;
    stats[crate::combat::OUTGOING_DAMAGE] = 1.0;
    let prefabs = vec![
        projectile(
            BULLET,
            0x40F,
            Some(MeleeShape::Sphere { radius: 0.25 }),
            hit(lethal, ""),
            0.0,
        ),
        effect(&path("kills"), 0x12C, -1.0, &[], kills("gain", "")),
        effect(&path("zq_kills"), 0x12C, -1.0, &[], kills("zq_gain", "zq")),
        effect(&path("gain"), 0x20C, 0.0, &[], fuel(9)),
        effect(&path("zq_gain"), 0x20C, 0.0, &[], fuel(8)),
        spawner(&path("born"), &path("w"), &[]),
        Prefab {
            path: path("w"),
            stats: Some(stats),
            at_spawn: None,
            lifetime: None,
            ..decoy()
        },
        effect(
            &path("burn"),
            0x138,
            2.0,
            &[],
            EffectDetail::Damage(Box::new(burn)),
        ),
        effect(&path("drain"), 0x25E, -1.0, &[], EffectDetail::Drain(drain)),
    ];
    let pool = FuelDef {
        max: 9.0,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let fuels = FuelDefs::from_defs([(8, pool.clone()), (9, pool)]);
    let mut rig = Rig::with_content(vec![shooter(30.0, 1.0)], prefabs, |content| {
        content.with_fuels(fuels)
    });
    let (alice, _) = (rig.join(1), rig.join(2));
    let zq = MobSeed {
        prefab: Some(Arc::default()),
        tags: vec!["zq".into()],
        ..standing_mob()
    };
    let [shot, struck, burnt, minions, tagged] = [
        rig.mob_at(standing_mob(), 4.5, 0.5),
        rig.mob_at(standing_mob(), 20.5, 0.5),
        rig.mob_at(standing_mob(), 40.5, 0.5),
        rig.mob_at(standing_mob(), 60.5, 0.5),
        rig.mob_at(zq, 80.5, 0.5),
    ];
    rig.place(1, 0.5, 0.5);
    rig.place(2, -40.5, 0.5);
    let apply = |rig: &mut Rig, (holder, caster), name: &str, ms| {
        rig.outside(ms, |instance, now| {
            instance.apply_effect((holder, caster, None), &path(name), Via::Applier, now)
        })
    };
    apply(&mut rig, (alice, alice), "kills", 0);
    apply(&mut rig, (alice, alice), "zq_kills", 0);
    let hers = apply(&mut rig, (alice, alice), "born", 0);
    let w = sown(&hers)[0].entity;
    // Alice's pools 8 and 9 as `events` change them, and whether `mob` died among them.
    let changes = |events: &[Outgoing]| -> Vec<(u32, f32, f32)> {
        let changed = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::FuelChanged {
                entity,
                kind,
                old,
                new,
                ..
            } if *entity == alice => Some((*kind, *old, *new)),
            _ => None,
        });
        changed.collect()
    };
    let died = |events: &[Outgoing], mob| {
        to(events, 1).into_iter().any(
            |event| matches!(event, WorldEvent::MobHit { died: true, mob: m, .. } if *m == mob),
        )
    };
    let ticks = |rig: &mut Rig, from: u64, until: u64| -> Vec<Outgoing> {
        (from..until)
            .step_by(40)
            .flat_map(|ms| rig.tick(ms))
            .collect()
    };
    let blow = flat_hit(lethal);
    let strike = |rig: &mut Rig, ms| {
        let now = rig.at(ms);
        let struck =
            (rig.registry).strike(SessionId(1), Strike::Ability, Some(&blow), now, &|_| true);
        struck.unwrap().events
    };
    // Her bullet's kill.
    let mut fired = rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 100);
    fired.extend(ticks(&mut rig, 140, 500));
    assert!(died(&fired, shot));
    assert_eq!(changes(&fired), [(9, 0.0, 1.0)]);
    // Her own hit's, heard at the next tick.
    rig.place(1, 21.5, 0.5);
    let hit = strike(&mut rig, 500);
    assert!(died(&hit, struck) && changes(&hit).is_empty());
    assert_eq!(changes(&rig.tick(540)), [(9, 1.0, 2.0)]);
    // Her damage over time's.
    let mut over = apply(&mut rig, (burnt, alice), "burn", 600);
    over.extend(ticks(&mut rig, 640, 1_300));
    assert!(died(&over, burnt));
    assert_eq!(changes(&over), [(9, 2.0, 3.0)]);
    // Her minion's burn, its dealer the minion as for its own swing: no one's kill.
    let mut theirs = apply(&mut rig, (minions, w), "burn", 1_300);
    theirs.extend(ticks(&mut rig, 1_340, 2_000));
    assert!(died(&theirs, minions), "{theirs:?}");
    assert!(changes(&theirs).is_empty(), "{theirs:?}");
    // A `zq` mob's: both triggers.
    rig.place(1, 81.5, 0.5);
    let mut hit = strike(&mut rig, 2_000);
    hit.extend(rig.tick(2_040));
    assert!(died(&hit, tagged));
    assert_eq!(changes(&hit), [(9, 3.0, 4.0), (8, 0.0, 1.0)]);
    // Her minion's death by drain: nothing.
    let mut drained = apply(&mut rig, (w, alice), "drain", 2_100);
    drained.extend(ticks(&mut rig, 2_140, 3_000));
    assert!(changes(&drained).is_empty());
    let gone = rig.outside(3_000, |instance, now| {
        let sim = &mut instance.sim;
        sim.apply((w, alice, None), &path("gain"), Via::Applier, now)
    });
    assert_eq!(gone.outcome(), Some(&Outcome::Refused(Refusal::NoHolder)));
}

/// EV9: in a PvP world a player's bullet lands on another player's pet of 0x02 f6 as a mob's hit
/// would, and the kill fires the killer's f17, since the pet holds a brain (FACT
/// `FUN_140655a20`); out of PvP the bullet passes it.
#[test]
fn killing_another_players_pet_in_pvp_fires_f17() {
    use libretrv_content::tables::{FuelDef, FuelDefs, FuelMode};
    let path = |name: &str| prefab_key(&format!("abilities/test/ev9_{name}"));
    let kills = EffectDetail::Trigger(Trigger {
        on_kill: true,
        ..hearing(by_holder(&path("gain")))
    });
    let gain = EffectDetail::Fuel {
        kind: 9,
        amount: 1.0,
    };
    let lethal = hit(1_000_000_000, "");
    // Of 1 health, which takes a hit whole.
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 1.0;
    stats[crate::combat::INCOMING_DAMAGE] = 1.0;
    let prefabs = vec![
        projectile(
            BULLET,
            0x40F,
            Some(MeleeShape::Sphere { radius: 0.25 }),
            lethal,
            0.0,
        ),
        effect(&path("kills"), 0x12C, -1.0, &[], kills),
        effect(&path("gain"), 0x20C, 0.0, &[], gain),
        spawner(&path("born"), &path("pet"), &[]),
        Prefab {
            path: path("pet"),
            hittable: true,
            stats: Some(stats),
            at_spawn: None,
            lifetime: None,
            rigid_body: Some(RigidBody {
                mask: 208,
                group: 4,
                aabb: None,
                capsule: Some(BodyCapsule {
                    radius: 0.5,
                    height: 0.5,
                }),
                parts: Vec::new(),
            }),
            ..decoy()
        },
    ];
    let pool = FuelDef {
        max: 9.0,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let fuels = FuelDefs::from_defs([(9, pool)]);
    let mut rig = Rig::with_content(vec![shooter(30.0, 1.0)], prefabs, |content| {
        content.with_fuels(fuels)
    });
    let (alice, bob) = (rig.join(1), rig.join(2));
    rig.place(1, 0.5, 0.5);
    rig.place(2, 4.5, 0.5);
    let apply = |rig: &mut Rig, (holder, caster), name: &str, ms| {
        rig.outside(ms, |instance, now| {
            instance.apply_effect((holder, caster, None), &path(name), Via::Applier, now)
        })
    };
    apply(&mut rig, (alice, alice), "kills", 0);
    let pet = sown(&apply(&mut rig, (bob, bob), "born", 0))[0].entity;
    rig.place(2, -40.5, 0.5);
    let gained = |events: &[Outgoing]| {
        to(events, 1).into_iter().any(|event| {
            matches!(event, WorldEvent::FuelChanged { entity, kind: 9, .. } if *entity == alice)
        })
    };
    // Her bullet along +x through the pet at `ms`, and the ticks of the 0.4 s after.
    let shoot = |rig: &mut Rig, ms: u64| {
        let mut events = rig.fire(alice, [0.5, 32.5, 0.5], [1.0, 0.0, 0.0], 1, ms);
        for at in (ms + 40..ms + 400).step_by(40) {
            events.extend(rig.tick(at));
        }
        events
    };
    let alive = |rig: &mut Rig| {
        rig.outside(0, |instance, _| {
            let vitals = instance.sim.ents.vitals.get(&pet);
            vitals.is_some_and(Vitals::alive)
        })
    };
    // Out of PvP her bullet passes Bob's pet.
    let passed = shoot(&mut rig, 100);
    assert!(alive(&mut rig) && !gained(&passed), "{passed:?}");
    // In PvP it kills the pet, and her f17 fires.
    rig.pvp();
    let killed = shoot(&mut rig, 1_000);
    assert!(!alive(&mut rig), "{killed:?}");
    assert!(gained(&killed), "{killed:?}");
}

// a minion's live stats, its pools and the absorb

/// A minion's pool fills from its absorbs, and its hits take its held mods.
#[test]
fn a_minions_pool_fills_from_its_absorbs_and_its_hits_take_its_held_mods() {
    use libretrv_content::tables::{Absorb, FuelDef, FuelDefs, FuelMode, HAS_TAG, TagOwner};
    const PECK: &str = "abilities/test/chicken_peck";
    let path = |name: &str| prefab_key(&format!("abilities/test/tr7_{name}"));
    let absorb = |name: &str, kind, to_parent, removes| {
        let absorb = Absorb {
            amount: 1.0,
            kind,
            to_parent,
            removes,
        };
        effect(&path(name), 0x260, 0.1, &[], EffectDetail::Absorb(absorb))
    };
    let finding = |name: &str, owner, absorbs: &str| {
        let pulse = Pulse {
            applies: Applies {
                effect: path(absorbs),
                ..Applies::default()
            },
            period: 100.0,
            ..still_pulse()
        };
        let filter = Filter::Class {
            name: HAS_TAG.to_owned(),
            tag: "t".to_owned(),
            owner,
        };
        Prefab {
            finder: Some(Box::new(Finder {
                filter,
                ..finder_of(-1, 10.0, &[], NONE)
            })),
            ..effect(&path(name), 0x108, -1.0, &[], EffectDetail::Pulse(pulse))
        }
    };
    let harder = EffectDetail::Stats(StatEffect {
        modifiers: vec![Modifier {
            stat: OUTGOING_DAMAGE as i64,
            op: 1,
            amount: 0.75,
            ..cast_slow()
        }],
        holder_is_source: false,
    });
    let peck = brain_swing(
        PECK,
        DamageInfo {
            damage_type: 0,
            factor: 2.0,
            ..DamageInfo::DEFAULT
        },
        MeleeShape::Sphere { radius: 2.0 },
        0.0,
    );
    let golem = Prefab {
        path: path("golem"),
        components: [decoy().components, vec![0x1CC]].concat(),
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: vec![path("golem_find")],
        }),
        lifetime: None,
        ..decoy()
    };
    let also = vec![
        golem,
        finding("golem_find", TagOwner::Shared, "golem_absorb"),
        absorb("golem_absorb", 4, true, false),
        finding("recount", TagOwner::Searcher, "recount_absorb"),
        absorb("recount_absorb", 1, true, false),
        absorb("eaten", 1, false, true),
        effect(&path("harder"), 0x110, -1.0, &[], harder),
        peck,
    ];
    let pool = |max| FuelDef {
        max,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let fuels = FuelDefs::from_defs([(1, pool(6.0)), (4, pool(7.0))]);
    let ring = Ring {
        radius: 1.0,
        velocity: [0.0, 4.0, 3.0],
        offset: [0.0, 0.5, 0.0],
    };
    // A 0x140 makes it a holder.
    let tagged = Prefab {
        tags: vec![NO_AGGRO.into(), "t".into()],
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: Vec::new(),
        }),
        ..chicken()
    };
    let (mut rig, alice) = wearing_ring_in(
        (ring, 2),
        (tagged, 12.0),
        (&[], also),
        (&[], |mut content: WorldContent| {
            let key = (prefab_key(THROWN), prefab_key(PECK));
            let swing = swing_path(PECK, 0.8, &[(0.2, "hit_begin"), (0.6, "hit_end")]);
            content.swings = [(key, swing)].into_iter().collect();
            content.with_fuels(fuels)
        }),
    );
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(standing_mob(), 6.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let [m1, m2] = [0, 1].map(|at| sown(&told)[at].entity);
    // Pools as the watcher is told of them.
    let pools = |events: &[Outgoing]| -> Vec<(EntityId, u32, f32, f32)> {
        let changed = to(events, 2).into_iter().filter_map(|event| match event {
            WorldEvent::FuelChanged {
                entity,
                kind,
                old,
                new,
                ..
            } => Some((*entity, *kind, *old, *new)),
            _ => None,
        });
        changed.collect()
    };
    let apply = |rig: &mut Rig, holder, name: &str, ms| {
        rig.outside(ms, |instance, now| {
            let sim = &mut instance.sim;
            sim.apply((holder, alice, None), &path(name), Via::Applier, now)
        })
    };
    let marked = apply(&mut rig, m1, "harder", 20).events;
    let sheet =
        |e: &&WorldEvent| matches!(e, WorldEvent::MobSheetChanged { mob, .. } if *mob == m1);
    assert!(to(&marked, 2).iter().any(sheet), "{marked:?}");
    let born = rig.spawn(
        EntitySpawn::new(&path("golem"), [0.5, GROUND, 2.5], alice),
        30,
    );
    let g = sown(&born)[0].entity;
    assert_eq!(pools(&born), [(g, 4, 0.0, 1.0), (g, 4, 1.0, 2.0)]);
    let recounted = apply(&mut rig, alice, "recount", 40).events;
    assert_eq!(
        pools(&recounted),
        [(alice, 1, 0.0, 1.0), (alice, 1, 1.0, 2.0)]
    );
    // Each chicken's first hit on the mob.
    let mut first: BTreeMap<EntityId, f64> = BTreeMap::new();
    let mut ms = 50;
    while first.len() < 2 && ms < 6_000 {
        ms += 40;
        for event in to(&rig.tick(ms), 1) {
            if let WorldEvent::MobHit {
                mob: hit,
                attacker,
                amount,
                ..
            } = event
                && *hit == mob
            {
                first.entry(*attacker).or_insert(*amount);
            }
        }
    }
    // Stat 0 × f12 × stat 12: 50 × 2 × 1, and × 1.75 under the mod.
    assert_eq!(
        (first.get(&m1), first.get(&m2)),
        (Some(&175.0), Some(&100.0))
    );
    let eaten = apply(&mut rig, m1, "eaten", ms + 10).events;
    assert_eq!(pools(&eaten), [(alice, 1, 2.0, 3.0)]);
    assert_eq!(
        gone(&rig.tick(ms + 40))
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        [m1]
    );
}

// a minion's fuel upgrades and its scale

/// A minion's fuel upgrades stack once each, and its scale applies once.
#[test]
fn a_minions_fuel_upgrades_stack_once_each_and_its_scale_applies_once() {
    use libretrv_content::tables::{FuelDef, FuelDefs, FuelMode, FuelUpgrade, FuelUpgrades};
    const PECK: &str = "abilities/test/chicken_peck";
    let path = |name: &str| prefab_key(&format!("abilities/test/tr8_{name}"));
    let add = |stat: usize, amount| Modifier {
        stat: stat as i64,
        op: 1,
        amount,
        ..cast_slow()
    };
    let later = |level| FuelUpgrade {
        level,
        mods: vec![add(OUTGOING_DAMAGE, 0.75), add(2, 5000.0)],
        effects: vec![path("grow")],
        action_time: None,
    };
    let first = FuelUpgrade {
        mods: vec![add(OUTGOING_DAMAGE, 4.5)],
        effects: Vec::new(),
        ..later(0.0)
    };
    let upgrades = FuelUpgrades {
        kind: 4,
        upgrades: vec![first, later(1.0), later(2.0)],
    };
    let mut golem = chicken();
    if let Some(stats) = &mut golem.stats {
        stats[0] = 10.0;
        stats[OUTGOING_DAMAGE] = 0.5;
    }
    let golem = Prefab {
        path: path("golem"),
        components: [golem.components.clone(), vec![0x140, 0x1CC, 0x20E]].concat(),
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: Vec::new(),
        }),
        upgrades: Some(upgrades),
        ..golem
    };
    let (grow, fill) = (
        EffectDetail::Resize {
            factor: 1.2,
            other_parts: false,
        },
        EffectDetail::Fuel {
            kind: 4,
            amount: 1.0,
        },
    );
    let peck = brain_swing(
        PECK,
        DamageInfo {
            damage_type: 0,
            factor: 2.0,
            ..DamageInfo::DEFAULT
        },
        MeleeShape::Sphere { radius: 2.0 },
        0.0,
    );
    let prefabs = vec![
        golem,
        effect(&path("grow"), 0x156, -1.0, &[], grow),
        effect(&path("fill"), 0x20C, 0.1, &[], fill),
        peck,
    ];
    let pool = FuelDef {
        max: 7.0,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let mut rig = Rig::with_content(Vec::new(), prefabs, |mut content: WorldContent| {
        let key = (path("golem"), prefab_key(PECK));
        let swing = swing_path(PECK, 0.8, &[(0.2, "hit_begin"), (0.6, "hit_end")]);
        content.swings = [(key, swing)].into_iter().collect();
        content.with_fuels(FuelDefs::from_defs([(4, pool)]))
    });
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(standing_mob(), 6.5, 0.5);
    let [g1, g2] = [(20, -0.5), (30, 1.5)].map(|(ms, z)| {
        let born = rig.spawn(
            EntitySpawn::new(&path("golem"), [4.5, GROUND, z], alice),
            ms,
        );
        let g = sown(&born)[0].entity;
        // Its upgrade 0 in its birth's frame, its source itself.
        let first = to(&born, 2).into_iter().find_map(|event| match event {
            WorldEvent::MobSheetChanged { mob, change } if *mob == g => Some(change.clone()),
            _ => None,
        });
        let added: Vec<(i64, f32, i64)> = (first.expect("upgrade 0").added.iter())
            .map(|(_, entry)| (entry.modifier.stat, entry.modifier.amount, entry.source))
            .collect();
        assert_eq!(added, [(OUTGOING_DAMAGE as i64, 4.5, g.0 as i64)]);
        g
    });
    let mut filled = Vec::new();
    for ms in [40, 50] {
        filled.extend(rig.outside(ms, |instance, now| {
            let fill = path("fill");
            instance
                .sim
                .apply((g2, alice, None), &fill, Via::Applier, now)
                .events
        }));
    }
    let watched = to(&filled, 2);
    let health: Vec<f64> = (watched.iter())
        .filter_map(|event| match event {
            WorldEvent::MobHealth { mob, health } if *mob == g2 => Some(*health),
            _ => None,
        })
        .collect();
    assert_eq!(health, [5_100.0, 10_100.0]);
    let sizes: Vec<(f32, Option<[f32; 3]>)> = (watched.iter())
        .filter_map(|event| match event {
            WorldEvent::Scaled {
                entity,
                scale,
                bounds,
                ..
            } if *entity == g2 => Some((*scale, *bounds)),
            _ => None,
        })
        .collect();
    assert_eq!(sizes.len(), 1, "{sizes:?}");
    assert!(near(sizes[0].0, 1.2) && near(sizes[0].1.unwrap()[1], 1.2));
    // Each golem's first hit on the mob: stat 0 × f12 × stat 12, 10 × 2 × 5 and 10 × 2 × 6.5.
    let mut first: BTreeMap<EntityId, f64> = BTreeMap::new();
    let mut ms = 60;
    while first.len() < 2 && ms < 6_000 {
        ms += 40;
        for event in to(&rig.tick(ms), 1) {
            if let WorldEvent::MobHit {
                mob: hit,
                attacker,
                amount,
                ..
            } = event
                && *hit == mob
            {
                first.entry(*attacker).or_insert(*amount);
            }
        }
    }
    assert_eq!(
        (first.get(&g1), first.get(&g2)),
        (Some(&100.0), Some(&130.0))
    );
}

// a leech and a channel's heal of its user's minions

/// A channel's leech heals once a tick, and its heal reaches its user's own minions, not another's.
#[test]
fn a_channels_leech_heals_once_a_tick_and_its_heal_reaches_its_users_own_minions() {
    use libretrv_content::tables::{CHANNEL_USE, ChannelUse, ClassChannels, Leech};
    let path = |name: &str| prefab_key(&format!("abilities/test/tr9_{name}"));
    let beam = path("beam");
    let list = |effects: &[&str]| {
        EffectDetail::Apply(ApplyEffects {
            effects: effects.iter().map(|name| path(name)).collect(),
            ..ApplyEffects::default()
        })
    };
    let gated = |name: &str, leech: &str, condition| Prefab {
        requirements: Some(Requirements {
            conditions: vec![condition],
            of_controller: false,
        }),
        ..effect(&path(name), 0x5C, f32::MIN, &[], list(&[leech]))
    };
    let leech = |name: &str, health| {
        let leech = Leech {
            health,
            energy: 0.0,
            once: true,
            cooldown: 0.0,
        };
        effect(&path(name), 0x232, 0.1, &[], EffectDetail::Leech(leech))
    };
    let zoned = || Condition::ZoneTag(vec!["a".into()]);
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 100.0;
    let minion = Prefab {
        path: path("minion"),
        health: Some(50.0),
        stats: Some(stats),
        lifetime: None,
        ..decoy()
    };
    let prefabs = vec![
        effect(
            &path("split"),
            0x5C,
            f32::MIN,
            &[],
            list(&["spawn", "ultra_spawn"]),
        ),
        gated("spawn", "leech", Condition::SetNone(vec![zoned()])),
        gated("ultra_spawn", "ultra", zoned()),
        leech("leech", 0.1),
        leech("ultra", 5.0),
        minion,
    ];
    let hit = DamageParameters {
        hit: DamageInfo {
            flat: 100,
            damage_type: 0,
            ..DamageInfo::DEFAULT
        },
        on_hit: String::new(),
        second_effect: path("split"),
    };
    let channel = ChannelUse {
        state: "melee".into(),
        volume: Some(MeleeVolume {
            shape: MeleeShape::Sphere { radius: 3.0 },
            bone: None,
        }),
        period: 0.25,
        mods: Vec::new(),
        cooldown: 0.0,
        at_event: false,
        most: 50,
        heal: HealingParameters {
            health: 3,
            ..HealingParameters::default()
        },
        unread: false,
    };
    let held = AbilityUse {
        path: beam.clone(),
        components: vec![CHANNEL_USE],
        kind: UseKind::Channel(channel),
        hits: vec![(CHANNEL_USE, 6, hit)],
        ..AbilityUse::default()
    };
    let posed = swing_path(&beam, 10.0, &[]);
    let mut rig = Rig::with_content(vec![held], prefabs, |mut content| {
        content.channels = ClassChannels::from_iter([((beam.clone(), "zq.gsf".to_owned()), posed)])
            .with_set("knight", "zq.gsf");
        content
    });
    let (alice, bob) = (rig.join(1), rig.join(2));
    rig.place(1, 0.5, 0.5);
    rig.place(2, 0.5, 8.5);
    let born = |rig: &mut Rig, owner, [x, z]: [f32; 2]| {
        let spawn = EntitySpawn::new(&path("minion"), [x, GROUND, z], owner);
        sown(&rig.spawn(spawn, 0))[0].entity
    };
    let hers = born(&mut rig, alice, [0.5, 2.0]);
    born(&mut rig, bob, [2.0, 0.5]);
    rig.outside(0, |instance, now| instance.sim.spiked(alice, 0.5, now));
    let healed = |events: &[Outgoing]| -> Vec<(EntityId, f64)> {
        let healed = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::Healed { target, amount, .. } => Some((*target, *amount)),
            _ => None,
        });
        healed.collect()
    };
    let begin = begin(9_040, 1, &beam);
    let mut events = rig.input(1, 100, begin);
    for ms in (140..=300).step_by(40) {
        events.extend(rig.tick(ms));
    }
    assert_eq!(healed(&events), [(hers, 3.0)]);
    // Two mobs come within its sphere for its next tick, at 350 ms.
    let mobs = [(2.0, -1.0), (-1.0, 0.5)].map(|(x, z)| rig.mob_at(standing_mob(), x, z));
    rig.place(2, 0.5, 8.5);
    let ticked = |rig: &mut Rig, from: u64| {
        let mut events = Vec::new();
        for ms in (from..from + 200).step_by(40) {
            events.extend(rig.tick(ms));
        }
        let hits = hits(&to(&events, 1));
        assert_eq!(hits.iter().map(|(mob, _)| *mob).collect::<Vec<_>>(), mobs);
        let first = hits[0].1;
        assert!(first >= 10.0, "{hits:?}");
        let mut heals = healed(&events);
        heals.sort_by_key(|(target, _)| *target);
        let mut want = vec![(alice, (first * 0.1).trunc()), (hers, 3.0)];
        want.sort_by_key(|(target, _)| *target);
        assert_eq!(heals, want);
    };
    // Held unspent as that tick begins, the leech hears its first landing as it lands, and its
    // refresh by the f20 does not hear it again.
    rig.outside(330, |instance, now| {
        instance.apply_effect((alice, alice, None), &path("leech"), Via::Applier, now)
    });
    ticked(&mut rig, 340);
    // Gone by the tick at 600 ms, the leech the f20 puts on anew hears that tick's first landing.
    ticked(&mut rig, 540);
}

// a leech of every hit and a player's knockback guard

/// A leech of every hit heals each landing its holder is named for, and no tick on a foe.
#[test]
fn a_leech_of_every_hit_heals_each_landing_its_holder_is_named_for_and_no_tick_on_a_foe() {
    use libretrv_content::tables::Leech;
    let path = |name: &str| prefab_key(&format!("abilities/test/rv1_{name}"));
    let leech = Leech {
        health: 0.05,
        energy: 0.0,
        once: false,
        cooldown: 0.0,
    };
    let cost = EffectDetail::Damage(Box::new(DamageOverTime {
        start: hit(200, ""),
        ..over_time()
    }));
    let prefabs = vec![
        refreshable(effect(
            &path("leech"),
            0x232,
            1.1,
            &[],
            EffectDetail::Leech(leech),
        )),
        effect(&path("cost"), 0x138, 0.1, &[], cost),
        burn(0.2, hit(300, "")),
    ];
    let mut leeching = hit(100, "");
    leeching.second_effect = path("leech");
    // An item whose hit's f20 is the leech is ready.
    let bullet = projectile(BULLET, 0x40F, None, leeching.clone(), 0.0);
    let held = [&prefabs[..], &[bullet]].concat();
    let listed =
        AbilityUses::from_uses([shooter(30.0, 1.0)]).with_readiness(&Prefabs::from_prefabs(held));
    assert!(
        listed.engine_ready(SHOOTER),
        "{:?}",
        listed.readiness(SHOOTER)
    );
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[MAX_HEALTH] = 10_000.0;
        seed
    });
    rig.join(2);
    let still = unhurt_standing_mob();
    let mobs = rig.mobs(1, still, 3);
    rig.outside(0, |instance, now| instance.sim.spiked(alice, 0.5, now));
    let plain = hit(100, "");
    // A pass of `melee` at `ms`: its hits' amounts and her heals, in order.
    let pass = |rig: &mut Rig, ms, melee: &DamageParameters| {
        let own = Some(crate::EngineMelee {
            hit: melee,
            slot_type: Some(17),
            tags: &[],
        });
        let now = rig.at(ms);
        let damage = (Some(&melee.hit), own);
        let struck =
            (rig.registry).strike_with(SessionId(1), Strike::Ability, damage, now, &|_| true);
        let events = struck.unwrap().events;
        let hits = hits(&to(&events, 1)).into_iter().map(|(_, amount)| amount);
        (hits.collect::<Vec<f64>>(), healed(&events, alice))
    };
    let leeched = |hits: &[f64]| -> Vec<f64> {
        let share = f64::from(0.05_f32);
        hits.iter().map(|amount| (amount * share).trunc()).collect()
    };
    for ms in [400, 900] {
        let (hits, heals) = pass(&mut rig, ms, &leeching);
        assert!(
            hits.len() == 3 && hits.iter().all(|amount| *amount >= 20.0),
            "{hits:?}"
        );
        assert_eq!(heals, leeched(&hits), "at {ms}");
    }
    // Her burn on a mob ticks every 0.2 s from 920 ms while the leech holds, to 2 s.
    let mut events = rig.outside(920, |instance, now| {
        instance.apply_effect((mobs[0], alice, None), BURN, Via::Hit, now)
    });
    for ms in (960..=1_920).step_by(40) {
        events.extend(rig.tick(ms));
    }
    let ticks = (to(&events, 1).into_iter()).filter(|event| {
        matches!(
            event,
            WorldEvent::MobHit {
                form: HitForm::Effect { .. },
                ..
            }
        )
    });
    assert!(ticks.count() >= 4);
    assert!(healed(&events, alice).is_empty());
    let events = rig.outside(1_960, |instance, now| {
        instance.apply_effect((alice, alice, None), &path("cost"), Via::Applier, now)
    });
    assert_eq!(healed(&events, alice), [10.0]);
    for ms in (2_000..=2_400).step_by(40) {
        rig.tick(ms);
    }
    let (hits, heals) = pass(&mut rig, 2_400, &plain);
    assert!(hits.len() == 3 && heals.is_empty(), "{hits:?} {heals:?}");
}

/// The heals of `target` in `events` to session 1, in order.
fn healed(events: &[Outgoing], target: EntityId) -> Vec<f64> {
    let heals = to(events, 1).into_iter().filter_map(|event| match event {
        WorldEvent::Healed {
            target: of, amount, ..
        } if *of == target => Some(*amount),
        _ => None,
    });
    heals.collect()
}

/// A player's knockback guard stops a mob's push and lifts her by its knock-up alone.
#[test]
fn a_players_knockback_guard_stops_a_mobs_push_and_lifts_by_its_knock_up_alone() {
    use libretrv_content::tables::DamageModifier;
    let path = |name: &str| prefab_key(&format!("abilities/test/rv1_{name}"));
    let guard = |name: &str, capacity| {
        let guard = DamageModifier {
            damage: 1.0,
            push: 0.0,
            push_floor: 0.0,
            capacity,
            energy: 1.0,
            shows: false,
            types: Vec::new(),
        };
        effect(
            &path(name),
            0x20A,
            60.0,
            &[],
            EffectDetail::DamageModifier(guard),
        )
    };
    let capped = AbilityUse {
        path: path("capped_cast"),
        ..item_burst(&path("capped"))
    };
    let uses = vec![item_burst(&path("guard")), capped];
    let mut rig = Rig::new(uses, vec![guard("guard", -1.0), guard("capped", 0.5)]);
    let abilities = &rig.view().content().abilities;
    // A guard with a capacity runs too, and goes once its hits reach it (`effects::shield`).
    assert!(abilities.engine_ready(BURST) && abilities.engine_ready(&path("capped_cast")));
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[MAX_HEALTH] = 10_000.0;
        seed
    });
    rig.join(2);
    let mob = rig.mob_at(standing_mob(), 3.5, 0.5);
    rig.place(1, 0.5, 0.5);
    // The mob's hit `damage` on her at `ms`: what it took and its push.
    let blow = |rig: &mut Rig, ms, damage| {
        rig.outside(ms, |instance, now| {
            let sim = &mut instance.sim;
            let dealer = sim.dealer_of(mob, None, now).unwrap();
            let hit = Hit {
                dealer,
                damage,
                form: HitForm::Direct,
                tags: &[],
                spike: false,
            };
            let landing = sim.land(alice, &hit, now, Rolls::Never).unwrap();
            let hurt = to(&landing.events, 1)
                .into_iter()
                .find_map(|event| match event {
                    WorldEvent::PlayerHurt { amount, push, .. } => Some((*amount, *push)),
                    _ => None,
                });
            hurt.expect("hurt")
        })
    };
    let pushing = DamageInfo {
        flat: 100,
        knockback_factor: 1.5,
        ..DamageInfo::DEFAULT
    };
    let lifting = DamageInfo {
        flat: 100,
        knockup: 0.5,
        knockback_from: 1_000,
        ..DamageInfo::DEFAULT
    };
    assert_eq!(blow(&mut rig, 100, lifting).1, None);
    let (bare, push) = blow(&mut rig, 500, pushing);
    assert!(push.is_some_and(|push| push[0] < -1.0), "{push:?}");
    rig.outside(600, |instance, now| {
        instance.apply_effect((alice, alice, None), &path("guard"), Via::Applier, now)
    });
    assert_eq!(blow(&mut rig, 900, pushing), (bare, None));
    assert_eq!(
        blow(&mut rig, 1_300, lifting),
        (bare, Some([0.0, 2.5, 0.0]))
    );
}

// a shaped hit's block part

/// A shaped hit's block part wears the tufts in its wedge, and a player's shaped hit can crit.
#[test]
fn a_shaped_hits_block_part_wears_the_tufts_in_its_wedge_and_a_players_shaped_hit_can_crit() {
    use libretrv_content::tables::{BlockPart, ShapedHit};
    let path = |name: &str| prefab_key(&format!("abilities/test/rv2_{name}"));
    let mut damage = hit(100, "");
    (damage.hit.critical, damage.hit.block_damage) = (0.5, 10);
    // The largest roll the dice give is 1 − 2⁻²⁴; a mob's roll is 1.0.
    (damage.hit.power, damage.hit.critical_chance) = (Some(100), 1.0 - f32::EPSILON / 2.0);
    let part = BlockPart {
        hardness: [100, 100],
        refused_flags: 0,
        shape: MeleeShape::Wedge {
            near: 0.5,
            far: 3.5,
            length: 4.5,
            height: 1.9,
        },
        offset: [0.0; 3],
    };
    let shaped = |name: &str, blocks| {
        let shaped = ShapedHit {
            hit: damage.clone(),
            finder: finder_of(-1, 6.0, &[HOSTILE, HURTABLE], NONE),
            blocks,
        };
        let detail = EffectDetail::ShapedHit(Box::new(shaped));
        effect(&path(name), 0x2FE, 1.0, &[], detail)
    };
    let prefabs = vec![shaped("spears", Some(part)), shaped("plain", None)];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::combat::CRITICAL_HIT_CHANCE] = 1_000.0;
        seed
    });
    rig.join(2);
    let still = unhurt_standing_mob();
    let mob = rig.mob_at(still, 0.5, 3.5);
    let tufts = [[0, 32, 1], [1, 32, 2], [-1, 32, 3]];
    rig.blocks(&tufts, PLANT);
    rig.blocks(&[[0, 32, -2]], PLANT);
    rig.wall(&[[0, 32, 2]]);
    let struck = rig.outside(100, |instance, now| {
        instance.apply_effect((alice, alice, None), &path("spears"), Via::Applier, now)
    });
    let critical = (to(&struck, 1).into_iter()).filter_map(|event| match event {
        WorldEvent::MobHit {
            mob: hit, critical, ..
        } if *hit == mob => Some(*critical),
        _ => None,
    });
    assert_eq!(critical.collect::<Vec<bool>>(), [true]);
    // The blocks hit at the next tick to `session`: where, and what each was told, a hit or its
    // tool's damage when worn out.
    let worn = rig.tick(140);
    let blocky = |session| -> Vec<(BlockPos, u32)> {
        let told = to(&worn, session)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::BlockDamaged { pos, amount, .. } => Some((*pos, *amount)),
                WorldEvent::BlockWornOut { pos, tool } => Some((*pos, tool.damage)),
                _ => None,
            });
        told.collect()
    };
    let tufts = tufts.map(|[x, y, z]| BlockPos::new(x, y, z));
    let worn_out = tufts.iter().flat_map(|&tuft| [(tuft, 1), (tuft, 10)]);
    assert_eq!(blocky(1), worn_out.collect::<Vec<_>>());
    assert_eq!(blocky(2), tufts.map(|tuft| (tuft, 1)));
    let hurt = rig.outside(160, |instance, now| {
        instance.apply_effect((mob, mob, None), &path("plain"), Via::Applier, now)
    });
    let critical = (to(&hurt, 1).into_iter()).filter_map(|event| match event {
        WorldEvent::PlayerHurt {
            victim, critical, ..
        } if *victim == alice => Some(*critical),
        _ => None,
    });
    assert_eq!(critical.collect::<Vec<bool>>(), [false]);
}

// a player's own costs

/// A PvP-only cost lands in PvP alone, and a player's own cost never crits.
#[test]
fn a_pvp_only_cost_lands_in_pvp_alone_and_a_players_own_cost_never_crits() {
    let path = |name: &str| prefab_key(&format!("abilities/test/rv3_{name}"));
    let cost = |share: f32, pvp_only: bool| {
        let mut start = hit(0, "");
        (start.hit.health_share, start.hit.critical) = (share, 1.0);
        EffectDetail::Damage(Box::new(DamageOverTime {
            start,
            pvp_only,
            ..over_time()
        }))
    };
    let list = EffectDetail::Apply(ApplyEffects {
        effects: vec![path("a"), path("b")],
        ..ApplyEffects::default()
    });
    let prefabs = vec![
        effect(&path("costs"), 0x5C, 0.0, &[], list),
        effect(&path("a"), 0x138, 0.5, &[], cost(0.03, false)),
        effect(&path("b"), 0x138, 0.5, &[], cost(0.015, true)),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[MAX_HEALTH] = 10_000.0;
        seed.base_stats[crate::combat::CRITICAL_HIT_CHANCE] = 1_000.0;
        seed.base_stats[crate::combat::CRITICAL_HIT_DAMAGE] = 100.0;
        seed
    });
    rig.join(2);
    let still = unhurt_standing_mob();
    let mob = rig.mob_at(still, 0.5, 3.5);
    // The costs at `ms`: what was added to Alice, as session 2 is told, and her hurts.
    let costs = |rig: &mut Rig, ms| {
        let events = rig.outside(ms, |instance, now| {
            instance.apply_effect((alice, alice, None), &path("costs"), Via::Applier, now)
        });
        let added = to(&events, 2).into_iter().filter_map(|event| match event {
            WorldEvent::EffectAdded { holder, prefab, .. } if *holder == alice => {
                Some(prefab.clone())
            }
            _ => None,
        });
        let hurt = to(&events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::PlayerHurt {
                victim,
                amount,
                critical,
                ..
            } if *victim == alice => Some((*amount, *critical)),
            _ => None,
        });
        (added.collect::<Vec<_>>(), hurt.collect::<Vec<_>>())
    };
    assert_eq!(
        costs(&mut rig, 100),
        (vec![path("a")], vec![(300.0, false)])
    );
    for ms in (140..=1_500).step_by(40) {
        rig.tick(ms);
    }
    rig.outside(1_500, |instance, _| instance.set_pvp(true));
    // B lands in A's hit window, which takes and tells nothing.
    let both = vec![path("a"), path("b")];
    assert_eq!(costs(&mut rig, 1_540), (both, vec![(300.0, false)]));
    let struck = rig.outside(1_580, |instance, now| {
        instance.apply_effect((mob, alice, None), &path("a"), Via::Hit, now)
    });
    let critical = (to(&struck, 1).into_iter()).filter_map(|event| match event {
        WorldEvent::MobHit {
            mob: hit, critical, ..
        } if *hit == mob => Some(*critical),
        _ => None,
    });
    assert_eq!(critical.collect::<Vec<bool>>(), [true]);
}

// a player's re-apply by its base's rule

/// A player's re-apply adds a copy where its base's rule refuses a refresh.
#[test]
fn a_players_re_apply_adds_a_copy_where_its_bases_rule_refuses_a_refresh() {
    use libretrv_content::tables::{Refreshes, ShapedHit};
    let path = |name: &str| prefab_key(&format!("abilities/test/rv4_{name}"));
    let capped = |most| Refreshes {
        refreshable: true,
        most,
        own_caster: false,
    };
    let applies = |name: &str| Applies {
        effect: path(name),
        by_holder: true,
        ..Applies::default()
    };
    let dot = |start, tick, growth| {
        EffectDetail::Damage(Box::new(DamageOverTime {
            start: hit(start, ""),
            tick: hit(tick, ""),
            growth,
            ..over_time()
        }))
    };
    let timer = EffectDetail::Periodic(Periodic {
        applies: applies("x"),
        period: 0.333,
        always: true,
        at_once: true,
    });
    let shaped = EffectDetail::ShapedHit(Box::new(ShapedHit {
        hit: hit(10, ""),
        finder: finder_of(-1, 4.0, &[HOSTILE, HURTABLE], NONE),
        blocks: None,
    }));
    let pulse = EffectDetail::Pulse(Pulse {
        applies: applies("d"),
        period: 0.5,
        ..still_pulse()
    });
    let delayed = EffectDetail::Apply(ApplyEffects {
        effects: vec![path("e")],
        held: true,
        delay: 1.0,
        ..ApplyEffects::default()
    });
    let late = EffectDetail::Apply(ApplyEffects {
        effects: vec![path("e")],
        held: true,
        delay: 0.1,
        ..ApplyEffects::default()
    });
    let stats = || {
        EffectDetail::Stats(StatEffect {
            modifiers: Vec::new(),
            holder_is_source: false,
        })
    };
    let mut unique = effect(&path("unique"), 0x110, 5.0, &[], stats());
    unique.refreshes = capped(1);
    unique.effect.as_mut().expect("an effect").base.unique = true;
    let prefabs = vec![
        effect(&path("timer"), 0x13C, 1.0, &[], timer),
        effect(&path("x"), 0x2FE, 1.0, &[], shaped),
        Prefab {
            finder: Some(Box::new(finder_of(-1, 4.0, &[HOSTILE, HURTABLE], NONE))),
            ..effect(&path("pulse"), 0x108, 1.9, &[], pulse)
        },
        effect(&path("d"), 0x5C, 1.5, &[], delayed),
        effect(&path("e"), 0x138, 0.01, &[], dot(20, 0, 0.0)),
        Prefab {
            refreshes: capped(3),
            ..effect(&path("g"), 0x138, 5.0, &[], dot(0, 66, 0.5))
        },
        effect(&path("plain"), 0x110, 5.0, &[], stats()),
        unique,
        effect(&path("l"), 0x5C, f32::MIN, &[], late),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    rig.join(2);
    let still = unhurt_standing_mob();
    let mob = rig.mob_at(still, 0.5, 2.5);
    rig.place(1, 0.5, 0.5);
    let put = |rig: &mut Rig, ms, (holder, name): (EntityId, &str)| {
        rig.outside(ms, |instance, now| {
            instance.apply_effect((holder, alice, None), &path(name), Via::Applier, now)
        })
    };
    let mut told = put(&mut rig, 0, (alice, "timer"));
    told.extend(put(&mut rig, 0, (alice, "pulse")));
    told.extend(put(&mut rig, 0, (mob, "g")));
    let mut seen = vec![(0, told)];
    for ms in (20..=4_000).step_by(20) {
        let mut told = rig.tick(ms);
        if ms % 500 == 0 && ms <= 2_000 {
            told.extend(put(&mut rig, ms, (mob, "g")));
        }
        seen.push((ms, told));
    }
    // When the mob took a hit of `amount`, which tells each kind of hit apart.
    let hits = |amount: f64| -> Vec<u64> {
        let hits = seen.iter().flat_map(|(ms, told)| {
            let of = to(told, 1).into_iter().filter(move |event| {
                matches!(event, WorldEvent::MobHit { mob: hit, amount: a, .. }
                    if *hit == mob && *a == amount)
            });
            of.map(move |_| *ms)
        });
        hits.collect()
    };
    let x = hits(10.0);
    assert!(
        (3..=4).contains(&x.len()) && x.iter().all(|ms| *ms <= 1_000),
        "{x:?}"
    );
    // The copies of X she holds, as session 2 is told, at their most.
    let (mut held, mut most) = (BTreeSet::new(), 0);
    for event in seen.iter().flat_map(|(_, told)| to(told, 2)) {
        match event {
            WorldEvent::EffectAdded {
                holder,
                effect,
                prefab,
                ..
            } if *holder == alice && *prefab == path("x") => {
                held.insert(*effect);
            }
            WorldEvent::EffectRemoved { effect, .. } => {
                held.remove(effect);
            }
            _ => {}
        }
        most = most.max(held.len());
    }
    assert!((2..=4).contains(&most), "{most}");
    let e = hits(20.0);
    let near = |ms: u64, at: u64| ms.abs_diff(at) <= 80;
    assert!(
        e.len() == 4
            && e.iter()
                .zip([1_000, 1_500, 2_000, 2_500])
                .all(|(ms, at)| near(*ms, at)),
        "{e:?}"
    );
    let g_adds = (seen.iter().flat_map(|(_, told)| to(told, 2))).filter(|event| {
        matches!(event, WorldEvent::EffectAdded { holder, prefab, .. }
            if *holder == mob && *prefab == path("g"))
    });
    assert_eq!(g_adds.count(), 2);
    let (first, second) = (hits(165.0), hits(66.0));
    assert!(first.iter().any(|ms| *ms > 2_000) && second.iter().any(|ms| *ms > 2_000));
    assert!(hits(198.0).is_empty());
    // A plain 0x110 again adds a second copy; a unique one is refused.
    for name in ["plain", "unique"] {
        let added = put(&mut rig, 4_040, (alice, name));
        assert_eq!(to(&added, 2).len(), 1, "{added:?}");
        let again = put(&mut rig, 4_080, (alice, name));
        let added = to(&again, 2).into_iter().map(
            |event| matches!(event, WorldEvent::EffectAdded { holder, .. } if *holder == alice),
        );
        let want: &[bool] = if name == "plain" { &[true] } else { &[] };
        assert_eq!(added.collect::<Vec<_>>(), want, "{again:?}");
    }
    // L is told to no one, so its copies are counted in the store.
    let copies = |rig: &Rig| {
        let held = rig.view().effects().on(mob);
        held.filter(|held| held.prefab == path("l")).count()
    };
    put(&mut rig, 4_100, (mob, "l"));
    for ms in (4_120..=4_300).step_by(20) {
        rig.tick(ms);
    }
    put(&mut rig, 4_300, (mob, "l"));
    let after_fire = copies(&rig);
    put(&mut rig, 4_320, (mob, "l"));
    assert_eq!((after_fire, copies(&rig)), (1, 2));
}

/// A player's re-apply refreshes the first held copy its base lets, from any caster, else adds one.
#[test]
fn a_players_re_apply_refreshes_the_first_copy_its_base_lets_from_any_caster() {
    use libretrv_content::tables::{Leech, Refreshes};
    let path = |name: &str| prefab_key(&format!("abilities/test/g4_{name}"));
    let rule = |most, own_caster| Refreshes {
        refreshable: true,
        most,
        own_caster,
    };
    let stats = || {
        EffectDetail::Stats(StatEffect {
            modifiers: Vec::new(),
            holder_is_source: false,
        })
    };
    let dot = |start| {
        EffectDetail::Damage(Box::new(DamageOverTime {
            start: hit(start, ""),
            ..over_time()
        }))
    };
    let ruled = |rule, prefab| Prefab {
        refreshes: rule,
        ..prefab
    };
    let mut s = Prefab {
        path: path("s"),
        refreshes: rule(0, false),
        ..shield()
    };
    if let Some(EffectDetail::Shield { shield, .. }) = s.effect.as_mut().map(|e| &mut e.detail) {
        (
            shield.uses,
            shield.consumed,
            shield.clamp_min,
            shield.clamp_max,
        ) = (3, false, 1.0, 1.0);
    }
    let leech = EffectDetail::Leech(Leech {
        health: 0.5,
        energy: 0.0,
        once: true,
        cooldown: 0.0,
    });
    let catch = EffectDetail::Intercept(Intercept {
        mode: 1,
        removes: false,
        own_caster: true,
        entries: vec![InterceptEntry {
            into: String::new(),
            intercepts: vec![path("none")],
        }],
        cast: true,
        sourced: false,
    });
    let list = EffectDetail::Apply(ApplyEffects {
        effects: vec![path("c")],
        held: true,
        ends_children: true,
        ..ApplyEffects::default()
    });
    let pulse = |name: &str, period, shape| {
        EffectDetail::Pulse(Pulse {
            applies: Applies {
                effect: path(name),
                by_holder: true,
                ..Applies::default()
            },
            period,
            shape,
            ..still_pulse()
        })
    };
    let mut unique = effect(&path("u"), 0x110, 3.0, &[], stats());
    unique.effect.as_mut().expect("an effect").base.unique = true;
    let sphere = Some(MeleeShape::Sphere { radius: 4.0 });
    let prefabs = vec![
        Prefab {
            finder: Some(Box::new(finder_of(-1, 5.0, &[HOSTILE, HURTABLE], NONE))),
            ..effect(&path("p"), 0x108, 0.1, &[], pulse("b", 100.0, None))
        },
        effect(&path("b"), 0x110, f32::MIN, &[], stats()),
        unique,
        effect(&path("fire"), 0x108, 0.5, &[], pulse("k", 0.1, sphere)),
        effect(&path("k"), 0x110, 1.0, &[], stats()),
        effect(&path("x"), 0x110, 3.0, &[], stats()),
        effect(&path("y"), 0x138, 0.1, &[], dot(7)),
        ruled(rule(0, false), effect(&path("r"), 0x110, 3.0, &[], stats())),
        ruled(
            rule(0, true),
            effect(&path("r18"), 0x110, 3.0, &[], stats()),
        ),
        s,
        effect(&path("h"), 0x138, 0.01, &[], dot(10)),
        ruled(
            rule(1, false),
            effect(&path("leech"), 0x232, 5.0, &[], leech),
        ),
        ruled(
            rule(1, false),
            effect(&path("catch"), 0x1B4, 5.0, &[], catch),
        ),
        effect(&path("l"), 0x5C, 1.5, &[], list),
        effect(&path("c"), 0x110, f32::MIN, &[], stats()),
        effect(&path("z"), 0x110, f32::MIN, &[], stats()),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::MAX_HEALTH] = 1e6;
        seed
    });
    let bob = rig.join(2);
    let still = unhurt_standing_mob();
    let mob = rig.mob_at(still, 0.5, 2.5);
    rig.place(1, 0.5, 0.5);
    let puts = |rig: &mut Rig, ms, puts: &[(EntityId, EntityId, &str)]| {
        rig.outside(ms, |instance, now| {
            let put = |&(holder, caster, name): &(_, _, &str)| {
                instance.apply_effect((holder, caster, None), &path(name), Via::Applier, now)
            };
            puts.iter().flat_map(put).collect::<Vec<_>>()
        })
    };
    let (her, his) = (|name| (mob, alice, name), |name| (mob, bob, name));
    let all = ["x", "y", "y", "r", "r18", "leech", "catch", "l", "z", "u"].map(her);
    let mut seen = puts(&mut rig, 0, &all);
    let own = ["s", "p", "fire"].map(|name| (alice, alice, name));
    seen.extend(puts(&mut rig, 0, &own));
    for ms in (20..=1_800).step_by(20) {
        seen.extend(rig.tick(ms));
        let at: Vec<_> = match ms {
            // A player takes no hit 300 ms after one (`combat.hit_window_ms`).
            40 | 380 | 720 | 1_060 | 1_400 | 1_740 => vec![(alice, mob, "h")],
            500 => vec![
                her("x"),
                his("r"),
                his("r18"),
                her("leech"),
                her("catch"),
                her("l"),
                her("u"),
                (alice, alice, "p"),
            ],
            520 => vec![her("z")],
            700 => vec![(alice, alice, "s")],
            760 => vec![her("leech"), her("catch"), his("catch")],
            _ => Vec::new(),
        };
        seen.extend(puts(&mut rig, ms, &at));
    }
    let told = to(&seen, 2);
    let adds = |name: &str| -> Vec<(EntityId, EntityId)> {
        let of = told.iter().filter_map(|event| match event {
            WorldEvent::EffectAdded {
                effect,
                prefab,
                caster,
                ..
            } if *prefab == path(name) => Some((*effect, *caster)),
            _ => None,
        });
        of.collect()
    };
    let counts = ["x", "r18", "leech", "c", "z", "b", "u", "k"].map(|name| adds(name).len());
    assert_eq!(counts, [2, 2, 1, 2, 1, 1, 1, 1]);
    let hits = told.iter().filter(|event| {
        matches!(event, WorldEvent::MobHit { mob: m, amount, .. } if *m == mob && *amount == 7.0)
    });
    assert_eq!(hits.count(), 2);
    let [(r, by)] = adds("r")[..] else {
        panic!("{:?}", adds("r"));
    };
    let refreshed = told.iter().filter(
        |event| matches!(event, WorldEvent::EffectRefreshed { effect, .. } if *effect == r),
    );
    assert_eq!((by, refreshed.count()), (alice, 1));
    let shielded = to(&seen, 1).into_iter().filter_map(|event| match event {
        WorldEvent::PlayerHurt { victim, amount, .. } if *victim == alice => Some(*amount <= 1.0),
        _ => None,
    });
    let shielded = shielded.collect::<Vec<_>>();
    assert_eq!(shielded, [true, true, true, true, true, false]);
    let c_gone = told.iter().filter(|event| {
        matches!(event, WorldEvent::EffectRemoved { effect, .. }
            if adds("c").iter().any(|(c, _)| c == effect))
    });
    assert_eq!(c_gone.count(), 1);
    // An intercept is told to no one, so its copies are counted in the store.
    let held = rig.view().effects().on(mob);
    assert_eq!(held.filter(|held| held.prefab == path("catch")).count(), 2);
}

// the cooldown watcher and the death-save block

/// A prefab path of the Revenant's made-up rig.
fn rv5(name: &str) -> String {
    prefab_key(&format!("abilities/test/rv5_{name}"))
}

/// A rig of Alice's death save T, its cooldown watcher W and the block B (`pvp_only`), a still mob
/// 6 off and a watcher; PvP is `pvp`.
fn watched_rig(pvp_only: bool, pvp: bool) -> (Rig, EntityId, EntityId) {
    let (mut charm, on_save) = worn_trigger(&rv5("t"), &rv5("o"), |heard| {
        (heard.on_saved, heard.cooldown) = (true, 20.0);
    });
    if let UseKind::ItemEffects(worn) = &mut charm.kind {
        worn.effects.push(rv5("w"));
    }
    let list = |effects: Vec<String>, held| {
        EffectDetail::Apply(ApplyEffects {
            effects,
            held,
            ends_children: true,
            ..ApplyEffects::default()
        })
    };
    let cure = EffectDetail::Heal {
        heal: HealingParameters {
            health_share: 0.5,
            ..HealingParameters::default()
        },
        resets_save: false,
    };
    let watch = EffectDetail::CooldownWatch {
        applies: Applies {
            effect: rv5("h"),
            by_holder: true,
            ..Applies::default()
        },
        key: rv5("o"),
    };
    let mut none = hit(0, "");
    none.hit.damage_type = NEVER_APPLIED;
    let lethal = EffectDetail::Damage(Box::new(DamageOverTime {
        start: hit(1_000_000, ""),
        end: none.clone(),
        tick: none,
        ..over_time()
    }));
    let (payload, marks) = (vec![rv5("cure")], vec![rv5("k"), rv5("b")]);
    let block = EffectDetail::SaveBlock { pvp_only };
    let prefabs = vec![
        on_save,
        effect(&rv5("o"), 0x5C, f32::MIN, &[], list(payload, false)),
        effect(&rv5("cure"), 0x1D6, f32::MIN, &[], cure),
        effect(&rv5("w"), 0x2B0, -1.0, &[], watch),
        effect(&rv5("h"), 0x5C, -1.0, &[], list(marks, true)),
        bare(&rv5("k"), 30.0),
        effect(&rv5("b"), 0x2C4, -1.0, &[], block),
        effect(&rv5("l"), 0x138, 0.01, &[], lethal),
    ];
    let mut rig = Rig::new(vec![charm], prefabs);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    rig.join(2);
    if pvp {
        rig.pvp();
    }
    let mob = rig.mob_at(standing_mob(), 0.5, 6.5);
    rig.place(1, 0.5, 0.5);
    let now = rig.at(0);
    rig.registry
        .wear(SessionId(1), vec![(1, prefab_key(CHARM))], Vec::new(), now);
    (rig, alice, mob)
}

/// The mob's lethal hit on Alice at `ms` (a 0x138's start hit), and three ticks: what they tell,
/// whether she was saved, and her health's share of her most after.
fn rv5_blow(
    rig: &mut Rig,
    (alice, mob): (EntityId, EntityId),
    ms: u64,
) -> (Vec<Outgoing>, bool, f64) {
    let mut told = rig.outside(ms, |instance, now| {
        instance.apply_effect((alice, mob, None), &rv5("l"), Via::Applier, now)
    });
    for tick in 1..=3 {
        told.extend(rig.tick(ms + 40 * tick));
    }
    let saved = to(&told, 1).into_iter().any(|event| {
        matches!(event, WorldEvent::PlayerHurt { victim, saved: Some(_), .. } if *victim == alice)
    });
    let health = rig.registry.player_health(SessionId(1)).unwrap();
    (told, saved, health.now / health.max)
}

/// The adds to `alice` of `marks` among `told`, as player 2 is told: their ids and prefabs.
fn added_of(told: &[Outgoing], alice: EntityId, marks: &[String]) -> (Vec<EntityId>, Vec<String>) {
    let adds = to(told, 2).into_iter().filter_map(|event| match event {
        WorldEvent::EffectAdded {
            holder,
            effect,
            prefab,
            ..
        } if *holder == alice && marks.contains(prefab) => Some((*effect, prefab.clone())),
        _ => None,
    });
    adds.collect()
}

/// A cooldown watcher holds a death save's block from its cooldown's start to its completion.
#[test]
fn a_cooldown_watcher_holds_a_death_save_block_from_its_cooldowns_start_to_its_completion() {
    let marks = [rv5("k"), rv5("b")];
    let (mut rig, alice, mob) = watched_rig(false, false);
    let (told, saved, share) = rv5_blow(&mut rig, (alice, mob), 100);
    let cooled = to(&told, 1).into_iter().any(|event| {
        matches!(event, WorldEvent::CooldownStarted { player, started }
            if *player == alice && started.path == rv5("o"))
    });
    assert!(saved && cooled && (0.45..=0.55).contains(&share), "{share}");
    assert_eq!(added_of(&told, alice, &marks).1, marks);
    let (_, saved, share) = rv5_blow(&mut rig, (alice, mob), 1_100);
    assert!(!saved && share == 0.0, "{share}");
    // A fresh Alice: the completion, about 20.2 s on, ends both, told.
    let (mut rig, alice, mob) = watched_rig(false, false);
    let (told, ..) = rv5_blow(&mut rig, (alice, mob), 100);
    let (held, _) = added_of(&told, alice, &marks);
    let mut ends = Vec::new();
    for ms in (240..=20_400).step_by(40) {
        for event in to(&rig.tick(ms), 2) {
            if let WorldEvent::EffectRemoved { effect, .. } = event
                && held.contains(effect)
            {
                ends.push(ms);
            }
        }
    }
    assert!(
        ends.len() == 2 && ends.iter().all(|ms| (20_000..=20_400).contains(ms)),
        "{ends:?}"
    );
    let (_, saved, share) = rv5_blow(&mut rig, (alice, mob), 20_500);
    assert!(saved && share > 0.0);
    // B of f2: removed at once outside PvP, held in it.
    for pvp in [false, true] {
        let (mut rig, alice, mob) = watched_rig(true, pvp);
        let (told, ..) = rv5_blow(&mut rig, (alice, mob), 100);
        assert_eq!(
            added_of(&told, alice, &marks).1,
            marks[..1 + usize::from(pvp)]
        );
        let (_, saved, share) = rv5_blow(&mut rig, (alice, mob), 1_100);
        assert!(saved == !pvp && (share > 0.0) == !pvp, "{pvp} {share}");
    }
}

/// The install's Vengeful Spirits brings its wraith, heal and buff at a death save in PvP.
#[test]
fn the_installs_vengeful_spirits_brings_its_wraith_heal_and_buff_at_a_death_save() {
    let Some(real) = installed() else {
        return;
    };
    let spirit = |name: &str| format!("abilities/spirittank/{name}");
    let revenant = real.classes.by_key("spirittank").expect("held").id;
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    rig.join(2);
    rig.pvp();
    (rig.registry)
        .switch_class(&mut rig.store, SessionId(1), revenant)
        .unwrap();
    let worn = vec![(15, spirit("passive_spiritcharge"))];
    rig.registry
        .switch_wear(SessionId(1), worn, Vec::new(), rig.at(0));
    let (mut events, _) = lethal_blow(&mut rig, 2, alice, 100);
    events.extend(ticks(&mut rig, 180, 400));
    let wraith = to(&events, 2).into_iter().any(|event| {
        matches!(event, WorldEvent::MinionSpawned(view)
            if view.owner == alice && view.prefab == spirit("passive_minion"))
    });
    let health = rig.registry.player_health(SessionId(1)).unwrap();
    let share = health.now / health.max;
    let (buff, _) = added_of(
        &events,
        alice,
        &[spirit("passive_effect_show_cooldown_effect")],
    );
    let added = buff.first().copied();
    assert!(
        wraith && (0.45..=0.55).contains(&share) && added.is_some(),
        "{share}"
    );
    let gone = to(&ticks(&mut rig, 440, 76_000), 2).into_iter().any(
        |event| matches!(event, WorldEvent::EffectRemoved { effect, .. } if Some(*effect) == added),
    );
    assert!(gone);
}

/// A player's `Bone` spawn stands at its class skeleton's rest pose.
#[test]
fn a_players_bone_spawn_stands_at_its_class_skeletons_rest_pose() {
    let place = SpawnPrefabs {
        place: libretrv_content::tables::BONE.into(),
        bone: Some("VFX_head".into()),
        launch: Some(libretrv_content::tables::BoneLaunch {
            velocity: [0.0, 0.0, 10.0],
            factor: [1.0, 1.0],
            yaw: [0.0, 0.0],
            level: false,
        }),
        prefabs: vec![prefab_key(BULLET)],
        flags: [true, true, true, false, false, false],
        ..SpawnPrefabs::default()
    };
    let head = "abilities/test/rv6_head";
    let prefabs = vec![
        effect(head, 0x11A, -1.0, &[], EffectDetail::Spawn(place)),
        bullet_with(None),
    ];
    let scale = Data::builtin().player_scale();
    let rest = SwingSample {
        time: 0.0,
        position: [0.0, 1.7 / scale, 0.2 / scale],
        orientation: [0.0, 0.0, 0.0, 1.0],
    };
    let keys = libretrv_content::tables::CreatureKeys::default();
    let keys = keys.with_rest("class/knight", "VFX_head", rest);
    let mut rig = Rig::with_content(Vec::new(), prefabs, |content| WorldContent {
        keys,
        ..content
    });
    let alice = rig.join(1);
    let (feet, east) = (
        Position::new(10.0, GROUND, 10.0),
        Rotation::new(std::f32::consts::FRAC_PI_2, 0.0),
    );
    rig.registry
        .move_player(SessionId(1), feet, east, [0.0; 3])
        .unwrap();
    let told = rig.outside(0, |instance, now| {
        instance.apply_effect((alice, alice, None), head, Via::Applier, now)
    });
    let [view] = born(&told)[..] else {
        panic!("{told:?}");
    };
    let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 0.01);
    assert!(near(view.position, [10.2, GROUND + 1.7, 10.0]), "{view:?}");
    assert!(
        near(view.velocity.expect("flies"), [10.0, 0.0, 0.0]),
        "{view:?}"
    );
}

// the urn's pick

const URN_BLAST: &str = "abilities/test/urn_blast";
const URN_PICK: &str = "abilities/test/urn_pick";
const POT: &str = "abilities/test/pot";
const POT_BLAST: &str = "abilities/test/pot_blast";

/// A 0x226 at `path` of `entries`.
fn picks(path: &str, entries: &[(&str, f32)]) -> Prefab {
    let random = RandomEffect {
        entries: entries.iter().map(|(p, w)| (prefab_key(p), *w)).collect(),
        as_hit: true,
        field_2: true,
        unique: false,
    };
    effect(path, 0x226, f32::MIN, &[], EffectDetail::Random(random))
}

/// An explosion at `path` whose birth applies `effect`.
fn blast_applying(path: &str, effect: &str) -> Prefab {
    Prefab {
        components: vec![0x2E, 0xB2, 0x140],
        at_spawn: Some(AtSpawn {
            inline: vec![InlineEffect {
                class: "spawneffectseffect".to_owned(),
                effects: vec![prefab_key(effect)],
                prefab: None,
            }],
            effects: Vec::new(),
        }),
        ..blast(path, 1.0, 100)
    }
}

/// A projectile at `path` of no hit, under `gravity`, that spawns `impact` where it stops.
fn pot(path: &str, gravity: f32, impact: &str) -> Prefab {
    let mut hit = hit(0, "");
    hit.hit.damage_type = NEVER_APPLIED;
    Prefab {
        spawner: Some(Box::new(Spawner {
            prefab: prefab_key(impact),
            ..Spawner::default()
        })),
        ..projectile(path, 0x40F, None, hit, gravity)
    }
}

/// A 0x11A at `path` of the `Ring` 0.5 out, 15 up and 2 out, of `count` × `spawns`.
fn pot_ring(path: &str, count: usize, spawns: &str) -> Prefab {
    let ring = SpawnPrefabs {
        place: "Ring".to_owned(),
        ring: Some(Ring {
            radius: 0.5,
            velocity: [0.0, 15.0, 2.0],
            offset: [0.0; 3],
        }),
        prefabs: vec![prefab_key(spawns); count],
        flags: [true, true, true, false, false, false],
        ..SpawnPrefabs::default()
    };
    effect(path, 0x11A, f32::MIN, &[], EffectDetail::Spawn(ring))
}

/// A rig of `prefabs` with its player 1 at the spawn and a mob 3 blocks off; the player's id and
/// the mob's.
fn urn_rig(prefabs: Vec<Prefab>) -> (Rig, EntityId, EntityId) {
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob_at(standing_mob(), 3.5, 0.5);
    (rig, alice, mob)
}

/// [`URN_BLAST`] of `alice` at the spawn at `ms`, its dice landing at `roll`.
fn urn_burst(rig: &mut Rig, alice: EntityId, roll: f32, ms: u64) -> Vec<Outgoing> {
    rig.instance().sim.dice = Dice::landing_at(roll);
    rig.spawn(EntitySpawn::new(URN_BLAST, [0.5, GROUND, 0.5], alice), ms)
}

/// How many of `events` tell session 1 of a birth of `prefab`.
fn births(events: &[Outgoing], prefab: &str) -> usize {
    let key = prefab_key(prefab);
    born(events)
        .iter()
        .filter(|view| view.prefab == key)
        .count()
}

/// A 0x226 applies one entry, by weight on the dice over its positive ones, in its explosion's
/// frame; one that CanApply refuses brings nothing, with no second draw.
#[test]
fn a_pick_applies_one_entry_by_weight_and_a_refused_one_brings_nothing() {
    let names = [
        "abilities/test/e0",
        "abilities/test/e1",
        "abilities/test/e2",
    ];
    let marks = [
        "abilities/test/m0",
        "abilities/test/m1",
        "abilities/test/m2",
    ];
    let entries = [
        (names[0], 1.5),
        (names[1], 0.0),
        (names[2], 2.0),
        (MARK, 1.0),
    ];
    let mut prefabs = vec![
        blast_applying(URN_BLAST, URN_PICK),
        picks(URN_PICK, &entries),
        Prefab {
            requirements: Some(Requirements {
                conditions: vec![
                    Condition::Tags(vec!["overstuffedringmod".into()]),
                    Condition::WorldType {
                        only: Vec::new(),
                        never: vec![16, 14],
                    },
                ],
                of_controller: true,
            }),
            ..spawner(MARK, marks[1], &[])
        },
    ];
    for (name, mark) in names.iter().zip(marks) {
        prefabs.push(spawner(name, mark, &[]));
        prefabs.push(blast(mark, 1.0, 100));
    }
    let (mut rig, alice, _) = urn_rig(prefabs);
    // Over 4.5 in all: the first to 1.5, none for the second, the third to 3.5, the gated last.
    let rolls = [(0.2, 1, 0), (0.34, 0, 1), (0.7, 0, 1), (0.9, 0, 0)];
    for (at, (roll, first, third)) in rolls.into_iter().enumerate() {
        let ms = 10 + 80 * at as u64;
        let told = urn_burst(&mut rig, alice, roll, ms);
        let picked = (
            births(&told, marks[0]),
            births(&told, marks[1]),
            births(&told, marks[2]),
        );
        assert_eq!(picked, (first, 0, third), "{roll}: {told:?}");
        rig.tick(ms + 40);
    }
}

/// A mob's own 0x226 with a told shape (a 0x2C) is held and told, in f1, until the next tick,
/// its pick applied all the same (OBSERVED delves conn 10: `viking_dino_delve_chancetoapply`,
/// added in its mob's activation and removed in the next frame, 39-41 ms on); a player's is not
/// told.
#[test]
fn a_mobs_shown_pick_is_told_until_the_next_tick() {
    let mut pick = picks(URN_PICK, &[(POT_BLAST, 1.0)]);
    pick.components.push(0x2C);
    let (mut rig, alice, mob) = urn_rig(vec![pick, blast(POT_BLAST, 1.0, 100)]);
    rig.tick(40);
    let key = prefab_key(URN_PICK);
    let applied = rig.outside(40, |instance, now| {
        let mob_own = instance.apply_effect((mob, mob, None), URN_PICK, Via::Applier, now);
        let player = instance.apply_effect((alice, alice, None), URN_PICK, Via::Applier, now);
        (mob_own, player)
    });
    let added = |events: &[Outgoing]| -> Vec<(EntityId, EntityId, EffectMap)> {
        (to(events, 1).into_iter())
            .filter_map(|event| match event {
                WorldEvent::EffectAdded {
                    holder,
                    effect,
                    prefab,
                    map,
                    ..
                } if *prefab == key => Some((*holder, *effect, *map)),
                _ => None,
            })
            .collect()
    };
    let [(holder, effect, map)] = added(&applied.0)[..] else {
        panic!("{:?}", applied.0);
    };
    assert_eq!((holder, map), (mob, EffectMap::F1));
    assert!(added(&applied.1).is_empty());
    let removed = |events: &[Outgoing]| {
        to(events, 1).into_iter().any(
            |event| matches!(event, WorldEvent::EffectRemoved { effect: gone, .. } if *gone == effect),
        )
    };
    assert!(removed(&rig.tick(80)));
}

/// A forced pick brings its chickens, its ring of bombs or its big pot.
#[test]
fn a_forced_pick_brings_its_chickens_its_ring_of_bombs_or_its_big_pot() {
    const CHICKENS: &str = "abilities/test/chickens";
    const BOMBS: &str = "abilities/test/bombs";
    const BIG: &str = "abilities/test/big";
    const BOMB: &str = "abilities/test/bomb";
    const BOMB_BLAST: &str = "abilities/test/bomb_blast";
    const BODY: &str = "abilities/test/pot_body";
    const FUSE: &str = "abilities/test/pot_fuse";
    let drop = SpawnPrefabs {
        place: "basic".to_owned(),
        offset: [0.0, 8.0, 0.0],
        prefabs: vec![prefab_key(POT)],
        flags: [true, true, true, false, false, false],
        ..SpawnPrefabs::default()
    };
    let (mut rig, alice, mob) = urn_rig(vec![
        blast_applying(URN_BLAST, URN_PICK),
        picks(URN_PICK, &[(CHICKENS, 1.0), (BOMBS, 1.0), (BIG, 1.0)]),
        pot_ring(CHICKENS, 3, THROWN),
        Prefab {
            path: prefab_key(THROWN),
            gravity: Some(-10.0),
            lifetime: Some(12.0),
            ..chicken()
        },
        pot_ring(BOMBS, 7, BOMB),
        pot(BOMB, -30.0, BOMB_BLAST),
        blast(BOMB_BLAST, 2.0, 100),
        effect(BIG, 0x11A, f32::MIN, &[], EffectDetail::Spawn(drop)),
        pot(POT, -3.2, BODY),
        Prefab {
            path: prefab_key(BODY),
            components: vec![0x2E, 0x0A, 0x0E, 0x142, 0x140],
            lifetime: Some(1.0),
            at_spawn: Some(AtSpawn {
                effects: vec![prefab_key(FUSE)],
                ..AtSpawn::default()
            }),
            ..Prefab::default()
        },
        spawner(FUSE, POT_BLAST, &[]),
        blast(POT_BLAST, 6.6, 100),
    ]);
    let told = urn_burst(&mut rig, alice, 0.1, 10);
    assert_eq!((sown(&told).len(), births(&told, BOMB)), (3, 0), "{told:?}");

    // Seven bombs, with no mask of their spawn's; each comes down 1 s on, gone a tick after its blast.
    let told = urn_burst(&mut rig, alice, 0.5, 50);
    assert_eq!(births(&told, BOMB), 7, "{told:?}");
    let bombs = born(&told);
    let bomb = bombs
        .iter()
        .find(|view| view.prefab == prefab_key(BOMB))
        .unwrap();
    assert!(bomb.flies && bomb.mask.is_none() && near(bomb.velocity.unwrap()[1], 15.0));
    let told = ticks(&mut rig, 90, 1250);
    assert_eq!(births(&told, BOMB_BLAST), 7, "{told:?}");
    assert!(mobs_hit(&told).contains(&mob), "{told:?}");

    // The big pot stands 8 above with no velocity and falls 2.24 s; its body and blast come
    // together, and the body goes 1 s on.
    let told = urn_burst(&mut rig, alice, 0.9, 1300);
    let drops = born(&told);
    let drop = drops
        .iter()
        .find(|view| view.prefab == prefab_key(POT))
        .unwrap();
    assert!(
        near(drop.position[1], GROUND + 8.0) && drop.velocity.is_none(),
        "{drop:?}"
    );
    assert_eq!(births(&ticks(&mut rig, 1340, 3300), BODY), 0);
    let told = ticks(&mut rig, 3340, 3700);
    assert_eq!(
        (births(&told, BODY), births(&told, POT_BLAST)),
        (1, 1),
        "{told:?}"
    );
    assert!(mobs_hit(&told).contains(&mob), "{told:?}");
    let body = born(&told)
        .iter()
        .find(|view| view.prefab == prefab_key(BODY))
        .unwrap()
        .entity;
    let left = ticks(&mut rig, 3740, 4900);
    assert!(gone(&left).iter().any(|(id, _)| *id == body), "{left:?}");
}

/// A multi pot throws seven pots, each with its own explosion and its own second pick, seven in all;
/// a second pick of another multi pot throws seven more.
#[test]
fn a_multi_pot_throws_seven_each_with_its_own_pick_and_a_second_multi_pot_throws_on() {
    const MULTI: &str = "abilities/test/multi";
    const AGAIN: &str = "abilities/test/again";
    const SECOND: &str = "abilities/test/second_pick";
    const MARK: &str = "abilities/test/second_mark";
    const LAST: &str = "abilities/test/last_pot";
    let run = |entry: &str| {
        let (mut rig, alice, _) = urn_rig(vec![
            blast_applying(URN_BLAST, URN_PICK),
            picks(URN_PICK, &[(MULTI, 1.0)]),
            pot_ring(MULTI, 7, POT),
            pot(POT, -30.0, POT_BLAST),
            blast_applying(POT_BLAST, SECOND),
            picks(SECOND, &[(entry, 1.0)]),
            spawner(SHARD, MARK, &[]),
            blast(MARK, 1.0, 100),
            pot_ring(AGAIN, 7, LAST),
            pot(LAST, -30.0, MARK),
        ]);
        let told = urn_burst(&mut rig, alice, 0.5, 10);
        assert_eq!(births(&told, POT), 7, "{told:?}");
        ticks(&mut rig, 50, 1250)
    };
    let told = run(SHARD);
    assert_eq!(
        (births(&told, POT_BLAST), births(&told, MARK)),
        (7, 7),
        "{told:?}"
    );
    let told = run(AGAIN);
    assert_eq!(
        (births(&told, POT_BLAST), births(&told, LAST)),
        (7, 49),
        "{told:?}"
    );
}

// a walking minion's follow and a ring's start

/// A walking minion follows its owner at her pace, and a ring starts at her heading.
#[test]
fn a_walking_minion_follows_its_owner_at_her_pace_and_a_ring_starts_at_her_heading() {
    use crate::mobs::sheet::MATCH_LABEL;
    use crate::stats::op::SET;
    let creature = Prefab {
        behaviour: Some(Behaviour {
            class: "minionMelee".into(),
            reach: 2.0,
            give_up: 1.0,
            follow: 2.5,
            ..Behaviour::DEFAULT
        }),
        sequences: Vec::new(),
        ..chicken()
    };
    let ring = still_ring(1.0);
    let (mut rig, alice) = wearing_ring((ring, 3), (creature, 60.0), (&[], Vec::new()));
    rig.join(2);
    let east = Rotation::new(std::f32::consts::FRAC_PI_2, 0.0);
    let run = |rig: &mut Rig, x: f32, velocity: [f32; 3]| {
        let at = Position::new(x, GROUND, 0.5);
        rig.registry
            .move_player(SessionId(1), at, east, velocity)
            .unwrap();
    };
    run(&mut rig, 0.5, [0.0; 3]);
    let told = ring_key(&mut rig, alice, 10);
    let views = sown(&told);
    let at: Vec<[f32; 2]> = (views.iter())
        .map(|view| [view.position[0], view.position[2]])
        .collect();
    let apart = |[ax, az]: [f32; 2], [bx, bz]: [f32; 2]| (ax - bx).hypot(az - bz);
    assert_eq!(at.len(), 3);
    assert!(near(at[0][0], 1.5) && near(at[0][1], 0.5), "{at:?}");
    let spaced = [(0, 1), (1, 2), (2, 0)].map(|(a, b)| apart(at[a], at[b]));
    let even = at.iter().all(|&p| near(apart(p, [0.5, 0.5]), 1.0));
    assert!(
        even && spaced.iter().all(|d| near(*d, 3f32.sqrt())),
        "{at:?}"
    );
    let id = views[0].entity;
    let (mut states, mut sets, mut paces, mut stops) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut mob = None;
    for tick in 1..250u64 {
        let ms = 10 + tick * 40;
        // She runs from 0.4 s to 2.4 s, then stands, steps 0.45 on at 5 s, inside the 0.5
        // margin; a mob comes at 8 s.
        let nudge = if ms >= 5_010 { 0.45 } else { 0.0 };
        let x = 0.5 + 6.0 * (ms.clamp(400, 2_400) - 400) as f32 / 1000.0 + nudge;
        let going = (400..2_400).contains(&ms);
        run(&mut rig, x, if going { [6.0, 0.0, 0.0] } else { [0.0; 3] });
        if ms == 8_010 {
            mob = Some(rig.mob_at(standing_mob(), 20.5, 0.5));
            run(&mut rig, x, [0.0; 3]);
        }
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::WalkerState { minion, state, .. } if *minion == id => {
                    states.push(*state);
                }
                WorldEvent::MobSheetChanged { mob, change } if *mob == id => {
                    let added = change.added.iter().map(|(_, entry)| {
                        let m = &entry.modifier;
                        (m.stat, m.op, m.amount, m.label.clone(), entry.source)
                    });
                    sets.push((added.collect::<Vec<_>>(), change.removed.len()));
                }
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    ..
                } if *mob == id => {
                    paces.push((ms, velocity[0].hypot(velocity[2])));
                    if *velocity == [0.0; 3] && ms < 8_010 {
                        stops.push(*position);
                    }
                }
                _ => {}
            }
        }
    }
    let mob = mob.unwrap();
    use MobState::{Chase, Follow, Idle};
    assert_eq!(states, [Follow, Idle, Chase { target: mob }], "{paces:?}");
    // Its owner's 6 a second as stat 8 set to 60, while she runs; then a walk of 6 × 0.3.
    let set = (8, SET, 60.0, MATCH_LABEL.into(), id.0 as i64);
    assert_eq!(sets, [(vec![set], 0), (Vec::new(), 1)]);
    let running: Vec<f32> = (paces.iter())
        .filter(|(ms, pace)| *ms < 2_400 && *pace > 0.0)
        .map(|(_, pace)| *pace)
        .collect();
    assert!(
        !running.is_empty() && running.iter().all(|pace| near(*pace, 6.0)),
        "{paces:?}"
    );
    let walked = paces
        .iter()
        .any(|(ms, pace)| *ms > 2_400 && near(*pace, 1.8));
    assert!(walked, "{paces:?}");
    // It stood within 2.5 of her before the mob came.
    let stood = stops.last().expect("a stop");
    let away = (stood[0] - 12.5).hypot(stood[2] - 0.5);
    assert!((2.0..=2.5).contains(&away), "{stops:?}");
}

// a minion shooter, the Tomb Raiser's pet3

/// A `minionShooter` with no foe follows its owner past its f5; with a foe 15 off it closes to
/// within its f1, not to a melee brain's hold, stops and shoots its 0xBA at it there.
#[test]
fn a_minion_shooter_follows_its_owner_holds_within_its_reach_and_shoots() {
    const SHOOT: &str = "abilities/test/pet_shoot";
    const DART: &str = "abilities/test/pet_dart";
    let UseKind::Shooter(thrower) = shooter(30.0, 2.0).kind else {
        unreachable!()
    };
    let shoot = Prefab {
        path: prefab_key(SHOOT),
        shooter: Some(Box::new(Shooter {
            bullets: vec![DART.into()],
            ..thrower
        })),
        ..Prefab::default()
    };
    let dart = projectile(DART, 0x40F, None, hit(0, ""), 0.0);
    let creature = Prefab {
        behaviour: Some(Behaviour {
            class: Behaviour::MINION_SHOOTER.into(),
            near: 3.0,
            reach: 6.0,
            give_up: 1.0,
            back_away: 0.0,
            follow: 1.0,
            wide: None,
        }),
        sequences: vec![brain_sequence(&[SHOOT], 1)],
        ..chicken()
    };
    let times = ShotTimes {
        duration: 0.5,
        interruptible: None,
        shots: vec![ShotEvent {
            time: 0.2,
            origin: [0.0, 1.0, 0.0],
        }],
        sides: false,
    };
    let (mut rig, alice) = wearing_ring_in(
        (still_ring(1.0), 1),
        (creature, 60.0),
        (&[], vec![shoot, dart]),
        (&[], |mut content: WorldContent| {
            content.shots = [((prefab_key(THROWN), prefab_key(SHOOT)), times)]
                .into_iter()
                .collect();
            content
        }),
    );
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let told = ring_key(&mut rig, alice, 10);
    let id = sown(&told)[0].entity;
    // She walks 6 east and stands; no foe is near.
    rig.place(1, 6.5, 0.5);
    let (mut states, mut stops, mut shots) = (Vec::new(), Vec::new(), Vec::new());
    let mut mob = None;
    for tick in 1..250u64 {
        let ms = 10 + tick * 40;
        if ms == 4_010 {
            mob = Some(rig.mob_at(standing_mob(), 21.5, 0.5));
        }
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::WalkerState { minion, state, .. } if *minion == id => {
                    states.push(*state);
                }
                WorldEvent::MobMoved {
                    mob,
                    position,
                    velocity,
                    ..
                } if *mob == id && *velocity == [0.0; 3] => stops.push((ms, *position)),
                WorldEvent::BulletFired {
                    owner, velocity, ..
                } if *owner == id => shots.push((ms, *velocity)),
                _ => {}
            }
        }
    }
    let mob = mob.unwrap();
    use MobState::{Chase, Follow};
    assert_eq!(states.first(), Some(&Follow), "{states:?}");
    assert!(states.contains(&Chase { target: mob }), "{states:?}");
    assert!(!states.contains(&MobState::GiveUp), "{states:?}");
    // It stood within its follow of her before the mob came.
    let from = |at: [f32; 3], x: f32| (at[0] - x).hypot(at[2] - 0.5);
    let (_, stood) = stops.iter().rfind(|(ms, _)| *ms < 4_010).expect("a stop");
    assert!(from(*stood, 6.5) <= 1.5, "{stops:?}");
    // Then it stood within 6 of the mob, past a melee brain's hold of 5.28, and shot at it.
    let (_, held) = stops.last().expect("a stop");
    assert!((5.3..=6.0).contains(&from(*held, 21.5)), "{stops:?}");
    assert!(!shots.is_empty() && shots.iter().all(|(ms, _)| *ms > 4_010));
    assert!(
        shots.iter().all(|(_, v)| v[0] > 20.0),
        "at the mob: {shots:?}"
    );
}

const REBIRTH_TIMER: &str = "abilities/test/rebirth_timer";
const REBIRTH_SPLIT: &str = "abilities/test/rebirth_split";
const REBIRTH_DELAY: &str = "abilities/test/rebirth_delay";
const PLANT_SPAWNER: &str = "abilities/test/plant_spawner";
const PLANT_FUEL: &str = "abilities/test/plant_fuel";

/// An applier's s1.f4 feeds its owner's effect, untold, and a spawn list spawns no effect.
#[test]
fn an_appliers_f4_feeds_the_owners_effect_and_a_spawn_list_spawns_no_effect() {
    let delay = prefab_key(REBIRTH_DELAY);
    let mut rig = garden(
        |plant| {
            if let Some(at_spawn) = &mut plant.at_spawn {
                at_spawn.effects = vec![prefab_key(REBIRTH_TIMER)];
            }
            let timer = EffectDetail::Periodic(Periodic {
                applies: by_holder(REBIRTH_SPLIT),
                period: 0.25,
                always: true,
                at_once: false,
            });
            let split = EffectDetail::Apply(ApplyEffects {
                effects: vec![prefab_key(REBIRTH_DELAY)],
                to_owner: true,
                ..ApplyEffects::default()
            });
            let mut spawns = spawner(PLANT_SPAWNER, SEEDLING_PLANT, &[]);
            if let Some(EffectDetail::Spawn(spawn)) = spawns.effect.as_mut().map(|e| &mut e.detail)
            {
                spawn.prefabs.insert(0, prefab_key(PLANT_FUEL));
            }
            let fuel = EffectDetail::Fuel {
                kind: 4,
                amount: 1.0,
            };
            vec![
                effect(REBIRTH_TIMER, 0x13C, -1.0, &[], timer),
                effect(REBIRTH_SPLIT, 0x5C, f32::MIN, &[], split),
                Prefab {
                    components: vec![0x1D2],
                    ..refreshable(bare(REBIRTH_DELAY, 4.0))
                },
                spawns,
                Prefab {
                    kind: EFFECT_KIND,
                    ..effect(PLANT_FUEL, 0x20C, f32::MIN, &[], fuel)
                },
            ]
        },
        |content| content,
    );
    let alice = rig.join(1);
    rig.place(1, 0.5, 0.5);
    let mob = rig.mob(1);
    let mut told = rig.outside(0, |instance, now| {
        let via = crate::effects::Via::Hit;
        let mut events = instance
            .sim
            .apply((mob, mob, None), REBIRTH_TIMER, via, now)
            .events;
        let applied = instance
            .sim
            .apply((alice, alice, None), PLANT_SPAWNER, via, now);
        let (sim, blocks) = instance.sim_and_blocks();
        events.extend(applied.events);
        events.extend(sim.run_spawns(&blocks, applied.spawns, now));
        events
    });
    let plants = sown(&told);
    assert!(plants.len() == 1 && born(&told).is_empty(), "{told:?}");
    let plant = plants[0].entity;
    let held = |rig: &Rig, holder| {
        let effects = rig.view().sim.effects.on(holder);
        effects.filter(|effect| effect.prefab == delay).count()
    };
    let mut counts = Vec::new();
    for ms in (40..=10_000).step_by(40) {
        told.extend(rig.tick(ms));
        counts.push((ms, held(&rig, alice), held(&rig, plant), held(&rig, mob)));
    }
    let first = counts.iter().find(|(_, owner, ..)| *owner > 0);
    assert_eq!(first, Some(&(280, 1, 0, 0)), "{counts:?}");
    assert_eq!(counts.last(), Some(&(10_000, 1, 0, 0)));
    let told_delay = |event: &&WorldEvent| matches!(event, WorldEvent::EffectAdded { prefab, .. } if *prefab == delay);
    assert!(!to(&told, 1).iter().any(told_delay), "{told:?}");
}

// slot cooldowns, immunities and the respawn's protection

/// A slot cooldown starts the bar's items, and an immunity or a respawn keeps hits off.
#[test]
fn a_slot_cooldown_starts_the_bars_items_and_an_immunity_or_a_respawn_keeps_hits_off() {
    const SHELTER: &str = "abilities/test/shelter";
    let protection = &Data::builtin().tuning().combat.respawn_protection;
    let [flare, spark, slow] = ["flare", "spark", "slow"].map(|n| prefab_key(&format!("zq/{n}")));
    let item = |path: &str, slot, tags: Vec<String>| AbilityUse {
        path: path.to_owned(),
        slot_type: Some(slot),
        tags,
        ..item_burst(SHELTER)
    };
    let uses = vec![
        item(&flare, 1, vec!["silentcooldown".into()]),
        item(&spark, 2, Vec::new()),
        item(&slow, 3, Vec::new()),
    ];
    let starts = |seconds, slots: Vec<i64>| {
        EffectDetail::SlotCooldown(libretrv_content::tables::SlotCooldown { seconds, slots })
    };
    let immune = EffectDetail::Immunity { bits: 1 };
    let blow = |path, flat| {
        let (start, end, tick) = (hit(flat, ""), hit(0, ""), hit(0, ""));
        let damage = DamageOverTime {
            start,
            end,
            tick,
            ..over_time()
        };
        effect(
            path,
            0x138,
            0.1,
            &[],
            EffectDetail::Damage(Box::new(damage)),
        )
    };
    let prefabs = vec![
        effect("zq/one", 0x322, 0.0, &[], starts(1.5, vec![1])),
        effect("zq/all", 0x322, 0.0, &[], starts(2.0, Vec::new())),
        effect(SHELTER, 0x17A, 1.0, &[], immune.clone()),
        effect(protection, 0x17A, 3.0, &[], immune),
        blow("zq/blow", 50),
        blow("zq/lethal", 10_000_000),
    ];
    let mut rig = Rig::new(uses, prefabs);
    let alice = rig.join(1);
    rig.join(2);
    // A mob that stands still, far from her spawn.
    let mob = rig.mob_at(still_mob(), 60.5, 60.5);
    let bar = vec![flare.clone(), spark.clone(), slow.clone()];
    rig.registry.wear(SessionId(1), Vec::new(), bar, rig.at(0));
    fn cooldowns(rig: &mut Rig) -> &mut crate::cooldowns::Cooldowns {
        rig.registry
            .player_mut(SessionId(1))
            .unwrap()
            .cooldowns_mut()
    }
    cooldowns(&mut rig).start(&slow, 10.0, "", "", 1, false);
    let apply = |rig: &mut Rig, path: &str, caster, ms| {
        let who = (alice, caster, None);
        rig.outside(ms, |instance, now| {
            instance.apply_effect(who, path, Via::Applier, now)
        })
    };
    let started = |events: &[Outgoing]| -> Vec<(String, f64, String)> {
        let told = to(events, 1).into_iter();
        told.filter_map(|event| match event {
            WorldEvent::CooldownStarted { started: s, .. } => Some((
                s.path.clone(),
                s.cooldown.remaining,
                s.cooldown.sound.clone(),
            )),
            _ => None,
        })
        .collect()
    };
    assert_eq!(
        started(&apply(&mut rig, "zq/one", alice, 100)),
        [(flare.clone(), 1.5, String::new())]
    );
    let sound = crate::cooldowns::START_SOUND.to_owned();
    assert_eq!(
        started(&apply(&mut rig, "zq/all", alice, 200)),
        [(spark, 2.0, sound)]
    );
    assert_eq!(cooldowns(&mut rig).remaining(&slow), 10.0);
    let begin = begin(9_101, 1, &flare);
    assert!(rig.input(1, 1_000, begin).is_empty());
    let ticks = (1..=10).flat_map(|k| rig.tick(1_000 + 40 * k));
    let refused = |out: &Outgoing| matches!(out.event, WorldEvent::InteractionCancelled { .. });
    assert_eq!(ticks.filter(refused).count(), 1);
    let hurt = |events: &[Outgoing]| {
        (to(events, 1).into_iter()).any(|event| {
            matches!(event, WorldEvent::PlayerHurt { victim, attacker, .. }
                if *victim == alice && *attacker == mob)
        })
    };
    apply(&mut rig, SHELTER, alice, 2_000);
    assert!(!hurt(&apply(&mut rig, "zq/blow", mob, 2_500)));
    rig.tick(3_040);
    assert!(hurt(&apply(&mut rig, "zq/blow", mob, 3_100)));
    // Saved, then killed a hit window on; respawned once allowed.
    apply(&mut rig, "zq/lethal", mob, 4_000);
    rig.tick(4_200);
    apply(&mut rig, "zq/lethal", mob, 4_400);
    rig.tick(7_440);
    let back = rig.registry.respawn(SessionId(1), rig.at(7_500)).unwrap();
    let protected = (to(&back, 1).into_iter()).any(|event| {
        matches!(event, WorldEvent::EffectAdded { holder, prefab, .. }
            if *holder == alice && prefab == protection)
    });
    assert!(protected, "{back:?}");
    assert!(!hurt(&apply(&mut rig, "zq/blow", mob, 8_500)));
    rig.tick(10_540);
    assert!(hurt(&apply(&mut rig, "zq/blow", mob, 11_000)));
}

// a stat transmutation

/// A stat transmutation moves its weapon's stat untold and follows the weapon.
#[test]
fn a_stat_transmutation_moves_its_weapons_stat_untold_and_follows_the_weapon() {
    use crate::inventory::{class_slot, global_slot};
    use crate::stats::op;
    use crate::{ContainerKind, ItemStack};
    use libretrv_content::tables::{
        Equip, ItemCatalog, ItemDef, Transmutation, Transmute, item_type, slot_type,
    };
    const CONVERSION: &str = "zq/conversion";
    const COPY: &str = "zq/copy";
    let gear = |path: &str, kind: i64, slot: i64, amount: f32| ItemDef {
        category: "Equipment".into(),
        item_type: kind,
        equip: Some(Equip {
            slot_type: slot,
            modifiers: vec![modifier(PHYSICAL_DAMAGE as i64, op::ADD, amount, "")],
            power_rank_key: 0,
            class: -1,
        }),
        ..ItemDef::new(path)
    };
    let melee = item_type::WEAPON_MELEE;
    let items = ItemCatalog::from_items(vec![
        gear("zq/fist", melee, slot_type::WEAPON, 100.0),
        gear("zq/small_fist", melee, slot_type::WEAPON, 40.0),
        gear("zq/hat", item_type::HAT, slot_type::HAT, 10.0),
    ]);
    let wields = ClassGear {
        item_types: vec![melee],
        ..ClassGear::default()
    };
    let converts = |mode| {
        EffectDetail::Transmute(Transmute {
            slot_type: slot_type::WEAPON,
            entries: vec![Transmutation {
                to: SPELL_DAMAGE as i64,
                from: PHYSICAL_DAMAGE as i64,
                mode,
            }],
        })
    };
    let prefabs = vec![
        effect(CONVERSION, 0x3E6, 1.0, &[], converts(0)),
        effect(COPY, 0x3E6, -1.0, &[], converts(1)),
    ];
    let mut rig = Rig::with_content(Vec::new(), prefabs, |content| {
        let gear = BTreeMap::from([("knight".to_owned(), wields)]);
        content.with_items(items).with_class_gear(gear)
    });
    let class = rig.registry.content().classes.default_class().unwrap();
    let block = rig.registry.class_block(class);
    let worn = |slot| class_slot(block, slot).unwrap();
    let starter = vec![
        (
            ContainerKind::Class,
            worn(slot_type::WEAPON),
            ItemStack::new("zq/fist", 1),
        ),
        (
            ContainerKind::Class,
            worn(slot_type::HAT),
            ItemStack::new("zq/hat", 1),
        ),
        (
            ContainerKind::Adventure,
            0,
            ItemStack::new("zq/small_fist", 1),
        ),
    ];
    let alice = rig.join_seeded(1, |seed| seed.with_starter_items(starter));
    let sheet = |rig: &Rig| {
        let stats = rig.registry.stats(SessionId(1)).unwrap();
        (stats.value(PHYSICAL_DAMAGE), stats.value(SPELL_DAMAGE))
    };
    let restated = |events: &[Outgoing]| {
        (events.iter()).any(|out| {
            matches!(&out.event, WorldEvent::StatsChanged { change, .. }
                if change.added.iter().any(|(_, m)| m.stat == SPELL_DAMAGE as i64))
                || matches!(out.event, WorldEvent::EffectStatsChanged { .. })
        })
    };
    assert_eq!(sheet(&rig), (110.0, 0.0));
    let apply = |rig: &mut Rig, path: &str, ms| {
        rig.outside(ms, |instance, now| {
            instance.apply_effect((alice, alice, None), path, Via::Applier, now)
        })
    };
    let added = apply(&mut rig, CONVERSION, 100);
    let told = (to(&added, 1).into_iter()).any(|event| {
        matches!(event, WorldEvent::EffectAdded { holder, prefab, .. }
            if *holder == alice && prefab == CONVERSION)
    });
    assert!(told && !restated(&added), "{added:?}");
    assert_eq!(sheet(&rig), (10.0, 100.0));
    let bag = global_slot(ContainerKind::Adventure, 0).unwrap();
    let swapped = rig.registry.equip(SessionId(1), bag).unwrap();
    assert!(!restated(&swapped), "{swapped:?}");
    assert_eq!(sheet(&rig), (10.0, 40.0));
    let weapon = global_slot(ContainerKind::Class, worn(slot_type::WEAPON)).unwrap();
    rig.registry.unequip(SessionId(1), weapon).unwrap();
    assert_eq!(sheet(&rig), (10.0, 0.0));
    rig.registry.equip(SessionId(1), weapon).unwrap();
    assert_eq!(sheet(&rig), (10.0, 40.0));
    let ended = rig.tick(1_200);
    assert!(!restated(&ended), "{ended:?}");
    assert_eq!(sheet(&rig), (50.0, 0.0));
    apply(&mut rig, COPY, 1_300);
    assert_eq!(sheet(&rig), (50.0, 40.0));
}

/// What a player is told of Alice in the Lunarform test below: her fuel 7 and her energy, as told
/// last, her effects held, by id, the fuel tiers added and the effects refreshed.
struct ToldOfAlice {
    alice: EntityId,
    fuel: f32,
    energy: Option<i32>,
    held: BTreeMap<EntityId, String>,
    tiers_added: usize,
    refreshed: Vec<String>,
}

impl ToldOfAlice {
    fn of(alice: EntityId) -> Self {
        Self {
            alice,
            fuel: 0.0,
            energy: None,
            held: BTreeMap::new(),
            tiers_added: 0,
            refreshed: Vec::new(),
        }
    }

    fn see(&mut self, events: &[Outgoing]) {
        for event in to(events, 1) {
            match event {
                WorldEvent::FuelChanged {
                    entity,
                    kind: 7,
                    new,
                    ..
                } if *entity == self.alice => self.fuel = *new,
                WorldEvent::EnergySet { energy, .. } => self.energy = Some(*energy),
                WorldEvent::EffectAdded {
                    holder,
                    effect,
                    prefab,
                    component,
                    ..
                } if *holder == self.alice => {
                    self.tiers_added += usize::from(*component == 0x1CE);
                    self.held.insert(*effect, prefab.clone());
                }
                WorldEvent::EffectRefreshed { effect, .. } => {
                    self.refreshed.extend(self.held.get(effect).cloned());
                }
                WorldEvent::EffectRemoved { effect, .. } => {
                    self.held.remove(effect);
                }
                _ => {}
            }
        }
    }

    fn holds(&self, path: &str) -> bool {
        self.held.values().any(|held| held == path)
    }
}

/// The install's Lunarform starts at 99, ends by drain, death or switch, and comes back.
#[test]
fn lunarform_starts_at_99_ends_by_its_drain_a_death_or_a_switch_and_comes_back_when_stuck() {
    let Some(real) = installed() else {
        return;
    };
    let lancer = |name: &str| format!("abilities/lunarlancer/revamp/{name}");
    let class = |key| real.classes.by_key(key).expect("held").id;
    let (moon, knight) = (class("lunarlancer"), class("knight"));
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    rig.join(2);
    rig.pvp();
    let mut told = ToldOfAlice::of(alice);
    let (worn, bar) = (
        vec![(1, lancer("madness"))],
        vec![lancer("moon_blessing_delegate")],
    );
    let switch = |rig: &mut Rig, class, ms| {
        let mut told = (rig.registry)
            .switch_class(&mut rig.store, SessionId(1), class)
            .unwrap();
        let (worn, bar) = if class == moon {
            (worn.clone(), bar.clone())
        } else {
            (Vec::new(), Vec::new())
        };
        let now = rig.at(ms);
        told.extend(rig.registry.switch_wear(SessionId(1), worn, bar, now));
        told
    };
    let sets = |events: &[Outgoing]| -> Vec<i32> {
        (to(events, 1).into_iter())
            .filter_map(|event| match event {
                WorldEvent::EnergySet { energy, .. } => Some(*energy),
                _ => None,
            })
            .collect()
    };
    let set = |rig: &mut Rig, ms, value| {
        let now = rig.at(ms);
        let player = rig.registry.player_mut(SessionId(1)).unwrap();
        let stats = player.energy_stats();
        let _ = player.energy(now).set(value, stats);
    };
    // The form's told 30 s pieces: its polymorph and its swap.
    let pieces = ["madness_effect_polymorph", "madness_effect_swap_abilities"].map(lancer);
    let formed = |told: &ToldOfAlice| pieces.iter().filter(|piece| told.holds(piece)).count();
    // At 99 a press of the delegate at `ms` playing `tier`, its end 10 ms on.
    let press = |rig: &mut Rig, ms, counter, tier: &str| {
        set(rig, ms, 99);
        let picker = PickedBy {
            item: 2,
            path: lancer("moon_blessing_delegate"),
            fuel: Some(lancer("moon_blessing_delegate")),
        };
        let path = lancer(tier);
        let begin = AbilityInput::Picked {
            item: 3,
            counter,
            path: path.clone(),
            hit: ShotHit::Full,
            picker,
        };
        let mut told = rig.input(1, ms, begin);
        told.extend(rig.input(1, ms + 10, end(counter, &path)));
        told
    };
    let ticks = |rig: &mut Rig, from: u64, to: u64| -> Vec<Outgoing> {
        (from..=to)
            .step_by(40)
            .flat_map(|ms| rig.tick(ms))
            .collect()
    };
    let switched = (rig.registry)
        .switch_class(&mut rig.store, SessionId(1), moon)
        .unwrap();
    told.see(&switched);
    let now = rig.at(10);
    set(&mut rig, 10, 100);
    let on = rig
        .registry
        .wear(SessionId(1), worn.clone(), bar.clone(), now);
    assert_eq!(sets(&on), [0]);
    told.see(&on);
    // The form.
    told.see(&ticks(&mut rig, 40, 200));
    told.see(&press(&mut rig, 240, 1, "transform_basic"));
    assert_eq!(told.fuel, 1.0);
    let formed_at = ticks(&mut rig, 280, 360);
    told.see(&formed_at);
    assert_eq!(formed(&told), 2);
    let form = rig.registry.polymorph(SessionId(1)).expect("a form");
    assert_eq!(form.skeleton, "lunar_lancer.skeleton.gr2");
    assert_eq!(form.costume, "lunar_lancer_transform.skeleton.gr2");
    let resized = WorldEvent::PlayerResized {
        player: alice,
        factor: 1.5,
    };
    assert!(to(&formed_at, 2).contains(&&resized));
    // Its drain, 4 a second.
    told.see(&ticks(&mut rig, 400, 1_240));
    assert!(
        told.energy
            .is_some_and(|energy| (93..=96).contains(&energy))
    );
    let mut ms = 1_280;
    while told.fuel > 0.0 {
        assert!(ms < 25_000);
        told.see(&rig.tick(ms));
        ms += 40;
    }
    assert!((23_000..24_000).contains(&(ms - 280)), "{ms}");
    assert_eq!(formed(&told), 0);
    assert!(told.holds(&lancer("energy_vfx_projector_trigger")));
    // A death in the form, and the respawn.
    told.see(&press(&mut rig, 25_000, 2, "transform_basic"));
    told.see(&ticks(&mut rig, 25_040, 25_120));
    assert_eq!(formed(&told), 2);
    let lethal = flat_hit(1_000_000);
    let window = Data::builtin().tuning().combat.hit_window;
    for at in [rig.at(25_130) - window, rig.at(25_130)] {
        let struck = rig
            .registry
            .strike(SessionId(2), Strike::Ability, Some(&lethal), at, &|_| true);
        told.see(&struck.unwrap().events);
    }
    told.see(&rig.tick(25_160));
    assert_eq!((told.energy, told.fuel), (Some(0), 0.0));
    told.see(&ticks(&mut rig, 25_200, 28_400));
    let now = rig.at(28_410);
    told.see(&rig.registry.respawn(SessionId(1), now).unwrap());
    told.see(&ticks(&mut rig, 28_440, 28_600));
    assert!(told.holds(&lancer("madness_effect_manager")));
    assert_eq!((formed(&told), told.fuel), (0, 0.0));
    // A switch out of the form and back at 0 energy.
    told.see(&press(&mut rig, 29_000, 3, "transform_basic"));
    told.see(&ticks(&mut rig, 29_040, 29_120));
    assert_eq!(formed(&told), 2);
    let out = switch(&mut rig, knight, 29_130);
    assert!(sets(&out).is_empty());
    told.see(&out);
    assert_eq!((formed(&told), told.fuel), (0, 1.0));
    set(&mut rig, 29_200, 0);
    told.see(&switch(&mut rig, moon, 29_200));
    told.see(&rig.tick(29_240));
    assert_eq!(told.fuel, 0.0);
    told.see(&ticks(&mut rig, 29_280, 29_400));
    assert_eq!(formed(&told), 0);
    // At 100 with no form, a switch out.
    set(&mut rig, 29_500, 100);
    let out = switch(&mut rig, knight, 29_500);
    assert!(sets(&out).is_empty());
    told.see(&out);
    told.see(&switch(&mut rig, moon, 29_600));
    told.see(&ticks(&mut rig, 29_640, 29_960));
    // A manager at each wear: the first, the respawn's and the two switches back.
    assert_eq!(told.tiers_added, 4);
    // Stuck at fuel 1 with no form, twice: the moon kept above the drain by hand for 31 s.
    let mut ms = 30_000;
    for (counter, tier) in [
        (4, "transform_basic"),
        (5, "transform_ult"),
        (6, "transform_ult"),
    ] {
        told.see(&press(&mut rig, ms, counter, tier));
        told.see(&ticks(&mut rig, ms + 40, ms + 120));
        assert_eq!(formed(&told), 2, "{tier} at {ms}");
        for second in 0..31 {
            let from = ms + 160 + second * 1_000;
            set(&mut rig, from, 99);
            told.see(&ticks(&mut rig, from, from + 960));
        }
        assert_eq!((formed(&told), told.fuel), (0, 1.0));
        ms += 32_000;
    }
    // Once more stuck, the drain left to end the form; then a press at 99 starts it afresh.
    told.see(&press(&mut rig, ms, 7, "transform_ult"));
    while told.fuel > 0.0 {
        assert!(ms < 160_000);
        ms += 40;
        told.see(&rig.tick(ms));
    }
    told.refreshed.clear();
    told.see(&press(&mut rig, ms + 1_000, 8, "transform_basic"));
    told.see(&ticks(&mut rig, ms + 1_040, ms + 1_120));
    assert_eq!(formed(&told), 2);
    assert_eq!(told.tiers_added, 4);
    assert_eq!(told.refreshed, Vec::<String>::new());
}

// pickups

const PICKUP_ITEM: &str = "abilities/test/powerup";

/// A rig whose urn's pick brings a drop of `count` × [`PICKUP_ITEM`] within 45 blocks, the item
/// applying `effects` of `more`; players 1 at the spawn, 2 at 40 and 3 at 50 blocks.
fn pickup_rig(
    uses: Vec<AbilityUse>,
    count: u32,
    effects: &[&str],
    more: Vec<Prefab>,
) -> (Rig, EntityId, EntityId) {
    const DROP: &str = "abilities/test/drop";
    let drop = PickupDrop {
        count,
        item: prefab_key(PICKUP_ITEM),
        sound: "$ZQ_SOUND".to_owned(),
        reach: 45.0,
        ..PickupDrop::default()
    };
    let mut prefabs = vec![
        blast_applying(URN_BLAST, URN_PICK),
        picks(URN_PICK, &[(DROP, 1.0)]),
        effect(DROP, 0x1D4, f32::MIN, &[], EffectDetail::Drop(drop)),
        Prefab {
            path: prefab_key(PICKUP_ITEM),
            components: vec![0x1D8],
            pickup_effects: effects.iter().map(|path| prefab_key(path)).collect(),
            ..Prefab::default()
        },
    ];
    prefabs.extend(more);
    let mut rig = Rig::new(uses, prefabs);
    let (alice, bob) = (rig.join(1), rig.join(2));
    rig.join(3);
    rig.place(1, 0.5, 0.5);
    rig.place(2, 40.5, 0.5);
    rig.place(3, 50.5, 0.5);
    (rig, alice, bob)
}

/// A drop gives each player near its own cubes, told to all in one frame; the server picks them up
/// on its own 0.527 s on, a heal of 10 % each, and each cube goes when its flight is over.
#[test]
fn a_drop_gives_the_near_their_cubes_and_the_server_picks_them_up() {
    const CURE: &str = "abilities/test/cure";
    let cure = HealingParameters {
        health_share: 0.1,
        ..HealingParameters::default()
    };
    let more = vec![effect(
        CURE,
        0x1D6,
        f32::MIN,
        &[],
        EffectDetail::Heal {
            heal: cure,
            resets_save: false,
        },
    )];
    let (mut rig, alice, bob) = pickup_rig(Vec::new(), 5, &[CURE], more);
    let vitals = rig.instance().sim.ents.vitals.get_mut(&alice).unwrap();
    let max = vitals.max;
    *vitals = crate::instance::Vitals::born(0.2 * max, max).unwrap();
    let told = urn_burst(&mut rig, alice, 0.5, 10);
    let cubes: Vec<&crate::loot::LootCube> = to(&told, 3)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::LootSpawned(cube) => Some(cube),
            _ => None,
        })
        .collect();
    let of = |who| cubes.iter().filter(|cube| cube.owner == who).count();
    assert_eq!((of(alice), of(bob), cubes.len()), (5, 5, 10), "{told:?}");
    let cube = cubes[0];
    assert!(cube.collects_itself && cube.sound == "$ZQ_SOUND");
    assert_eq!([cube.at.x, cube.at.z], [0.5, 0.5]);
    let speed = cube.toss.iter().map(|axis| axis * axis).sum::<f32>().sqrt();
    assert!(
        (speed - 11.0).abs() < 0.01 && cube.toss[1] > 10.0,
        "{cube:?}"
    );
    let picked = |events: &[Outgoing], who| {
        let told = to(events, 3).into_iter();
        told.filter(|event| matches!(event, WorldEvent::LootPickedUp { collector, .. } if *collector == who))
            .count()
    };
    let gone = |events: &[Outgoing]| {
        let told = to(events, 3).into_iter();
        told.filter(|event| matches!(event, WorldEvent::LootGone { .. }))
            .count()
    };
    assert_eq!(picked(&rig.tick(530), alice), 0);
    let late = rig.tick(540);
    assert_eq!((picked(&late, alice), picked(&late, bob)), (5, 5));
    let cures = heals(&late);
    assert_eq!(cures.len(), 5, "{late:?}");
    assert!(cures.iter().all(|cure| (cure.2 - 0.1 * max).abs() < 1e-3));
    // Alice's stood where they fell; Bob's fly the 40 blocks at 20 a second.
    assert_eq!(gone(&late) + gone(&rig.tick(580)), 5);
    assert_eq!(gone(&rig.tick(2_600)), 5);
}

/// A dead player gets no cubes, and a player who dies before its cubes are picked up loses them at
/// once, with nothing on it.
#[test]
fn a_player_out_of_play_has_no_cubes_of_a_drop() {
    const CURE: &str = "abilities/test/cure";
    let cure = HealingParameters {
        health_share: 0.1,
        ..HealingParameters::default()
    };
    let more = vec![effect(
        CURE,
        0x1D6,
        f32::MIN,
        &[],
        EffectDetail::Heal {
            heal: cure,
            resets_save: false,
        },
    )];
    let (mut rig, alice, bob) = pickup_rig(Vec::new(), 5, &[CURE], more);
    let vitals = rig.instance().sim.ents.vitals.get_mut(&alice).unwrap();
    *vitals = crate::instance::Vitals::born(0.2 * vitals.max, vitals.max).unwrap();
    let late = rig.join(4);
    rig.place(4, 10.5, 0.5);
    let die = |rig: &mut Rig, session| {
        let at = rig.at(0);
        let players = &mut rig.instance().sim.players;
        players.get_mut(&SessionId(session)).unwrap().death = Some(crate::instance::Death::at(at));
    };
    die(&mut rig, 4);
    let told = urn_burst(&mut rig, alice, 0.5, 10);
    let owns = |who| {
        told_of(
            &told,
            3,
            |event| matches!(event, WorldEvent::LootSpawned(cube) if cube.owner == who),
        )
        .len()
    };
    assert_eq!((owns(alice), owns(bob), owns(late)), (5, 5, 0));
    die(&mut rig, 2);
    let gone = |event: &WorldEvent| matches!(event, WorldEvent::LootGone { .. });
    assert_eq!(told_of(&rig.tick(50), 3, gone).len(), 5);
    let picked = rig.tick(540);
    let by = |who| {
        told_of(&picked, 3, |event| {
            matches!(event, WorldEvent::LootPickedUp { collector, .. } if *collector == who)
        })
        .len()
    };
    assert_eq!((by(alice), by(bob)), (5, 0));
    assert_eq!(heals(&picked).len(), 5, "{picked:?}");
}

/// No more cubes of drops come than a world keeps.
#[test]
fn a_drop_stops_at_the_most_cubes_a_world_keeps() {
    let most = crate::effects::MAX_PICKUPS;
    let count = u32::try_from(most).unwrap();
    let (mut rig, alice, _) = pickup_rig(Vec::new(), count, &[], Vec::new());
    let told = urn_burst(&mut rig, alice, 0.5, 10);
    let cube = |event: &WorldEvent| matches!(event, WorldEvent::LootSpawned(_));
    assert_eq!(told_of(&told, 3, cube).len(), most);
}

/// A personal drop is its caster's player's alone, and a kill still drops its hit's candy.
#[test]
fn a_personal_drop_is_its_casters_players_alone_and_a_kill_still_drops_its_hits_candy() {
    const CANDY: &str = "abilities/test/cb1_candy";
    const MARK_K: &str = "abilities/test/cb1_mark";
    const MARK_K2: &str = "abilities/test/cb1_mark2";
    const OWN: &str = "abilities/test/cb1_own";
    const SHARED: &str = "abilities/test/cb1_shared";
    const LIST: &str = "abilities/test/cb1_list";
    let drop = |path: &str, count, personal| {
        let drop = PickupDrop {
            count,
            item: prefab_key(CANDY),
            reach: 45.0,
            personal,
            ..PickupDrop::default()
        };
        effect(path, 0x1D4, f32::MIN, &[], EffectDetail::Drop(drop))
    };
    let list = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(MARK_K2), prefab_key(OWN)],
        ..ApplyEffects::default()
    });
    let at_spawn = AtSpawn {
        inline: Vec::new(),
        effects: vec![prefab_key(OWN)],
    };
    // A rig whose bullet's hit puts `on_hit` on a mob of `health` 3 blocks ahead of Alice.
    let rig_of = |on_hit: &str, health| {
        let prefabs = vec![
            bullet(0.25, on_hit),
            impact(9.0, Some(at_spawn.clone())),
            drop(OWN, 1, true),
            drop(SHARED, 2, false),
            effect(LIST, 0x5C, f32::MIN, &[], list.clone()),
            bare(MARK_K, 10.0),
            bare(MARK_K2, 10.0),
            Prefab {
                path: prefab_key(CANDY),
                components: vec![0x1D8],
                pickup_effects: vec![prefab_key(MARK_K)],
                ..Prefab::default()
            },
        ];
        let mut rig = Rig::new(vec![shooter(30.0, 1.0)], prefabs);
        let (alice, bob) = (rig.join(1), rig.join(2));
        rig.place(2, 0.5, 3.5);
        let mob = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), health), 1)[0];
        (rig, alice, bob, mob)
    };
    let shoot = |rig: &mut Rig, alice| {
        fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
        [40, 80].map(|ms| rig.tick(ms)).concat()
    };
    let cubes = |events: &[Outgoing], session| -> Vec<(EntityId, [f32; 2])> {
        (to(events, session).into_iter())
            .filter_map(|event| match event {
                WorldEvent::LootSpawned(cube) => Some((cube.owner, [cube.at.x, cube.at.z])),
                _ => None,
            })
            .collect()
    };
    let holds = |rig: &Rig, who, mark: &str| {
        let mark = prefab_key(mark);
        rig.view()
            .sim
            .effects
            .on(who)
            .any(|held| held.prefab == mark)
    };
    let (mut rig, alice, bob, _) = rig_of(OWN, 1000.0);
    let told = shoot(&mut rig, alice);
    let at_mob = [3.5, 0.5];
    assert_eq!(cubes(&told, 1), [(alice, at_mob)], "{told:?}");
    assert_eq!(cubes(&told, 2), [(alice, at_mob)]);
    rig.tick(700);
    assert!(holds(&rig, alice, MARK_K) && !holds(&rig, bob, MARK_K));
    // Each player near its own two cubes of a shared drop, as the urn's.
    let (mut rig, alice, bob, _) = rig_of(SHARED, 1000.0);
    let shared = cubes(&shoot(&mut rig, alice), 1);
    let of = |who| shared.iter().filter(|(owner, _)| *owner == who).count();
    assert_eq!((of(alice), of(bob), shared.len()), (2, 2, 4));
    // Cast by an entity of Alice's: hers, and none with her 50 blocks off; none cast by the mob.
    let (mut rig, alice, _, mob_caster) = rig_of("", 1000.0);
    let place = [0.5, GROUND, 0.5];
    let cast = rig.spawn(EntitySpawn::new(IMPACT, place, alice), 0);
    assert_eq!(cubes(&cast, 2), [(alice, [0.5, 0.5])]);
    let cast = rig.spawn(EntitySpawn::new(IMPACT, place, mob_caster), 20);
    assert_eq!(cubes(&cast, 1), []);
    rig.place(1, 50.5, 0.5);
    let cast = rig.spawn(EntitySpawn::new(IMPACT, place, alice), 40);
    assert_eq!((cubes(&cast, 1), cubes(&cast, 2)), (Vec::new(), Vec::new()));
    // A killing hit still drops its candy; a later apply on the dead mob does not.
    let (mut rig, alice, _, dead) = rig_of(OWN, 50.0);
    assert_eq!(cubes(&shoot(&mut rig, alice), 1), [(alice, at_mob)]);
    assert!(rig.view().sim.ents.dead(dead));
    let later = rig.outside(90, |instance, now| {
        instance.sim.apply((dead, alice, None), OWN, Via::Hit, now)
    });
    assert_eq!(later.outcome(), Some(&Outcome::Refused(Refusal::NoHolder)));
    // Through a one-shot 0x5C: the candy on a kill but not its mark, both on a live mob.
    let marks = |events: &[Outgoing]| holders(&to(events, 1), &prefab_key(MARK_K2)).len();
    let (mut rig, alice, _, _) = rig_of(LIST, 50.0);
    let told = shoot(&mut rig, alice);
    assert_eq!((cubes(&told, 1), marks(&told)), (vec![(alice, at_mob)], 0));
    let (mut rig, alice, _, live) = rig_of(LIST, 1000.0);
    let told = shoot(&mut rig, alice);
    assert_eq!((cubes(&told, 1), marks(&told)), (vec![(alice, at_mob)], 1));
    assert!(holds(&rig, live, MARK_K2));
}

/// A random finder of a negative count keeps one, names ignore case, and a fire drops off a kill.
#[test]
fn a_random_finder_of_a_negative_count_keeps_one_names_ignore_case_and_a_fire_drops_off_a_kill() {
    use libretrv_content::tables::{FuelDef, FuelDefs, FuelMode};
    let path = |name: &str| prefab_key(&format!("abilities/test/sh2_{name}"));
    let applies = |name: &str| Applies {
        effect: path(name),
        by_holder: true,
        ..Applies::default()
    };
    let pulse = |name: &str, period, finder| {
        let pulse = Pulse {
            applies: applies(&format!("{name}_mark")),
            period,
            ..still_pulse()
        };
        let held = effect(&path(name), 0x108, -1.0, &[], EffectDetail::Pulse(pulse));
        let mark = refreshable(bare(&path(&format!("{name}_mark")), 10.0));
        [
            Prefab {
                finder: Some(finder),
                ..held
            },
            mark,
        ]
    };
    let lower = Finder {
        source: "chunk".to_owned(),
        ..finder_of(0, 20.0, &["hostilevalidtarget"], "random")
    };
    let finders = [
        pulse(
            "a",
            5.0,
            Box::new(finder_of(-1, 20.0, &[HURTABLE, HOSTILE], RANDOM)),
        ),
        pulse(
            "upper",
            100.0,
            Box::new(finder_of(0, 20.0, &[HOSTILE], RANDOM)),
        ),
        pulse("lower", 100.0, Box::new(lower)),
    ];
    let minion = Prefab {
        path: path("minion"),
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: Vec::new(),
        }),
        lifetime: None,
        ..decoy()
    };
    let mut rig = Rig::new(
        Vec::new(),
        finders.into_iter().flatten().chain([minion]).collect(),
    );
    let (alice, bob) = (rig.join(1), rig.join(2));
    let near = [(5.5, 0.5), (0.5, 8.5), (-6.5, 0.5)].map(|(x, z)| rig.mob_at(standing_mob(), x, z));
    let far = rig.mob_at(standing_mob(), 25.5, 0.5);
    let lone = rig.mob_at(standing_mob(), -36.5, 0.5);
    rig.place(1, 0.5, 0.5);
    rig.place(2, -40.5, 0.5);
    let own = rig.spawn(
        EntitySpawn::new(&path("minion"), [2.5, GROUND, 2.5], alice),
        0,
    );
    let own = sown(&own)[0].entity;
    let wear = |rig: &mut Rig, who, name: &str, ms| {
        rig.outside(ms, |instance, now| {
            instance
                .sim
                .apply((who, who, None), &path(name), Via::Applier, now)
                .events
        })
    };
    // Whom each K add (true) and refresh touches, by the tick.
    let (mut ids, mut touched) = (BTreeMap::new(), Vec::new());
    let mut note = |ms, events: &[Outgoing]| {
        for event in to(events, 1) {
            match event {
                WorldEvent::EffectAdded {
                    holder,
                    effect,
                    prefab,
                    ..
                } if *prefab == path("a_mark") => {
                    ids.insert(*effect, *holder);
                    touched.push((ms, *holder, true));
                }
                WorldEvent::EffectRefreshed { holder, effect, .. } if ids.contains_key(effect) => {
                    touched.push((ms, *holder, false));
                }
                _ => {}
            }
        }
    };
    note(
        0,
        &[wear(&mut rig, alice, "a", 0), wear(&mut rig, bob, "a", 0)].concat(),
    );
    for ms in (40..=15_040).step_by(40) {
        note(ms, &rig.tick(ms));
    }
    let (theirs, hers): (Vec<_>, Vec<_>) =
        touched.into_iter().partition(|(.., who, _)| *who == lone);
    let fires = [0, 5_000, 10_000, 15_000];
    let refreshed = fires.map(|ms| (ms, lone, ms == 0));
    assert_eq!(theirs, refreshed);
    assert_eq!(
        hers.iter().map(|(ms, ..)| *ms).collect::<Vec<_>>(),
        fires,
        "{hers:?}"
    );
    assert!(
        hers.iter().all(|(_, who, _)| near.contains(who)),
        "{hers:?} {far}"
    );
    // Upper and lower case find the same: the three near mobs, not her minion.
    let found = |rig: &mut Rig, name: &str, ms| -> BTreeSet<EntityId> {
        let events = [wear(rig, alice, name, ms), rig.tick(ms + 40)].concat();
        let mark = path(&format!("{name}_mark"));
        holders(&to(&events, 1), &mark).into_iter().collect()
    };
    let upper = found(&mut rig, "upper", 15_100);
    assert_eq!(upper, near.into());
    assert_eq!(found(&mut rig, "lower", 15_200), upper);
    assert!(!upper.contains(&own));

    // A trigger's fire on a mob its hit just killed drops its cube alone.
    let trigger = |name: &str, cooldown| Trigger {
        on_dealt: true,
        dealt_tag: "x".into(),
        cooldown,
        on_holder: false,
        ..hearing(applies(name))
    };
    let drop = PickupDrop {
        count: 1,
        item: path("whisper"),
        reach: 45.0,
        personal: true,
        ..PickupDrop::default()
    };
    let gain = EffectDetail::Fuel {
        kind: 9,
        amount: 1.0,
    };
    let heard = |name: &str, cooldown| EffectDetail::Trigger(trigger(name, cooldown));
    let prefabs = vec![
        effect(&path("t"), 0x12C, -1.0, &[], heard("drop", 0.45)),
        effect(&path("t2"), 0x12C, -1.0, &[], heard("s", 0.0)),
        effect(
            &path("drop"),
            0x1D4,
            f32::MIN,
            &[],
            EffectDetail::Drop(drop),
        ),
        bare(&path("s"), 10.0),
        effect(&path("gain"), 0x20C, 0.0, &[], gain),
        Prefab {
            path: path("whisper"),
            components: vec![0x1D8],
            pickup_effects: vec![path("gain")],
            ..Prefab::default()
        },
        Prefab {
            tags: vec!["x".into()],
            ..blast(BLAST, 3.0, 100)
        },
    ];
    let pool = FuelDef {
        max: 11.0,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let fuels = FuelDefs::from_defs([(9, pool)]);
    let mut rig = Rig::with_content(Vec::new(), prefabs, |content| content.with_fuels(fuels));
    // Her cooldowns run one second a second.
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    rig.join(2);
    let weak = MobSeed {
        ai: standing_mob().ai,
        search: 0.0,
        ..MobSeed::new("testmob", Data::builtin(), 30.0)
    };
    let (m1, m2) = (
        rig.mob_at(weak, 4.5, 0.5),
        rig.mob_at(standing_mob(), 4.5, 10.5),
    );
    rig.place(1, 0.5, 0.5);
    rig.place(2, -40.5, 0.5);
    wear(&mut rig, alice, "t", 0);
    wear(&mut rig, alice, "t2", 0);
    let (mut cubes, mut fuel, mut put) = (Vec::new(), Vec::new(), Vec::new());
    let mut m1_went = Vec::new();
    for ms in (40..=1_400).step_by(40) {
        // At M1, then twice where M2, which they provoke, stands.
        let blows = [(0, m1), (200, m2), (480, m2)];
        if let Some(&(at, mob)) = blows.iter().find(|blow| blow.0 + 40 == ms) {
            let place = rig.view().sim.at(mob, rig.at(at)).expect("placed");
            rig.spawn(EntitySpawn::new(BLAST, place, alice), at);
        }
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::LootSpawned(cube) => {
                    cubes.push((ms, cube.owner, [cube.at.x, cube.at.z]));
                }
                WorldEvent::FuelChanged {
                    entity,
                    kind: 9,
                    new,
                    ..
                } if *entity == alice => fuel.push((ms, *new)),
                WorldEvent::EffectAdded { holder, prefab, .. } if *prefab == path("s") => {
                    put.push((ms, *holder));
                }
                WorldEvent::MobHit {
                    mob, died: true, ..
                } if *mob == m1 => m1_went.push(ms),
                WorldEvent::MobRemoved { mob, .. } if *mob == m1 => m1_went.push(ms),
                _ => {}
            }
        }
    }
    // Killed at 40, its cube at the next tick's fire, while it is still placed (gone at 120 or
    // later); none for M2's hit within the 0.45 s, one past it.
    assert!(
        m1_went.len() == 2 && m1_went[0] == 40 && m1_went[1] > 80,
        "{m1_went:?}"
    );
    let at = |(ms, owner, [x, z]): (u64, EntityId, [f32; 2])| (ms, owner, [x, z] == [4.5, 0.5]);
    let cubes: Vec<_> = cubes.into_iter().map(at).collect();
    assert_eq!(cubes, [(80, alice, true), (560, alice, false)]);
    // S off the same hits goes on the live M2 alone.
    assert!(
        put.iter().all(|(_, holder)| *holder == m2) && put[0].0 == 280,
        "{put:?}"
    );
    let picked = fuel.iter().map(|(ms, new)| (*ms >= 80 + 527, *new));
    assert_eq!(picked.collect::<Vec<_>>(), [(true, 1.0), (true, 2.0)]);
}

/// The finders `prefab` holds: its 0x1B0, its gate's, a shaped hit's and a spawn place's.
fn finders_in(prefab: &Prefab) -> Vec<&Finder> {
    let own = match prefab.effect.as_ref().map(|effect| &effect.detail) {
        Some(EffectDetail::ShapedHit(hit)) => Some(&hit.finder),
        Some(EffectDetail::Spawn(spawn)) => spawn.target.as_deref().map(|place| &place.finder),
        _ => None,
    };
    let finders = prefab.finder.as_deref().into_iter();
    (finders.chain(prefab.gate_finder.as_deref()).chain(own)).collect()
}

// a Doubloon's turrets and its drop off a kill

/// A Doubloon's finder fuels its taker's own turrets alone, and a kill still drops one.
#[test]
fn a_doubloons_finder_fuels_its_takers_own_turrets_alone_and_a_kill_still_drops_one() {
    use libretrv_content::tables::{FuelDef, FuelDefs, FuelMode, HAS_COMPONENT, TagOwner};
    let path = |name: &str| prefab_key(&format!("abilities/test/pc1_{name}"));
    let mut wears = full_trigger(&path("t"), &path("drop"));
    if let Some(Component {
        detail: EffectDetail::Trigger(heard),
        ..
    }) = &mut wears.effect
    {
        (heard.on_healed, heard.health_share, heard.on_holder) = (false, 0.0, false);
        (heard.on_dealt, heard.dealt_tag, heard.cooldown) = (true, "x".into(), 1.0);
    }
    let drop = PickupDrop {
        count: 1,
        item: path("doubloon"),
        reach: 45.0,
        personal: true,
        ..PickupDrop::default()
    };
    let upgrade = |name: &str, component: &str| {
        let pulse = Pulse {
            applies: Applies {
                effect: path("fuel"),
                by_holder: true,
                ..Applies::default()
            },
            period: 600.0,
            ..still_pulse()
        };
        let filter = Filter::Class {
            name: HAS_COMPONENT.into(),
            tag: component.into(),
            owner: TagOwner::Searcher,
        };
        let finder = Finder {
            types: vec![44],
            filter,
            ..finder_of(10, 30.0, &[], NONE)
        };
        Prefab {
            finder: Some(Box::new(finder)),
            ..effect(&path(name), 0x108, 1.0, &[], EffectDetail::Pulse(pulse))
        }
    };
    let fuel = EffectDetail::Fuel {
        kind: 4,
        amount: 1.0,
    };
    let turret = |name: &str, components: &[u64]| Prefab {
        path: path(name),
        components: [&decoy().components[..], components].concat(),
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: Vec::new(),
        }),
        lifetime: None,
        ..decoy()
    };
    let prefabs = vec![
        wears,
        effect(
            &path("drop"),
            0x1D4,
            f32::MIN,
            &[],
            EffectDetail::Drop(drop),
        ),
        Prefab {
            path: path("doubloon"),
            components: vec![0x1D8],
            pickup_effects: vec![path("f")],
            ..Prefab::default()
        },
        upgrade("f", "fuelupgrade"),
        upgrade("unnamed", "nosuchname"),
        effect(&path("fuel"), 0x20C, 0.0, &[], fuel),
        turret("fuelled", &[0x20E]),
        turret("plain", &[]),
        Prefab {
            tags: vec!["x".into()],
            ..blast(BLAST, 3.0, 100)
        },
    ];
    let ready = Prefabs::from_prefabs(prefabs.clone());
    let unnamed = Readiness::of_chain(&path("unnamed"), &ready);
    assert!(Readiness::of_chain(&path("t"), &ready).chain_ready());
    assert_eq!(unnamed.unknown_classes, [HAS_COMPONENT]);
    let pool = FuelDef {
        max: 6.0,
        mode: FuelMode::Keep,
        rate: 0.0,
        flags: Vec::new(),
    };
    let fuels = FuelDefs::from_defs([(4, pool)]);
    let mut rig = Rig::with_content(Vec::new(), prefabs, |content| content.with_fuels(fuels));
    // Her cooldowns run one second a second.
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    let bob = rig.join(2);
    rig.place(1, 0.5, 0.5);
    rig.place(2, -40.5, 0.5);
    let weak = MobSeed {
        ai: standing_mob().ai,
        search: 0.0,
        ..MobSeed::new("testmob", Data::builtin(), 30.0)
    };
    let a = rig.mob_at(standing_mob(), 4.5, 0.5);
    let b = rig.mob_at(weak, 4.5, 10.5);
    let c = rig.mob_at(standing_mob(), -4.5, -10.5);
    let mut own = |name: &str, [x, z]: [f32; 2], owner| {
        let born = rig.spawn(EntitySpawn::new(&path(name), [x, GROUND, z], owner), 0);
        sown(&born)[0].entity
    };
    let m = own("fuelled", [2.5, 2.5], alice);
    let o = own("plain", [2.5, -2.5], alice);
    let n = own("fuelled", [-2.5, 2.5], bob);
    rig.outside(0, |instance, now| {
        let wears = (alice, alice, None);
        instance.sim.apply(wears, &path("t"), Via::Applier, now)
    });
    let (mut cubes, mut fuelled) = (Vec::new(), Vec::new());
    for ms in (40..=3_000).step_by(40) {
        let blows = [(0, a), (1_480, b), (1_960, c)];
        if let Some(&(at, mob)) = blows.iter().find(|blow| blow.0 + 40 == ms) {
            let place = rig.view().sim.at(mob, rig.at(at)).expect("placed");
            rig.spawn(EntitySpawn::new(BLAST, place, alice), at);
        }
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::LootSpawned(cube) => {
                    let placed = rig.view().sim.at(b, rig.at(ms)).is_some();
                    cubes.push((cube.owner, [cube.at.x, cube.at.z], placed));
                }
                WorldEvent::FuelChanged {
                    entity,
                    kind: 4,
                    new,
                    ..
                } => fuelled.push((*entity, *new)),
                _ => {}
            }
        }
    }
    assert_eq!(
        cubes,
        [(alice, [4.5, 0.5], true), (alice, [4.5, 10.5], true)]
    );
    assert_eq!(fuelled, [(m, 1.0), (m, 2.0)], "{o} {n}");
}

/// The install's `HasComponent` finders turn the Pirate Captain's Plunderbuss alone ready.
#[test]
fn the_doubloons_component_finders_read_and_turn_the_plunderbuss_alone_ready() {
    use libretrv_content::tables::{HAS_COMPONENT, TagOwner, finder_class};
    let Some(real) = installed() else {
        return;
    };
    let named = |prefab: &Prefab| -> Vec<(String, TagOwner)> {
        let nodes = finders_in(prefab)
            .into_iter()
            .flat_map(|f| f.filter.nodes());
        let named = nodes.filter_map(|node| match node {
            Filter::Class { name, tag, owner } if finder_class(name) == Some(HAS_COMPONENT) => {
                Some((tag.clone(), *owner))
            }
            _ => None,
        });
        named.collect()
    };
    let users: Vec<(&str, Vec<(String, TagOwner)>)> = (real.prefabs.iter())
        .map(|prefab| (prefab.path.as_str(), named(prefab)))
        .filter(|(_, names)| !names.is_empty())
        .collect();
    eprintln!("the HasComponent filters: {users:?}");
    let doubloon = |name: &str| format!("abilities/piratelord/doubloon_effect_{name}");
    let want = ["upgrade_turret_lifetime_spawner", "upgrade_turret_spawner"].map(doubloon);
    assert!(users.iter().map(|(path, _)| *path).eq(&want));
    let own = [("fuelupgrade".to_owned(), TagOwner::Searcher)];
    assert!(users.iter().all(|(_, names)| names == &own));
    // And First Mate, its gem's and the dead cannon2, whose turrets' hides run, and
    // Man o' War and its gem's, whose turrets throw. The turret's own throw is ready too, held
    // and as its brain's use, now that a mob's throw runs its slow (BrainThrow::runs_on_mob;
    // its 0x72 f10 is 0.5 in 103-457 and 103-475 alike, and a turret stands).
    let turned = turned_ready(&real, |reach| reach.iter().any(|p| !named(p).is_empty()));
    let items = [
        "cannon",
        "cannon2",
        "cannon_bomb",
        "man_o_war",
        "man_o_war_bomb",
        "man_o_war_effect_turret_shoot",
        "passive_spawndoubloon",
    ];
    assert_eq!(
        turned.uses,
        items.map(|item| format!("abilities/piratelord/{item}"))
    );
    let shoot = "abilities/piratelord/man_o_war_effect_turret_shoot";
    assert_eq!(turned.brain, [shoot]);
    assert!(turned.own.is_empty());
}

// one removal time, a minion's hide, the PvP and PvE-only effects

/// Each 0x220 sets the removal anew, a 0x216 minion hides from birth, and PvP picks spawns.
#[test]
fn every_0x220_sets_the_removal_anew_a_minion_hides_from_birth_and_pvp_picks_its_spawns() {
    use libretrv_content::tables::{HOLDER_HIDE_COMPONENT, HolderHide};
    let path = |name: &str| prefab_key(&format!("abilities/test/pc2_{name}"));
    let removal = |name: &str, seconds| Prefab {
        path: path(name),
        components: vec![0x220],
        sets_removal: Some(seconds),
        ..Prefab::default()
    };
    let minion = |name: &str, life| Prefab {
        path: path(name),
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: Vec::new(),
        }),
        lifetime: Some(life),
        ..decoy()
    };
    let hider = Prefab {
        components: [&decoy().components[..], &[HOLDER_HIDE_COMPONENT, 0x162]].concat(),
        holder_hide: Some(HolderHide {
            hide: SlotHide {
                slot: 28,
                reason: 1,
                hides: true,
            },
            owners: true,
        }),
        area_cap: Some(AreaCap {
            count: 1,
            radius: 60.5,
            same_owner: true,
            tag: String::new(),
            raised: Vec::new(),
        }),
        ..minion("h", 5.0)
    };
    let mut pve = spawner(&path("pve"), &path("pve_blast"), &[]);
    let mut pvp = spawner(&path("pvp"), &path("pvp_blast"), &[]);
    if let (Some(pve), Some(pvp)) = (&mut pve.effect, &mut pvp.effect) {
        pve.base.world_check = false;
        if let EffectDetail::Spawn(spawn) = &mut pvp.detail {
            spawn.flags[5] = true;
        }
    }
    let turret = Prefab {
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: vec![path("pve"), path("pvp")],
        }),
        ..minion("t", 1.0)
    };
    let prefabs = vec![
        removal("r8", 8.0),
        removal("r05", 0.5),
        minion("m", 10.0),
        minion("n", 20.0),
        hider,
        spawner(&path("sows"), &path("h"), &[]),
        turret,
        pve,
        pvp,
        blast(&path("pve_blast"), 1.0, 1),
        blast(&path("pvp_blast"), 1.0, 1),
    ];
    let ready = Prefabs::from_prefabs(prefabs.clone());
    assert!(Readiness::of_chain(&path("sows"), &ready).chain_ready());
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let own = |rig: &mut Rig, name: &str, x: f32, ms| {
        let born = rig.spawn(EntitySpawn::new(&path(name), [x, GROUND, 4.5], alice), ms);
        let id = sown(&born).first().map(|view| view.entity);
        (id, born)
    };
    let hidden = |events: &[Outgoing]| -> Vec<i64> {
        (to(events, 2).into_iter())
            .filter_map(|event| match *event {
                WorldEvent::SlotHidden {
                    player,
                    slot: 28,
                    mask,
                } if player == alice => Some(mask),
                _ => None,
            })
            .collect()
    };
    let (m, _) = own(&mut rig, "m", 2.5, 0);
    let (n, _) = own(&mut rig, "n", 4.5, 0);
    let (h, born) = own(&mut rig, "h", -2.5, 0);
    assert_eq!(hidden(&born), [1]);
    let (_, again) = own(&mut rig, "h", -4.5, 1_000);
    assert_eq!(hidden(&again), [1, 1], "{again:?}");
    assert!(gone(&again).iter().any(|(id, _)| Some(*id) == h));
    let removes = |rig: &mut Rig, holder: Option<EntityId>, name: &str, ms| {
        let holder = holder.expect("born");
        rig.outside(ms, |instance, now| {
            instance
                .sim
                .apply((holder, alice, None), &path(name), Via::Applier, now)
        });
    };
    removes(&mut rig, m, "r8", 1_000);
    removes(&mut rig, m, "r8", 6_000);
    let (mut went, mut cleared) = (BTreeMap::new(), Vec::new());
    for ms in (40..=14_200).step_by(40) {
        if ms == 12_000 {
            removes(&mut rig, n, "r8", ms);
        }
        if ms == 13_000 {
            removes(&mut rig, n, "r05", ms);
        }
        let ticked = rig.tick(ms);
        for (id, _) in gone(&ticked) {
            went.insert(id, ms);
        }
        cleared.extend(hidden(&ticked).into_iter().map(|mask| (ms, mask)));
    }
    assert_eq!(
        (went.get(&m.unwrap()), went.get(&n.unwrap())),
        (Some(&14_040), Some(&13_520))
    );
    assert_eq!(cleared, [(6_040, 0)]);
    // A turret's two spawns in a PvE world, then with PvP on.
    let (_, pve_born) = own(&mut rig, "t", 0.5, 14_200);
    rig.outside(14_200, |instance, _| instance.set_pvp(true));
    let (_, pvp_born) = own(&mut rig, "t", 0.5, 14_240);
    let blasts = |events: &[Outgoing]| {
        (
            births(events, &path("pve_blast")),
            births(events, &path("pvp_blast")),
        )
    };
    assert_eq!((blasts(&pve_born), blasts(&pvp_born)), ((1, 0), (0, 1)));
}

// a player's turret throws its own

/// A player's turret throws its own shell on its action time, as a mob throws.
#[test]
fn a_players_turret_throws_its_own_shell_as_a_mob_throws_on_its_action_time() {
    use libretrv_content::tables::{BRAIN_USE_COMPONENT, BrainThrow, THROW_BONE, THROW_EVENTS};
    let path = |name: &str| prefab_key(&format!("abilities/test/pc3_{name}"));
    let mut wears = full_trigger(&path("t"), &path("heard"));
    if let Some(Component {
        detail: EffectDetail::Trigger(heard),
        ..
    }) = &mut wears.effect
    {
        (heard.on_healed, heard.health_share) = (false, 0.0);
        (heard.on_dealt, heard.dealt_tag) = (true, "x".into());
    }
    let thrower = Thrower {
        bullet: path("shell"),
        speed: 30.0,
        gravity: -36.0,
        consumes: false,
        slow: 0.5,
        cost: 0.0,
        predicted: true,
        cooldown: 0.0,
        fuel: 0.0,
        field_22: false,
        masks: [Vec::new(), Vec::new()],
        charges: 1,
        charge: None,
    };
    let shoot = Prefab {
        path: path("shoot"),
        components: vec![THROWER_USE, BRAIN_USE_COMPONENT],
        brain_use: Some("Throw".into()),
        throws: Some(String::new()),
        thrower: Some(Box::new(BrainThrow {
            thrower,
            state: "throw".into(),
            unknown: false,
            lead: 1.0,
            arc: 0,
        })),
        ..Prefab::default()
    };
    let mut shell = icicle();
    shell.path = path("shell");
    if let Some(spawner) = &mut shell.spawner {
        spawner.prefab = path("blast");
    }
    let mut stats = vec![0.0; STAT_COUNT];
    for stat in [2, 11, 12, 24, 27] {
        stats[stat] = 1.0;
    }
    let turret = Prefab {
        path: path("turret"),
        components: vec![0x02, 0x0E, 0x16, 0x2E, 0x56, 0x142, 0xDE],
        stats: Some(stats),
        slots: Some(1),
        behaviour: Some(Behaviour {
            class: "turret".into(),
            reach: 12.0,
            give_up: 2.0,
            ..Behaviour::DEFAULT
        }),
        action_time: Some(1.0),
        sequences: vec![Sequence {
            abilities: vec![path("shoot")],
            weight: 1,
            condition: None,
        }],
        lifetime: Some(10.0),
        at_spawn: None,
        ..decoy()
    };
    let prefabs = vec![
        wears,
        bare(&path("heard"), 1.0),
        shoot,
        shell,
        Prefab {
            tags: vec!["x".into()],
            ..blast(&path("blast"), 4.5, 100)
        },
        turret,
    ];
    let ready = Prefabs::from_prefabs(prefabs.clone());
    assert!(Readiness::of_chain(&path("turret"), &ready).chain_ready());
    let clip = Clip {
        duration: 2.0,
        keys: [(0.3, THROW_EVENTS[0]), (0.6, THROW_EVENTS[1])]
            .map(|(at, key)| (at, key.to_owned()))
            .into(),
        ..Clip::default()
    };
    let bone = SwingSample {
        time: 0.0,
        position: [0.0, 1.5, 0.0],
        orientation: [0.0, 0.0, 0.0, 1.0],
    };
    let mut rig = Rig::with_content(Vec::new(), prefabs, |mut content| {
        let state = (
            (path("turret"), "throw".to_owned()),
            KeyTimes { clips: vec![clip] },
        );
        let keys: libretrv_content::tables::CreatureKeys = [state].into_iter().collect();
        content.keys = keys.with_rest(&path("turret"), THROW_BONE, bone);
        content
    });
    let (alice, _) = (rig.join(1), rig.join(2));
    let a = rig.mob_at(still_mob(), 10.5, 0.5);
    rig.place(1, 0.5, -30.5);
    rig.place(2, 30.5, -30.5);
    let born = rig.spawn(
        EntitySpawn::new(&path("turret"), [0.5, GROUND, 0.5], alice),
        0,
    );
    let r = sown(&born)[0].entity;
    rig.outside(0, |instance, now| {
        let wears = (alice, alice, None);
        instance.sim.apply(wears, &path("t"), Via::Applier, now)
    });
    let (mut did, mut shells) = (Vec::new(), Vec::new());
    for ms in (20..=2_400).step_by(20) {
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::MinionUsed { minion, .. } if *minion == r => did.push((ms, "use")),
                WorldEvent::BulletFired {
                    bullet,
                    owner,
                    origin,
                    velocity,
                    ..
                } if *owner == r => {
                    did.push((ms, "shell"));
                    shells.push((
                        *bullet,
                        *origin,
                        velocity.iter().map(|v| v * v).sum::<f32>(),
                    ));
                }
                WorldEvent::AbilityEntityGone { entity, position }
                    if shells.iter().any(|(shell, ..)| shell == entity) =>
                {
                    let (dx, dz) = (position[0] - 10.5, position[2] - 0.5);
                    assert!(dx.hypot(dz) < 1.0, "{position:?}");
                    did.push((ms, "down"));
                }
                WorldEvent::MobHit { mob, owner, .. } if *mob == a && *owner == Some(alice) => {
                    did.push((ms, "hit"));
                }
                WorldEvent::EffectAdded {
                    holder, component, ..
                } if *holder == alice && *component == 0x1D2 => did.push((ms, "heard")),
                _ => {}
            }
        }
    }
    let at = |what: &str| -> Vec<u64> {
        let at = did.iter().filter(|(_, did)| *did == what);
        at.map(|(ms, _)| *ms).collect()
    };
    let [first, second] = at("use")[..2] else {
        panic!("{did:?}");
    };
    assert_eq!(second - first, 1_000, "{did:?}");
    assert_eq!(at("shell")[..2], [first + 300, second + 300], "{did:?}");
    for (_, origin, speed) in &shells[..2] {
        assert!(near(origin[0], 0.5) && near(origin[1], GROUND + 1.5) && near(origin[2], 0.5));
        assert!((speed.sqrt() - 30.0).abs() < 1e-2, "{shells:?}");
    }
    assert!(at("down").len() >= 2 && at("hit").len() >= 2, "{did:?}");
    assert!(at("heard").first() >= at("hit").first(), "{did:?}");
}

/// A turret's shells and shots, led, meet a walking mob's box centre where it will be.
#[test]
fn a_turrets_shells_and_shots_meet_a_walking_mobs_box_centre_where_it_will_be() {
    use libretrv_content::tables::{BRAIN_USE_COMPONENT, BrainThrow, THROW_BONE, THROW_EVENTS};
    let path = |name: &str| prefab_key(&format!("abilities/test/gl9_{name}"));
    let UseKind::Thrower(mut thrower) = thrower_of(30.0, -36.0).kind else {
        unreachable!()
    };
    thrower.bullet = path("shell");
    let throw = Prefab {
        path: path("throw"),
        components: vec![THROWER_USE, BRAIN_USE_COMPONENT],
        brain_use: Some("Throw".into()),
        throws: Some(String::new()),
        thrower: Some(Box::new(BrainThrow {
            thrower,
            state: "throw".into(),
            unknown: false,
            lead: 1.0,
            arc: 0,
        })),
        ..Prefab::default()
    };
    let UseKind::Shooter(shooter) = shooter(25.0, 1.0).kind else {
        unreachable!()
    };
    let shoot = Prefab {
        path: path("shoot"),
        components: vec![0xBA],
        shooter: Some(Box::new(Shooter {
            lead: 1.0,
            ..shooter
        })),
        ..Prefab::default()
    };
    let mut stats = vec![0.0; STAT_COUNT];
    for stat in [2, 11, 12, 24, 27] {
        stats[stat] = 1.0;
    }
    let turret = |name: &str, ability: &str| Prefab {
        path: path(name),
        components: vec![0x02, 0x0E, 0x16, 0x2E, 0x56, 0x142, 0xDE],
        stats: Some(stats.clone()),
        slots: Some(1),
        behaviour: Some(Behaviour {
            class: "turret".into(),
            reach: 12.0,
            give_up: 2.0,
            ..Behaviour::DEFAULT
        }),
        action_time: Some(0.25),
        sequences: vec![Sequence {
            abilities: vec![path(ability)],
            weight: 1,
            condition: None,
        }],
        lifetime: Some(10.0),
        at_spawn: None,
        ..decoy()
    };
    let mut shell = icicle();
    (shell.path, shell.spawner) = (path("shell"), None);
    let (r, g) = (turret("r", "throw"), turret("g", "shoot"));
    let prefabs = vec![throw, shoot, shell, bullet(0.3, ""), r, g];
    let clip = Clip {
        duration: 0.2,
        keys: [(0.05, THROW_EVENTS[0]), (0.1, THROW_EVENTS[1])]
            .map(|(at, key)| (at, key.to_owned()))
            .into(),
        ..Clip::default()
    };
    let bone = SwingSample {
        time: 0.0,
        position: [0.0, 1.5, 0.0],
        orientation: [0.0, 0.0, 0.0, 1.0],
    };
    let shots = ShotTimes {
        duration: 0.2,
        interruptible: None,
        shots: vec![ShotEvent {
            time: 0.05,
            origin: [0.0, 1.0, 0.0],
        }],
        sides: false,
    };
    let mut rig = Rig::with_content(Vec::new(), prefabs, |mut content| {
        let state = ((path("r"), "throw".into()), KeyTimes { clips: vec![clip] });
        let keys: libretrv_content::tables::CreatureKeys = [state].into_iter().collect();
        content.keys = keys.with_rest(&path("r"), THROW_BONE, bone);
        content.shots = [((path("g"), path("shoot")), shots)].into_iter().collect();
        content
    });
    let (alice, _) = (rig.join(1), rig.join(2));
    let mut walker = MobSeed::new("testmob", Data::builtin(), 1e9);
    walker.ai = walker.ai.chasing_at(4.0);
    let a = rig.mob_at(walker, 10.5, -5.5);
    // A chases Bob across R's and G's line; Alice stands beyond its aggro.
    rig.place(1, 0.5, -30.5);
    rig.place(2, 10.5, 7.5);
    let mut own = |name: &str, z: f32| {
        let spawn = EntitySpawn::new(&path(name), [0.5, GROUND, z], alice);
        sown(&rig.spawn(spawn, 0))[0].entity
    };
    let (r, g) = (own("r", 0.5), own("g", -1.5));
    let (mut moves, mut fired) = (Vec::new(), Vec::new());
    for ms in (20..=3_000).step_by(20) {
        for event in to(&rig.tick(ms), 1) {
            if let WorldEvent::MobMoved {
                mob,
                position,
                velocity,
                ..
            } = *event
                && mob == a
            {
                moves.push((ms, position, velocity));
            }
            if let WorldEvent::BulletFired {
                owner,
                origin,
                velocity,
                ..
            } = *event
            {
                fired.push((ms, owner, origin, velocity));
            }
        }
    }
    // How near a flight from `o` at `v` under `fall` comes to A's box centre carried on from `ms`.
    let nearest = |ms: u64, o: [f32; 3], v: [f32; 3], fall: f32| {
        let last = moves.iter().rev().find(|(at, ..)| *at <= ms);
        let (at, p, va) = *last.expect("A moves");
        let since = (ms - at) as f32 / 1_000.0;
        let rise = crate::mobs::MOB_BOUNDS[1] / 2.0;
        let flight = (1..=360).map(|n| n as f32 / 120.0).map(|t| {
            let shell = |k: usize| o[k] + v[k] * t + if k == 1 { fall * t * t / 2.0 } else { 0.0 };
            let mob = |k: usize| p[k] + va[k] * (since + t) + if k == 1 { rise } else { 0.0 };
            (shell(1) >= GROUND).then(|| (0..3).map(|k| (shell(k) - mob(k)).powi(2)).sum::<f32>())
        });
        let nearest = flight.map_while(|away| away).fold(f32::MAX, f32::min);
        (nearest.sqrt(), va[0].hypot(va[2]))
    };
    // Those from once A sets off.
    fired.retain(|shot| shot.0 > moves[0].0);
    let shells: Vec<_> = fired.iter().filter(|shot| shot.1 == r).take(8).collect();
    assert_eq!(shells.len(), 8, "{fired:?}");
    let mut rises = Vec::new();
    for &&(ms, _, origin, velocity) in &shells {
        let (away, pace) = nearest(ms, origin, velocity, -36.0);
        let rise = (velocity[1].atan2(velocity[0].hypot(velocity[2]))).to_degrees();
        eprintln!("shell at {ms} ms, rising {rise:.1}°, {away:.2} from A walking {pace:.2}");
        assert!(away < 2f32.sqrt() && (pace - 4.0).abs() < 0.1, "{moves:?}");
        rises.push(rise);
    }
    assert!(rises.iter().any(|&rise| rise > 45.0) && rises.iter().any(|&rise| rise < 20.0));
    let volley = fired.iter().find(|shot| shot.1 == g).expect("G shoots");
    let (away, pace) = nearest(volley.0, volley.2, volley.3, 0.0);
    assert!(away < 0.3 && pace > 3.9, "{away} {pace} {volley:?}");
}

// a player's minion sheds its parts

/// A player's minion sheds its 0x1B2 parts as its health falls and all at its death.
#[test]
fn a_players_minion_sheds_its_parts_as_its_health_falls_and_all_at_its_death() {
    use libretrv_content::tables::{Drain, PartEntry};
    let path = |name: &str| prefab_key(&format!("abilities/test/pc4_{name}"));
    let part = |share: f32| PartEntry {
        attach: format!("part_{share}"),
        share,
        sound: String::new(),
        piece: None,
    };
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 3.0;
    let decoy = Prefab {
        path: path("d"),
        components: vec![0x02, 0x0A, 0x0E, 0x2E, 0x56, 0x140, 0x142, 0x1B2, 0xDE],
        stats: Some(stats),
        at_spawn: Some(AtSpawn::default()),
        lifetime: Some(10.0),
        parts: vec![part(0.9), part(0.5), part(0.2)],
        pieces: 3,
        ..decoy()
    };
    let drain = Drain {
        health: 1,
        ..Drain::default()
    };
    let drain = effect(&path("drain"), 0x25E, 0.1, &[], EffectDetail::Drain(drain));
    let prefabs = vec![decoy, drain];
    let ready = Prefabs::from_prefabs(prefabs.clone());
    assert!(Readiness::of_chain(&path("d"), &ready).chain_ready());
    let mut rig = Rig::new(Vec::new(), prefabs);
    let alice = rig.join(1);
    let born = rig.spawn(EntitySpawn::new(&path("d"), [0.5, GROUND, 0.5], alice), 0);
    let d = sown(&born)[0].entity;
    let mut lost = Vec::new();
    for ms in (40..=3_200).step_by(40) {
        if ms == 1_200 {
            rig.join(2);
        }
        let mut events = rig.tick(ms);
        if ms % 1_000 == 0 {
            events.extend(rig.outside(ms, |instance, now| {
                let drains = (d, NO_CASTER, None);
                instance.apply_effect(drains, &path("drain"), Via::Applier, now)
            }));
        }
        for (session, event) in [1, 2]
            .into_iter()
            .flat_map(|n| to(&events, n).into_iter().map(move |e| (n, e)))
        {
            if let WorldEvent::MobPartsLost {
                mob, parts, now, ..
            } = event
                && *mob == d
            {
                let lost_now: Vec<usize> = parts.iter().map(|(index, _)| *index).collect();
                lost.push((ms, session, lost_now, *now));
            }
        }
    }
    let want = [
        (1_040, 1, vec![0], true),
        (2_040, 1, vec![1], true),
        (3_040, 1, vec![2], true),
    ];
    assert_eq!(lost, want);
}

// a lure takes its mobs' hits, within every minion's clamp

/// A lure takes its mobs' hits within its clamp, and one clamped to 0 is told to no one.
#[test]
fn a_lure_takes_its_mobs_hits_within_its_clamp_and_one_clamped_to_0_is_told_to_no_one() {
    use libretrv_content::tables::{HitClamp, REDIRECT_AGGRO_EFFECT};
    let path = |name: &str| prefab_key(&format!("abilities/test/pc5_{name}"));
    let mut dies = full_trigger(&format!("{}#0", path("d")), &path("x"));
    if let Some(EffectDetail::Trigger(trigger)) = dies.effect.as_mut().map(|e| &mut e.detail) {
        (trigger.on_healed, trigger.health_share, trigger.on_death) = (false, 0.0, true);
    }
    let dies = InlineEffect {
        class: "combateventeffectspawner".into(),
        effects: Vec::new(),
        prefab: Some(Box::new(dies)),
    };
    let lure = InlineEffect {
        class: REDIRECT_AGGRO_EFFECT.into(),
        effects: Vec::new(),
        prefab: None,
    };
    let minion = |name: &str, (health, most, least), hittable, inline: Vec<InlineEffect>| {
        let mut stats = vec![0.0; STAT_COUNT];
        stats[2] = health;
        stats[crate::combat::INCOMING_DAMAGE] = 1.0;
        Prefab {
            path: path(name),
            hittable,
            stats: Some(stats),
            clamp: Some(HitClamp {
                share: -1.0,
                most,
                least,
            }),
            at_spawn: Some(AtSpawn {
                inline,
                effects: Vec::new(),
            }),
            lifetime: Some(10.0),
            ..decoy()
        }
    };
    let prefabs = vec![
        minion("d", (3.0, 1, 0), false, vec![dies, lure.clone()]),
        minion("k", (200.0, 10, 10), true, Vec::new()),
        minion("z", (6.0, 0, 0), false, vec![lure]),
        spawner(&path("x"), &path("boom"), &[]),
        blast(&path("boom"), 3.0, 10),
    ];
    let seed = testmob();
    let swing = DamageInfo {
        flat: 500,
        health_share: 0.0,
        ..seed.swing
    };
    let seed = MobSeed { swing, ..seed };
    // A's hits on Alice's minion `name` born beside it, as (ms, amount, health after, died),
    // whether A chased it, the hits on A, the blasts born and when the minion went, to 10.2 s.
    let fight = |name: &str, with_mob: bool| {
        let mut rig = Rig::new(Vec::new(), prefabs.clone());
        let alice = rig.join(1);
        rig.join(2);
        let a = with_mob.then(|| rig.mob_at(seed.clone(), 2.5, 0.5));
        rig.place(1, -40.5, 0.5);
        rig.place(2, -40.5, 6.5);
        let born = rig.spawn(EntitySpawn::new(&path(name), [0.5, GROUND, 0.5], alice), 0);
        let id = sown(&born)[0].entity;
        let (mut hits, mut chased, mut on_a) = (Vec::new(), false, 0);
        let (mut blasts, mut gone) = (0, None);
        for ms in (40..=10_200).step_by(40) {
            for event in to(&rig.tick(ms), 1) {
                match event {
                    WorldEvent::MobHit {
                        mob,
                        amount,
                        health_after,
                        died,
                        ..
                    } if *mob == id => hits.push((ms, *amount, *health_after, *died)),
                    WorldEvent::MobHit { mob, .. } if Some(*mob) == a => on_a += 1,
                    WorldEvent::MobState {
                        state: MobState::Chase { target },
                        ..
                    } if *target == id => chased = true,
                    WorldEvent::AbilityEntitySpawned(_) => blasts += 1,
                    WorldEvent::AbilityEntityGone { entity, .. } if *entity == id => {
                        gone = gone.or(Some(ms));
                    }
                    _ => {}
                }
            }
        }
        (hits, chased, on_a, blasts, gone)
    };
    let (d, chased, on_a, blasts, _) = fight("d", true);
    let told: Vec<(f64, f64, bool)> = d
        .iter()
        .map(|&(_, amount, after, died)| (amount, after, died))
        .collect();
    assert_eq!(
        told,
        [(1.0, 2.0, false), (1.0, 1.0, false), (1.0, 0.0, true)],
        "{d:?}"
    );
    assert!(chased);
    // X's blast, born at D's death, hits A, and nothing else did.
    assert_eq!((on_a, blasts), (1, 1), "{d:?}");
    let (k, ..) = fight("k", true);
    assert_eq!(
        k.first().map(|&(_, amount, after, _)| (amount, after)),
        Some((10.0, 190.0))
    );
    let (z, chased, ..) = fight("z", true);
    assert!(chased && z.is_empty(), "{z:?}");
    let (alone, _, _, blasts, gone) = fight("d", false);
    assert!(alone.is_empty() && blasts == 0, "{alone:?}");
    assert!(
        gone.is_some_and(|ms| (10_000..=10_080).contains(&ms)),
        "{gone:?}"
    );
}

// a player's arcs and a spawn's listed mods

/// A player's `Arc` fans its spawns, and a listed mod goes on only while its owner meets it.
#[test]
fn a_players_arc_fans_its_spawns_and_a_listed_mod_goes_on_if_their_owner_meets_it() {
    use crate::mobs::sheet::MOVEMENT_SPEED;
    use libretrv_content::tables::ArcPlace;
    let path = |name: &str| prefab_key(&format!("abilities/test/sh3_{name}"));
    let stats = |name: &str, stat: usize, amount| {
        let modifier = Modifier {
            stat: stat as i64,
            op: 1,
            amount,
            ..cast_slow()
        };
        let stats = StatEffect {
            modifiers: vec![modifier],
            holder_is_source: false,
        };
        effect(&path(name), 0x110, -1.0, &[], EffectDetail::Stats(stats))
    };
    let listing = |name: &str, effects: Vec<String>| {
        let list = ApplyEffects {
            effects,
            held: false,
            ..ApplyEffects::default()
        };
        effect(&path(name), 0x5C, f32::MIN, &[], EffectDetail::Apply(list))
    };
    let arc = |span, start, radius| ArcPlace {
        radius,
        launch: [0.0; 3],
        offset: [0.0; 3],
        span,
        start,
    };
    let (fan, round) = (arc(45.0, -22.5, 0.0), arc(360.0, 0.0, 1.0));
    let spawner = |name: &str, arc, (spawn, count), mods: &[&str]| {
        let spawn = EffectDetail::Spawn(SpawnPrefabs {
            place: "Arc".to_owned(),
            arc: Some(arc),
            prefabs: vec![path(spawn); count],
            stats: vec![PHYSICAL_DAMAGE as i64],
            field_14: mods.iter().map(|name| path(name)).collect(),
            flags: [true, true, true, false, false, false],
            ..SpawnPrefabs::default()
        });
        effect(&path(name), 0x11A, f32::MIN, &[], spawn)
    };
    let needs = Requirements {
        conditions: vec![Condition::Tags(vec!["t".into()])],
        of_controller: true,
    };
    let walker = Prefab {
        path: path("walker"),
        lifetime: Some(30.0),
        ..chicken()
    };
    let peck = &chicken().sequences[0].abilities[0];
    let sphere = MeleeShape::Sphere { radius: 1.0 };
    let peck = Prefab {
        brain_use: Some("AreaPhysics".into()),
        ..brain_swing(peck, DamageInfo::DEFAULT, sphere, 0.0)
    };
    let prefabs = vec![
        spawner("fan", fan, ("walker", 3), &["flask", "apply"]),
        spawner("one", fan, ("walker", 1), &[]),
        spawner("nova", round, ("bullet", 6), &[]),
        spawner("bad", fan, ("walker", 1), &["hurts"]),
        stats("flask", OUTGOING_DAMAGE, 2.0),
        listing("apply", vec![path("speed")]),
        Prefab {
            requirements: Some(needs),
            ..stats("speed", MOVEMENT_SPEED, 110.0)
        },
        listing("hurts", vec![prefab_key(BURN)]),
        burn(1.0, hit(0, "")),
        Prefab {
            tags: vec!["t".into()],
            ..bare(&path("tag"), -1.0)
        },
        Prefab {
            path: path("bullet"),
            lifetime: Some(1.0),
            ..Prefab::default()
        },
        walker,
        peck,
    ];
    let bad = AbilityUse {
        path: path("bad_cast"),
        ..item_burst(&path("bad"))
    };
    let mut rig = Rig::new(vec![item_burst(&path("fan")), bad], prefabs);
    let uses = &rig.view().content().abilities;
    assert!(uses.engine_ready(BURST) && !uses.engine_ready(&path("bad_cast")));
    let alice = rig.join(1);
    let theta = 0.5f32;
    let facing = Rotation {
        yaw: theta,
        pitch: 0.0,
    };
    let here = Position::new(0.5, GROUND, 0.5);
    rig.registry
        .move_player(SessionId(1), here, facing, [0.0; 3])
        .unwrap();
    let cast = |rig: &mut Rig, name: &str, ms| {
        let name = path(name);
        rig.outside(ms, |instance, now| {
            instance.apply_effect((alice, alice, None), &name, Via::Applier, now)
        })
    };
    // Each walker's yaw off hers, in degrees, and the stats its birth's sheet takes.
    let fanned = |told: &[Outgoing]| -> Vec<(i32, Vec<i64>)> {
        let sheets: BTreeMap<EntityId, Vec<i64>> = (to(told, 1).into_iter())
            .filter_map(|event| match event {
                WorldEvent::MobSheetChanged { mob, change } => {
                    let added = change.added.iter().map(|(_, entry)| entry.modifier.stat);
                    Some((*mob, added.collect()))
                }
                _ => None,
            })
            .collect();
        (sown(told).into_iter())
            .map(|view| {
                assert!(near(view.position[0], 0.5) && near(view.position[2], 0.5));
                let off = (view.yaw.expect("faced") - theta).to_degrees();
                let sheet = sheets.get(&view.entity).cloned().unwrap_or_default();
                ((off * 10.0).round() as i32, sheet)
            })
            .collect()
    };
    let flask = vec![OUTGOING_DAMAGE as i64];
    let first = cast(&mut rig, "fan", 10);
    let first = fanned(&first);
    assert_eq!(
        first,
        [(-225, flask.clone()), (0, flask.clone()), (225, flask)]
    );
    cast(&mut rig, "tag", 50);
    let both = vec![OUTGOING_DAMAGE as i64, MOVEMENT_SPEED as i64];
    let again = cast(&mut rig, "fan", 90);
    assert_eq!(
        fanned(&again),
        [(-225, both.clone()), (0, both.clone()), (225, both)]
    );
    let one = cast(&mut rig, "one", 130);
    assert_eq!(fanned(&one), [(-225, Vec::new())]);
    let nova = cast(&mut rig, "nova", 170);
    let ways: Vec<i32> = (born(&nova).into_iter())
        .map(|view| {
            let (dx, dz) = (view.position[0] - 0.5, view.position[2] - 0.5);
            assert!(near(dx.hypot(dz), 1.0), "{view:?}");
            let way = (dx.atan2(dz) - theta).to_degrees().rem_euclid(360.0);
            (way.round() as i32) % 360
        })
        .collect();
    assert_eq!(ways, [0, 72, 144, 216, 288, 0]);
}

// a walker's finder-gated self-cast, a minion's own hit

/// A `minionMelee` whose self-cast behind a `finder` gate of `gate` kills it and blows it up: the
/// rig, the walker and, with `foe`, a mob.
fn seeking_walker(foe: bool, life: f64, gate: f32) -> (Rig, EntityId, Option<EntityId>) {
    let path = |name: &str| prefab_key(&format!("abilities/test/sh4_{name}"));
    let UseKind::SelfCast(cast) = item_burst(&path("kill")).kind else {
        unreachable!("a self-cast");
    };
    let gate = Finder {
        source: "chunk".into(),
        ..finder_of(1, gate, &[HOSTILE_VALID_TARGET], "random")
    };
    let explode = Prefab {
        path: path("explode"),
        components: vec![SELF_CAST_USE, 0x11E],
        self_cast: Some(Box::new(cast)),
        brain_use: Some("finder".into()),
        gate_finder: Some(Box::new(gate)),
        ..Prefab::default()
    };
    let all = DamageParameters {
        hit: DamageInfo {
            health_share: 1.0,
            ..DamageInfo::DEFAULT
        },
        ..hit(0, "")
    };
    let kill = Prefab {
        path: path("kill"),
        ..burn(0.5, all)
    };
    let mut dying = full_trigger(&path("dying"), &path("blow"));
    if let Some(Component {
        detail: EffectDetail::Trigger(trigger),
        ..
    }) = &mut dying.effect
    {
        (trigger.on_healed, trigger.health_share, trigger.on_death) = (false, 0.0, true);
    }
    let base = chicken();
    // It takes its hits whole, as the seekers' 0x0E.
    let mut stats = base.stats.clone().expect("stats");
    stats[crate::combat::INCOMING_DAMAGE] = 1.0;
    let creature = Prefab {
        components: [base.components.as_slice(), &[0x140]].concat(),
        stats: Some(stats),
        behaviour: Some(Behaviour {
            class: "minionMelee".into(),
            reach: 2.0,
            give_up: 5.0,
            follow: 1.0,
            ..Behaviour::DEFAULT
        }),
        search: Some(100.0),
        // The seekers' 0x56 f22: it takes a foe it can walk to.
        walks_to: true,
        action_time: Some(1.0),
        sequences: vec![brain_sequence(&[&path("explode")], 1)],
        at_spawn: Some(AtSpawn {
            inline: Vec::new(),
            effects: vec![path("dying")],
        }),
        ..base
    };
    let ring = still_ring(1.0);
    let more = vec![
        explode,
        kill,
        dying,
        spawner(&path("blow"), &path("blast"), &[]),
        blast(&path("blast"), 1.75, 10),
    ];
    let (mut rig, alice) = wearing_ring((ring, 1), (creature, life), (&[], more));
    assert!(rig.view().content().abilities.engine_ready(CHARM));
    rig.join(2);
    rig.place(1, 0.5, 0.5);
    let mob = foe.then(|| rig.mob_at(standing_mob(), 8.5, 0.5));
    let told = ring_key(&mut rig, alice, 10);
    (rig, sown(&told)[0].entity, mob)
}

/// A seeker takes the mob it can walk to over a nearer one boxed in.
#[test]
fn a_seeker_takes_the_mob_it_can_walk_to_over_a_nearer_one_boxed_in() {
    let (mut rig, _, _) = seeking_walker(false, 15.0, 3.0);
    let boxed = rig.mob_at(standing_mob(), 5.5, 0.5);
    let open = rig.mob_at(standing_mob(), 0.5, 9.5);
    let y = GROUND as i32;
    let walls = [[4, 0], [6, 0], [5, -1], [5, 1]].into_iter();
    let walls = walls.flat_map(|[x, z]| [[x, y, z], [x, y + 1, z]]);
    rig.wall(&walls.chain([[5, y + 2, 0]]).collect::<Vec<_>>());
    let hit: Vec<EntityId> = (1..150u64)
        .flat_map(|tick| mobs_hit(&rig.tick(10 + tick * 40)))
        .collect();
    assert!(hit.contains(&open) && !hit.contains(&boxed), "{hit:?}");
}

/// A seeker walks its path round a wall (FACT `FUN_1406130a0`) until its gate finds the mob behind
/// it.
#[test]
fn a_seeker_walks_round_a_wall_to_the_mob_behind_it() {
    let (mut rig, _, mob) = seeking_walker(true, 15.0, 3.0);
    let mob = mob.expect("placed");
    let y = GROUND as i32;
    let wall: Vec<[i32; 3]> = (-3..=3).flat_map(|z| [[5, y, z], [5, y + 1, z]]).collect();
    rig.wall(&wall);
    let hit: Vec<EntityId> = (1..150u64)
        .flat_map(|tick| mobs_hit(&rig.tick(10 + tick * 40)))
        .collect();
    assert!(hit.contains(&mob), "{hit:?}");
}

/// A world's walks keep within the tick's pops and serve every brain, 64 players on.
#[test]
fn a_worlds_walks_keep_within_its_pops_a_tick_and_serve_every_brain() {
    let walker = Prefab {
        path: "npc/test/ml6_walker".into(),
        walks_to: true,
        ..Prefab::default()
    };
    let seed = MobSeed {
        prefab: Some(Arc::new(walker.clone())),
        search: 10.0,
        crowds: false,
        ..standing_mob()
    };
    // A world that keeps them all, past tuning's `max_mobs` of 64.
    let mut tuning = Data::builtin().tuning().clone();
    tuning.world.max_mobs = 600;
    let data = Arc::new((**Data::builtin()).clone().with_tuning(tuning));
    let mut rig = Rig::with_content(Vec::new(), vec![walker], |content| WorldContent {
        data,
        ..content
    });
    rig.join(1);
    rig.join(2);
    let y = GROUND as i32;
    let stand = |rig: &mut Rig, session, at: [f32; 3]| {
        let at = Position::new(at[0], at[1], at[2]);
        let moved =
            (rig.registry).move_player(SessionId(session), at, Rotation::default(), [0.0; 3]);
        moved.unwrap();
    };
    let (mut idle, mut chasers) = (Vec::new(), Vec::new());
    for k in 0..64 {
        let (x, z) = (30 * (k % 8) - 105, 30 * (k / 8) - 105);
        rig.wall(&(0..6).map(|dy| [x, y + dy, z]).collect::<Vec<_>>());
        let session = 10 + k as u64;
        let player = rig.join(session);
        let top = [x as f32 + 0.5, GROUND + 6.0, z as f32 + 0.5];
        stand(&mut rig, session, top);
        for n in 0..9 {
            let mob = rig.mob_at(seed.clone(), x as f32 + 4.5, z as f32 - 3.5 + n as f32);
            if n < 5 {
                idle.push(mob);
            } else {
                chasers.push((mob, player));
            }
        }
    }
    for session in [1, 2] {
        stand(&mut rig, session, [140.0, GROUND, -140.0]);
    }
    let start = rig.at(0);
    for &(mob, player) in &chasers {
        let brain = rig.instance().sim.ents.brain.get_mut(&mob).expect("a mob");
        brain.ai.provoke(player, start);
    }
    let per_tick = rig.view().content().data.tuning().walks.pops_per_tick;
    let mut served = BTreeSet::new();
    for tick in 1..=250u64 {
        rig.tick(tick * 40);
        let sim = &rig.view().sim;
        assert!(sim.walks.spent() <= per_tick, "{}", sim.walks.spent());
        served.extend(sim.taken.keys().map(|&(mob, _)| mob));
        let routed = |&&(mob, _): &&(EntityId, EntityId)| sim.ents.brain[&mob].ai.routed();
        served.extend(chasers.iter().filter(routed).map(|&(mob, _)| mob));
    }
    let unserved = (idle.iter().chain(chasers.iter().map(|(mob, _)| mob)))
        .filter(|mob| !served.contains(mob))
        .count();
    assert_eq!(unserved, 0);
}

/// A walker's finder-gated self-cast kills it by its own hit, and its death blast hits once.
#[test]
fn a_walkers_finder_gated_self_cast_kills_it_by_its_own_hit_and_its_death_blast_hits_once() {
    let (mut rig, id, mob) = seeking_walker(true, 15.0, 3.0);
    let mob = mob.expect("placed");
    let (mut used, mut died, mut hits, mut blasts) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    // Within the gate's 3 plus one tick's step at its chase speed, the chicken's 10 blocks a second.
    let step = 0.04 * 10.0;
    let (mut last, mut within) = (None, None);
    for tick in 1..150u64 {
        let ms = 10 + tick * 40;
        let events = rig.tick(ms);
        let gap = [id, mob].map(|at| rig.view().sim.at(at, rig.at(ms)));
        if let [Some(here), Some(there)] = gap
            && (here[0] - there[0]).hypot(here[2] - there[2]) <= 3.0 + step
        {
            within.get_or_insert(ms);
        }
        for event in to(&events, 1) {
            match event {
                WorldEvent::MinionUsed { minion, .. } if *minion == id => {
                    let [here, there] = [id, mob].map(|at| rig.view().sim.at(at, rig.at(ms)));
                    let (here, there) = (here.expect("placed"), there.expect("placed"));
                    used.push((ms, (here[0] - there[0]).hypot(here[2] - there[2])));
                }
                WorldEvent::MobHit { mob: hit, .. } if *hit == mob => hits.push(ms),
                WorldEvent::MobHit {
                    mob, died: true, ..
                } if *mob == id => died.push(ms),
                _ => {}
            }
        }
        blasts.extend(born(&events).into_iter().map(|view| (ms, view.position)));
        last = rig.view().sim.at(id, rig.at(ms)).or(last);
    }
    assert_eq!(used.len(), 1, "{used:?}");
    let (at, gap) = used[0];
    assert!(
        at > 500 && gap > 2.0 && gap <= 3.0 + step,
        "{at} {gap} {step}"
    );
    // A refused try waits 0.25 s: the use comes by the try after the walker first stands there.
    let first = within.expect("within");
    assert!(at <= first + 250 + 40, "{at} {first}");
    assert_eq!(died.len(), 1, "{died:?}");
    assert!((at + 480..at + 560).contains(&died[0]), "{at} {died:?}");
    let [(born_at, place)] = blasts[..] else {
        panic!("{blasts:?}");
    };
    assert!(
        born_at >= died[0] && distance(place, last.expect("placed")) < 0.5,
        "{place:?}"
    );
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0] >= born_at);
    // With no foe it follows its owner 6 off, uses nothing and ends at its 3 s life, unblown.
    let (mut rig, id, _) = seeking_walker(false, 3.0, 3.0);
    rig.place(1, 6.5, 0.5);
    let mut nearest = f32::MAX;
    for tick in 1..120u64 {
        let ms = 10 + tick * 40;
        let events = rig.tick(ms);
        assert!(born(&events).is_empty());
        for event in to(&events, 1) {
            let acts = matches!(event, WorldEvent::MinionUsed { minion, .. } if *minion == id)
                || matches!(event, WorldEvent::MobHit { mob, .. } if *mob == id);
            assert!(!acts, "{event:?}");
        }
        if let Some(at) = rig.view().sim.at(id, rig.at(ms)) {
            nearest = nearest.min(distance(at, [6.5, at[1], 0.5]));
        } else {
            assert!(ms > 3_000, "{ms}");
        }
    }
    assert!(nearest < 2.0, "{nearest}");
    assert!(rig.view().sim.at(id, rig.at(4_810)).is_none());
    // A gate of 0.5, which the mob stands out of: the walker stands within 2 of it, uses nothing.
    let (mut rig, id, mob) = seeking_walker(true, 15.0, 0.5);
    let mob = mob.expect("placed");
    let mut near = Vec::new();
    for tick in 1..150u64 {
        let ms = 10 + tick * 40;
        let events = rig.tick(ms);
        for event in to(&events, 1) {
            let acts = matches!(event, WorldEvent::MinionUsed { minion, .. } if *minion == id)
                || matches!(event, WorldEvent::MobHit { mob, .. } if *mob == id);
            assert!(!acts, "{event:?}");
        }
        let [here, there] = [id, mob].map(|at| rig.view().sim.at(at, rig.at(ms)));
        let (here, there) = (here.expect("alive"), there.expect("placed"));
        if (here[0] - there[0]).hypot(here[2] - there[2]) <= 2.0 {
            near.push(ms);
        }
    }
    assert!(
        near.len() > 25 && near[near.len() - 1] - near[0] > 1_000,
        "{near:?}"
    );
}

/// An energy pickup cuts what cools, and a super buff's cubes give one scale for its life.
#[test]
fn a_pickup_cuts_cooldowns_and_a_scale_holds_for_its_life() {
    const ENERGY: &str = "abilities/test/energy";
    const BIG: &str = "abilities/test/big";
    let cut = CooldownChange {
        add: -2.0,
        multiply: 1.0,
        slots: Vec::new(),
        may_lengthen: false,
        except: Vec::new(),
    };
    let grow = EffectDetail::Resize {
        factor: 1.85,
        other_parts: false,
    };
    let more = vec![
        effect(ENERGY, 0x22C, 0.0, &[], EffectDetail::CooldownChange(cut)),
        refreshable(effect(BIG, 0x156, 12.0, &[], grow)),
    ];
    let path = prefab_key("abilities/test/cooling");
    let cooling = AbilityUse {
        path: path.clone(),
        slot_type: Some(9),
        ..stock(1)
    };
    let (mut rig, alice, _) = pickup_rig(vec![cooling], 3, &[ENERGY, BIG], more);
    assert_eq!(
        rig.registry.switch_cooldowns(SessionId(1), &[path]).len(),
        1
    );
    let sizes = |events: &[Outgoing]| -> Vec<f32> {
        let told = to(events, 3).into_iter();
        told.filter_map(|event| match event {
            WorldEvent::PlayerResized { player, factor } if *player == alice => Some(*factor),
            _ => None,
        })
        .collect()
    };
    urn_burst(&mut rig, alice, 0.5, 10);
    let late = rig.tick(540);
    let cuts = to(&late, 1).into_iter().filter_map(|event| match event {
        WorldEvent::CooldownChanged { remaining, .. } => Some(*remaining),
        _ => None,
    });
    assert_eq!(cuts.collect::<Vec<_>>(), [18.0, 16.0, 14.0], "{late:?}");
    assert_eq!(sizes(&late), [1.85], "{late:?}");
    assert!((rig.instance().sim.scale_of(alice) - 0.5 * 1.85).abs() < 1e-3);
    assert_eq!(sizes(&rig.tick(12_600)), [1.0]);
}

// the install's Shadow Titans (Hydrakken, Dreadnought, Daughter of the Moon)
// Install-gated (`TRV_INSTALL`): they pin the 103-463 capture match.

/// `path` under `abilities/npc/shadowtitan/`, as a prefab key.
fn npc(path: &str) -> String {
    prefab_key(&format!("abilities/npc/shadowtitan/{path}"))
}

/// A player seed changed to `health` most.
fn most(health: f32) -> impl Fn(PlayerSeed) -> PlayerSeed + Copy {
    move |mut seed| {
        seed.base_stats[crate::stats::MAX_HEALTH] = health;
        seed
    }
}

/// Floor `floor`'s Titan, Normal.
fn titan_seed(content: &WorldContent, floor: usize) -> MobSeed {
    (content.titan_seed(floor, crate::tower::Difficulty::Normal))
        .unwrap()
        .1
}

/// `seed` of PhysicalDamage `damage`, OutgoingDamage 1.
fn hits_for(seed: &mut MobSeed, damage: f32) {
    let mut stats: [f32; STAT_COUNT] = std::array::from_fn(|stat| seed.stats.stat(stat));
    (stats[PHYSICAL_DAMAGE], stats[OUTGOING_DAMAGE]) = (damage, 1.0);
    seed.stats = crate::combat::CombatStats::from_values(stats);
}

/// `seed` drawing its sequence `only` alone, or nothing.
fn draw_only(seed: &mut MobSeed, only: Option<usize>) {
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    for (index, sequence) in plan.sequences.iter_mut().enumerate() {
        sequence.weight *= u32::from(Some(index) == only);
    }
    seed.plan = Some(Arc::new(plan));
}

/// A rig on the install's content `real`, the made-up `made` beside its prefabs.
fn titan_rig(real: WorldContent, made: Vec<Prefab>) -> Rig {
    Rig::with_content(Vec::new(), Vec::new(), |_| {
        let prefabs = Prefabs::from_prefabs(real.prefabs.iter().cloned().chain(made));
        real.with_prefabs(prefabs)
    })
}

/// A Hydrakken spits only over a clear low arc (its gate made up as 38 under −30), its 5
/// globs from its posed `VFX_mouth_CC` on the dice's yaws; the Dreadnought's salvo rocket.
#[test]
fn the_installs_hydrakken_spits_over_a_clear_low_arc_alone_and_throws_its_globs_on_it() {
    let Some(real) = installed() else { return };
    let npc = |path: &str| format!("abilities/npc/shadowtitan/{path}");
    // The salvo spawner made up to list its rocket twice.
    let salvo = npc("dreadnought_salvo_effect_target_left");
    let twice = "abilities/test/twice";
    let mut listed = real.prefabs.get(&prefab_key(&salvo)).unwrap().clone();
    listed.path = twice.to_owned();
    if let Some(EffectDetail::Spawn(spawn)) = listed.effect.as_mut().map(|e| &mut e.detail) {
        spawn.prefabs = vec![spawn.prefabs[0].clone(); 2];
    }
    // Its spit's gate's spawner, made up as 38 under −30.
    let seed = titan_seed(&real, 4);
    let spit = seed.plan.as_ref().unwrap().sequences[8].first.as_deref();
    let gated = real
        .prefabs
        .get(spit.unwrap())
        .and_then(|spit| spit.throws.clone());
    let mut gate = real.prefabs.get(&gated.unwrap()).unwrap().clone();
    if let Some(EffectDetail::Spawn(spawn)) = gate.effect.as_mut().map(|e| &mut e.detail) {
        let throw = spawn.throw.as_mut().unwrap();
        (throw.speed, throw.gravity) = (38.0, -30.0);
    }
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| {
        let all = std::iter::once(gate).chain(real.prefabs.iter().cloned());
        let prefabs = Prefabs::from_prefabs(all.chain([listed]));
        real.with_prefabs(prefabs)
    });
    rig.join(1);
    let content = Arc::clone(&rig.instance().sim.content);
    let mut seed = titan_seed(&content, 4);
    hits_for(&mut seed, 1.0);
    draw_only(&mut seed, Some(8));
    let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let hydra = spawned.unwrap().mobs[0].clone();
    let (feet, yaw) = (hydra.position, hydra.yaw);
    let ahead = |far: f32| [feet[0] + far * yaw.sin(), GROUND, feet[2] + far * yaw.cos()];
    let centre = |[x, _, z]: [f32; 3]| [x, GROUND + crate::motion::PLAYER_BOUNDS[1] / 2.0, z];
    rig.place(1, ahead(40.0)[0], ahead(40.0)[2]);
    // A wall of 7 × 7 cells from `low` to `high`, 20 blocks ahead.
    let [mx, _, mz] = ahead(20.0).map(|axis| axis.floor() as i32);
    let wall = |low: i32, high: i32| -> Vec<[i32; 3]> {
        let side = move |y| (-3..=3).flat_map(move |x| (-3..=3).map(move |z| [mx + x, y, mz + z]));
        (low..high).flat_map(side).collect()
    };
    let spits = |rig: &mut Rig, span: std::ops::Range<u64>| {
        span.step_by(40).find(|&ms| {
            let told = rig.tick(ms);
            let mut events = to(&told, 1).into_iter();
            events.any(|e| matches!(e, WorldEvent::MobAttack { mob, .. } if *mob == hydra.entity))
        })
    };
    let ground = crate::provisional::GROUND_BLOCK_PREFIXES;
    let ground = content.blocks.pick(ground);
    rig.blocks(&wall(32, 39), ground.unwrap());
    assert_eq!(spits(&mut rig, 40..6_000), None, "behind a low wall");
    rig.blocks(&wall(39, 72), ground.unwrap());
    assert_eq!(spits(&mut rig, 6_000..12_000), None, "behind a tall wall");
    for [x, y, z] in wall(32, 72) {
        let cell = BlockPos::new(x, y, z);
        let cleared = rig.registry.edit_block(SessionId(1), cell, Block::Air);
        cleared.unwrap();
    }
    // Its spew's key in `ability_shoot_cc`, and its throw.
    let (creature, spew) = ("npc/shadowtitan/hydra", npc("hydra_acidspit_spew_cc"));
    let keys = &content.prefabs.get(creature).unwrap().text_keys;
    let key = keys.iter().find(|key| key.effect == prefab_key(&spew));
    let shoot = content.keys.get(creature, "ability_shoot_cc").unwrap();
    let mut keyed = (0..64).filter_map(|n| shoot.nth(n));
    let keyed = keyed.find(|(_, event)| event.eq_ignore_ascii_case(&key.unwrap().key));
    let spewed = (keyed.unwrap().0 * 1_000.0).round() as u64;
    let thrown = content.prefabs.get(&spew).and_then(Prefab::thrown).unwrap();
    let at = spits(&mut rig, 12_000..18_000).expect("a spit over a clear arc") + spewed;
    let (dice, who) = (Dice::landing_at(0.5), (hydra.entity, hydra.entity, None));
    let mut draws = dice.clone();
    let told = rig.outside(at, |instance, now| {
        instance.sim.dice = dice;
        let spews = (0..5).map(|_| instance.apply_effect(who, &spew, Via::Hit, now));
        spews.flatten().collect::<Vec<_>>()
    });
    let glob = npc("hydra_acidspit_projectile");
    let mut globs = born(&told);
    globs.retain(|view| view.prefab == glob);
    // Each spew, which holds attachment effects, is told on the Titan in map f0.
    let spews: Vec<EntityId> = (to(&told, 1).into_iter())
        .filter_map(|e| match e {
            WorldEvent::EffectAdded {
                holder,
                effect,
                prefab,
                map: EffectMap::F0,
                ..
            } if *holder == hydra.entity && *prefab == prefab_key(&spew) => Some(*effect),
            _ => None,
        })
        .collect();
    assert_eq!(spews.len(), 5);
    let pose = shoot.pose("VFX_mouth_CC", spewed as f32 / 1_000.0);
    let mouth = cells::turned(pose.unwrap().position.map(|axis| axis * 2.0), yaw);
    let mouth: [f32; 3] = std::array::from_fn(|k| feet[k] + mouth[k]);
    let aim = centre(ahead(40.0));
    let (dx, dz) = (aim[0] - mouth[0], aim[2] - mouth[2]);
    let (reach, rise, heading) = (dx.hypot(dz), aim[1] - mouth[1], dx.atan2(dz));
    // The low arc at the spew's f0 under its f1.
    let (s, g) = (thrown.speed, -thrown.gravity);
    let root = (s.powi(4) - g * (g * reach * reach + 2.0 * rise * s * s)).sqrt();
    let pitch = ((s * s - root) / (g * reach)).atan();
    let off = |a: f32| ((a + TAU / 2.0).rem_euclid(TAU) - TAU / 2.0).abs();
    let pitch_of = |v: [f32; 3]| (v[1] / v.iter().map(|k| k * k).sum::<f32>().sqrt()).asin();
    let mut draw = |[low, high]: [f32; 2]| low + (high - low) * draws.unit();
    assert_eq!(globs.len(), 5);
    for view in &globs {
        let (v, at) = (view.velocity.unwrap(), view.position);
        let speed = v.iter().map(|k| k * k).sum::<f32>().sqrt();
        let (k, turn) = (draw(thrown.factor), draw(thrown.yaw).to_radians());
        assert!((0..3).all(|k| (at[k] - mouth[k]).abs() < 1e-3), "{view:?}");
        assert!((speed - k * s).abs() < 1e-3, "{speed} {k}");
        assert!(off(v[0].atan2(v[2]) - heading - turn) < 1e-4, "{turn}");
        assert!((pitch_of(v) - pitch).abs() < 1e-3);
        assert!(off(view.yaw.unwrap() - heading) < 1e-4);
    }
    // Running from it at 4 a second, she is led: a sixth takes the low arc to where she will be
    // at its flight's end (FACT: the exe leads by her whole velocity), higher than the still arc.
    let (away, still) = ([4.0 * yaw.sin(), 0.0, 4.0 * yaw.cos()], Rotation::default());
    let there = Position::new(aim[0], GROUND, aim[2]);
    let moved = rig.registry.move_player(SessionId(1), there, still, away);
    moved.unwrap();
    let led = rig.outside(at, |instance, now| {
        instance.apply_effect(who, &spew, Via::Hit, now)
    });
    let led = born(&led).into_iter().find(|view| view.prefab == glob);
    let led = pitch_of(led.unwrap().velocity.unwrap());
    let (mut flight, mut lead) = (0.0f32, pitch);
    for _ in 0..60 {
        let d: [f32; 3] = std::array::from_fn(|k| aim[k] + away[k] * flight - mouth[k]);
        let (far, up) = (d[0].hypot(d[2]), d[1]);
        let root = (s.powi(4) - g * (g * far * far + 2.0 * up * s * s)).sqrt();
        lead = ((s * s - root) / (g * far)).atan();
        flight = far / (s * lead.cos());
    }
    assert!(led > pitch + 0.01, "{led} {pitch}");
    assert!((led - lead).abs() < 1e-3, "{led} {lead}");
    // The first, of k 1, flies at its own gravity, with Alice out of its way. The spews go two
    // ticks on.
    rig.place(1, aim[0] + 12.0 * yaw.cos(), aim[2] - 12.0 * yaw.sin());
    let (first, mut rest, mut ended) = (globs[0].clone(), None, Vec::new());
    for ms in (at + 7..at + 3_000).step_by(40) {
        let told = rig.tick(ms);
        rest = rest.or(gone(&told).into_iter().find(|(id, _)| *id == first.entity));
        let ends = to(&told, 1).into_iter().filter(
            |e| matches!(e, WorldEvent::EffectRemoved { effect, .. } if spews.contains(effect)),
        );
        ended.extend(ends.map(|_| ms - at));
    }
    assert_eq!(ended, [87; 5]);
    // How far it lands at `gravity`, falling as a flight steps (`Flight::at`).
    let landing = |gravity: f32| {
        let [vx, vy, vz] = first.velocity.unwrap();
        let up = vy - gravity * STEP_SECONDS / 2.0;
        let fall = (up + (up * up + 2.0 * gravity * (mouth[1] - GROUND)).sqrt()) / gravity;
        vx.hypot(vz) * fall
    };
    let own = content.prefabs.get(&glob).and_then(|prefab| prefab.gravity);
    let (own, solve) = (-own.unwrap(), g);
    let (_, rest) = rest.expect("the glob lands");
    let landed = (rest[0] - mouth[0]).hypot(rest[2] - mouth[2]);
    let (at_own, at_solve) = (landing(own), landing(solve));
    let told = format!("{landed} of {reach}: {at_own} at {own}, {at_solve} at {solve}");
    assert!((landed - at_own).abs() < 0.2, "{told}");
    assert!(landed > at_solve + 1.0, "{told}");

    let told = rig.outside(at + 3_000, |instance, now| {
        instance.sim.dice = Dice::landing_at(0.0);
        instance.apply_effect(who, &salvo, Via::Hit, now)
    });
    let rocket = npc("dreadnought_salvo_effect_projectile");
    let mut rockets = born(&told);
    rockets.retain(|view| view.prefab == rocket);
    assert_eq!(rockets.len(), 1);
    let aim = centre([aim[0] + 12.0 * yaw.cos(), 0.0, aim[2] - 12.0 * yaw.sin()]);
    let d: [f32; 3] = std::array::from_fn(|k| aim[k] - feet[k]);
    let line = d.iter().map(|k| k * k).sum::<f32>().sqrt();
    let v = rockets[0].velocity.unwrap();
    // (r dx, L + r (dy − L), r dz): its rise over its run gives r.
    let r = line / (v[1] / v[0].hypot(v[2]) * d[0].hypot(d[2]) - d[1] + line);
    assert!((r - 0.3).abs() < 0.01, "{r}");
    // Made up to list its rocket twice, it throws two.
    let told = rig.outside(at + 3_000, |instance, now| {
        instance.apply_effect(who, twice, Via::Hit, now)
    });
    let rockets = born(&told).into_iter().filter(|view| view.prefab == rocket);
    assert_eq!(rockets.count(), 2);
}

/// A Hydrakken glob's pool turns the 3 × 3 cells round it to acid for 12 s, splashes
/// Alice for 5.5 × PD, and a second pool bears a `nokillcredit` snake.
#[test]
fn the_installs_hydrakken_pool_lays_acid_round_it_splashes_and_bears_a_snake() {
    let Some(real) = installed() else { return };
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let alice = rig.join(1);
    let content = Arc::clone(&rig.instance().sim.content);
    let mut seed = titan_seed(&content, 4);
    hits_for(&mut seed, 10.0);
    draw_only(&mut seed, None);
    let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let hydra = spawned.unwrap().mobs[0].entity;
    // A pit three deep beside (4, 31, 0), the cell the glob drops on.
    for y in 29..32 {
        let dug = rig
            .registry
            .edit_block(SessionId(1), BlockPos::new(3, y, 0), Block::Air);
        dug.unwrap();
    }
    rig.place(1, 5.5, 0.5);
    let drop = EntitySpawn {
        velocity: [0.0, -5.0, 0.0],
        mob: true,
        ..EntitySpawn::new(
            &npc("hydra_acidspit_projectile"),
            [4.5, GROUND + 3.0, 0.5],
            hydra,
        )
    };
    rig.spawn(drop, 0);
    let area = npc("hydra_acidspit_area");
    let landed = (1..100).map(|k| 20 * k).find_map(|ms| {
        let told = rig.tick(ms);
        let pool = born(&told)
            .into_iter()
            .find(|view| view.prefab == area)
            .cloned();
        pool.map(|pool| (ms, pool, told))
    });
    let (at, pool, told) = landed.expect("the glob lands");
    let changed = |told: &[Outgoing]| -> Vec<(BlockPos, Block)> {
        let changes = to(told, 1).into_iter().filter_map(|event| match event {
            WorldEvent::BlocksChanged(changes) => Some(changes.iter().map(|c| (c.pos, c.block))),
            _ => None,
        });
        changes.flatten().collect()
    };
    let cells = |changes: &[(BlockPos, Block)]| -> BTreeSet<BlockPos> {
        changes.iter().map(|(pos, _)| *pos).collect()
    };
    let off = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).abs()).fold(0.0, f32::max);
    assert!(off(pool.position, [4.5, GROUND, 0.5]) < 0.01, "{pool:?}");
    let acid = content
        .blocks
        .item_block("placeable/block/gameplay/acid")
        .unwrap();
    let square = (3..6).flat_map(|x| (-1..2).map(move |z| BlockPos::new(x, 32, z)));
    let laid: BTreeSet<BlockPos> = square
        .filter(|pos| *pos != BlockPos::new(3, 32, 0))
        .collect();
    let put = changed(&told);
    assert!(put.iter().all(|(_, block)| *block == Block::Palette(acid)));
    assert_eq!(cells(&put), laid);
    let kind = content.blocks.material(acid).unwrap().block_type;
    for &pos in &laid {
        let cell = rig.view().cell_at(pos, true).unwrap();
        assert_eq!(
            (i64::from(cell.kind), cell.data & 0x2000_0000),
            (kind, 0x2000_0000)
        );
        assert_eq!(cell.data & 0x00FF_FFFF, 0, "{pos:?}");
    }
    // The splash, 5.5 × its PhysicalDamage, at once and three fires (0.36 s) on: the two between
    // come in her hit window.
    let splashes = |told: &[Outgoing]| {
        let hurt = to(told, 1).into_iter().filter_map(|event| match event {
            WorldEvent::PlayerHurt {
                victim,
                attacker,
                amount,
                ..
            } if *victim == alice => Some((*attacker, *amount)),
            _ => None,
        });
        hurt.collect::<Vec<_>>()
    };
    let mut hurt = vec![(at, splashes(&told))];
    for ms in (at + 40..=at + 400).step_by(40) {
        hurt.push((ms, splashes(&rig.tick(ms))));
    }
    hurt.retain(|(_, hits)| !hits.is_empty());
    let explosion = content.prefabs.get(&npc("hydra_acidspit_explosion"));
    let detail = explosion.and_then(|prefab| Some(&prefab.effect.as_ref()?.detail));
    let Some(EffectDetail::Damage(damage)) = detail else {
        panic!("{detail:?}");
    };
    let amount = f64::from(damage.start.hit.factor * 10.0).round();
    assert_eq!(
        hurt,
        [
            (at, vec![(hydra, amount)]),
            (at + 360, vec![(hydra, amount)])
        ]
    );
    // Gone at 12 s, its cells back as they were by then, and nothing more; the pit filled at 1 s,
    // the cell over it is taken in that tick, and goes back 12 s later.
    rig.place(1, 30.5, 0.5);
    let (mut back, mut gone_at, mut over_pit) = (Vec::new(), None, Vec::new());
    let ground = crate::provisional::GROUND_BLOCK_PREFIXES;
    let (ground, pit) = (content.blocks.pick(ground), BlockPos::new(3, 32, 0));
    for ms in (at + 440..=at + 13_000).step_by(40) {
        if ms == at + 1_000 {
            rig.blocks(&[[3, 31, 0]], ground.unwrap());
        }
        let told = rig.tick(ms);
        let mut changes = changed(&told);
        let over = changes.iter().filter(|(pos, _)| *pos == pit);
        over_pit.extend(over.map(|&(_, block)| (ms, block)));
        changes.retain(|(pos, _)| laid.contains(pos));
        if !changes.is_empty() {
            back.push((ms, changes));
        }
        if gone(&told).iter().any(|(entity, _)| *entity == pool.entity) {
            gone_at = Some(ms);
        }
    }
    assert_eq!(gone_at, Some(at + 12_040));
    // Since the liquid flow wakes on every change, the pit's acid, which stands till
    // 13 s, runs into the freed cells beside it a step (0.5 s) after the next tick, and
    // they go back with it, in its batch.
    let [
        (when, changes),
        (flowed_at, flowed),
        (with_pit_at, with_pit),
    ] = &back[..]
    else {
        panic!("{back:?}");
    };
    assert!((at + 12_000..=at + 12_040).contains(when), "{when}");
    assert_eq!(cells(changes), laid);
    assert!(changes.iter().all(|(_, block)| *block == Block::Air));
    assert!((when + 500..=when + 600).contains(flowed_at), "{flowed_at}");
    let beside_pit = [[3, -1], [3, 1], [4, 0]].map(|[x, z]| BlockPos::new(x, 32, z));
    assert_eq!(cells(flowed), BTreeSet::from(beside_pit));
    let (put, back_at) = (Block::Palette(acid), at + 13_000);
    assert_eq!(over_pit, [(at + 1_000, put), (back_at, Block::Air)]);
    assert_eq!(
        (*with_pit_at, cells(with_pit)),
        (back_at, BTreeSet::from(beside_pit))
    );
    // A pool where no one stands, the dice on its snake.
    let told = rig.outside(at + 13_040, |instance, now| {
        instance.sim.dice = Dice::landing_at(0.9);
        let (sim, blocks) = instance.sim_and_blocks();
        let spawn = EntitySpawn {
            mob: true,
            ..EntitySpawn::new(&area, [10.5, GROUND + 0.001, 8.5], hydra)
        };
        sim.spawn_at(&blocks, spawn, now, 0)
    });
    let snakes: Vec<&MobView> = to(&told, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::MobSpawned(view) => Some(view),
            _ => None,
        })
        .collect();
    let [snake] = &snakes[..] else {
        panic!("{snakes:?}");
    };
    assert_eq!(snake.owner, Some(hydra));
    assert!(
        snake.tags.iter().any(|tag| tag == "nokillcredit"),
        "{snake:?}"
    );
    let [x, _, z] = snake.position;
    assert!((x - 10.5).hypot(z - 8.5) < 0.5, "{snake:?}");
}

/// A lone Hydrakken pool, centred as in the capture, lays 12 cells of acid, flows a ring
/// of 14 half a second on, and all 26 go back to air in one batch at 12 s.
#[test]
fn the_installs_hydrakken_pool_flows_a_ring_of_acid_that_goes_back_with_it() {
    let Some(real) = installed() else { return };
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    rig.join(1);
    rig.place(1, 60.5, 60.5);
    let content = Arc::clone(&rig.instance().sim.content);
    let mut seed = titan_seed(&content, 4);
    draw_only(&mut seed, None);
    let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let hydra = spawned.unwrap().mobs[0].entity;
    let area = prefab_key("abilities/npc/shadowtitan/hydra_acidspit_area");
    let told = rig.outside(1_000, |instance, now| {
        instance.sim.dice = Dice::landing_at(0.0);
        let (sim, blocks) = instance.sim_and_blocks();
        let spawn = EntitySpawn {
            mob: true,
            ..EntitySpawn::new(&area, [10.01, GROUND + 0.001, 8.5], hydra)
        };
        sim.spawn_at(&blocks, spawn, now, 0)
    });
    let pool = born(&told)
        .iter()
        .find(|view| view.prefab == area)
        .unwrap()
        .entity;
    // Each tick's changed cells, with the kind and data each then holds.
    let (mut seen, mut gone_at) = (Vec::new(), None);
    for ms in (1_040..=14_000).step_by(40) {
        let told = rig.tick(ms);
        let changes = to(&told, 1).into_iter().filter_map(|event| match event {
            WorldEvent::BlocksChanged(changes) => Some(changes.iter().map(|change| change.pos)),
            _ => None,
        });
        let cell = |pos| {
            rig.view()
                .cell_at(pos, true)
                .map(|cell| (cell.kind, cell.data))
        };
        let changed: BTreeMap<BlockPos, Option<(u16, u32)>> =
            changes.flatten().map(|pos| (pos, cell(pos))).collect();
        if !changed.is_empty() {
            seen.push((ms, changed));
        }
        if gone(&told).iter().any(|(entity, _)| *entity == pool) {
            gone_at = Some(ms);
        }
    }
    let [(laid_at, laid), (flowed_at, flowed), (back_at, back)] = &seen[..] else {
        panic!("{seen:?}");
    };
    // Every acid cell, put or flowed by the liquid flow, carries data 0 below the
    // converter's flag and turn bits: acid's row has no levels, no falling bit and no cover.
    let shown = seen
        .iter()
        .flat_map(|(_, changed)| changed.values().flatten());
    let acid: Vec<&(u16, u32)> = shown.filter(|(kind, _)| [83, 84].contains(kind)).collect();
    assert_eq!(acid.len(), 26);
    assert!(
        acid.iter().all(|(_, data)| data & 0x07FF_FFFF == 0),
        "{acid:?}"
    );
    // 4 by 3 of acid at its act, the cells whose box lies within 1.25 of it.
    let xs: BTreeSet<i32> = laid.keys().map(|pos| pos.x).collect();
    let zs: BTreeSet<i32> = laid.keys().map(|pos| pos.z).collect();
    assert_eq!((xs.len(), zs.len(), laid.len()), (4, 3, 12), "{laid:?}");
    assert!(
        laid.iter()
            .all(|(pos, cell)| pos.y == 32 && cell.unwrap().0 == 83)
    );
    // Half a second on, flowing acid in the ring along their sides, and nothing more.
    let beside = |pos: &BlockPos| {
        [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|(x, z)| BlockPos::new(pos.x + x, pos.y, pos.z + z))
    };
    let ring: BTreeSet<BlockPos> = laid
        .keys()
        .flat_map(beside)
        .filter(|pos| !laid.contains_key(pos))
        .collect();
    assert_eq!(flowed.keys().copied().collect::<BTreeSet<_>>(), ring);
    assert!(ring.len() == 14 && flowed.values().all(|cell| *cell == Some((84, 0))));
    assert!(
        (laid_at + 500..laid_at + 540).contains(flowed_at),
        "{flowed_at}"
    );
    // All 26 back to air in one batch 12 s after its act, as the pool goes.
    let patch: BTreeSet<BlockPos> = laid.keys().chain(&ring).copied().collect();
    assert_eq!(back.keys().copied().collect::<BTreeSet<_>>(), patch);
    assert!(
        back.values()
            .all(|cell| cell.is_none_or(|(kind, _)| kind == 0))
    );
    assert_eq!(
        (*back_at, gone_at),
        (laid_at + 12_000, Some(laid_at + 12_000))
    );
}

/// Each event to session 1 in the ticks of `span`, with its time, onto `seen`.
fn run(rig: &mut Rig, span: std::ops::Range<u64>, seen: &mut Vec<(u64, WorldEvent)>) {
    for ms in span.step_by(40) {
        let told = rig.tick(ms);
        seen.extend(to(&told, 1).into_iter().map(|event| (ms, event.clone())));
    }
}

/// A Hydrakken's spray bears five snakes at half a zone mob's health whose bites, 0.367 s into
/// their use, stack an unrefreshed debuff of + 0.05 each.
#[test]
fn the_installs_hydrakken_sprays_snakes_that_bite_and_stack_their_debuff() {
    let Some(real) = installed() else { return };
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let alice = rig.join_seeded(1, most(1e9));
    let content = Arc::clone(&rig.instance().sim.content);
    let mut seed = titan_seed(&content, 4);
    seed.health = Some(seed.max_health * 0.35);
    hits_for(&mut seed, 100.0);
    draw_only(&mut seed, Some(27));
    let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let hydra = spawned.unwrap().mobs[0].clone();
    let (feet, (sin, cos)) = (hydra.position, hydra.yaw.sin_cos());
    let place = |rig: &mut Rig, ahead: f32, aside: f32| {
        let (x, z) = (ahead * sin + aside * cos, ahead * cos - aside * sin);
        rig.place(1, feet[0] + x, feet[2] + z);
    };
    place(&mut rig, 15.0, 0.0);
    let sprays = |told: &[Outgoing]| {
        let mut events = to(told, 1).into_iter();
        events.any(
            |e| matches!(e, WorldEvent::MobAttack { mob, slot: 11, .. } if *mob == hydra.entity),
        )
    };
    let at = (40..6_000).step_by(40).find(|&ms| sprays(&rig.tick(ms)));
    let (at, mut seen) = (at.expect("a spray"), Vec::new());
    run(&mut rig, at + 40..at + 440, &mut seen);
    let shot = npc("hydra_snake_projectile");
    let shots: Vec<(u64, EntityId)> = (seen.iter())
        .filter_map(|(ms, event)| match event {
            WorldEvent::AbilityEntitySpawned(view) if view.prefab == shot => {
                Some((*ms, view.entity))
            }
            _ => None,
        })
        .collect();
    assert!(shots.len() == 5 && shots.iter().all(|s| s.0 == at + 400));
    // Aside, out of the spray's wedge; she kills the first snake at its birth.
    place(&mut rig, 15.0, 20.0);
    let born_snake = |seen: &[(u64, WorldEvent)]| {
        seen.iter().find_map(|(_, event)| match event {
            WorldEvent::MobSpawned(first) => Some(first.clone()),
            _ => None,
        })
    };
    let mut ms = at + 440;
    while born_snake(&seen).is_none() && ms < at + 5_000 {
        run(&mut rig, ms..ms + 40, &mut seen);
        ms += 40;
    }
    let first = born_snake(&seen).expect("a snake");
    rig.place(1, first.position[0] + 1.0, first.position[2]);
    let blow = DamageInfo {
        flat: 1_000_000_000,
        damage_type: 0,
        ..DamageInfo::DEFAULT
    };
    let now = rig.at(ms - 40);
    let struck = rig
        .registry
        .strike(SessionId(1), Strike::Ability, Some(&blow), now, &|_| true);
    let struck = struck.unwrap().events;
    let died = |e: &&WorldEvent| matches!(e, WorldEvent::MobHit { died: true, mob, .. } if *mob == first.entity);
    let gained = |e: &&WorldEvent| matches!(e, WorldEvent::ExperienceGained { .. });
    assert!(to(&struck, 1).iter().any(died) && to(&struck, 1).iter().any(gained));
    place(&mut rig, 15.0, 20.0);
    run(&mut rig, ms..at + 20_000, &mut seen);
    let (mut snakes, mut rests, mut health) = (Vec::new(), Vec::new(), Vec::new());
    let (mut began, mut held, mut copies, mut most) = (BTreeMap::new(), Vec::new(), Vec::new(), 0);
    let mut ended = BTreeMap::new();
    let bite = content.prefabs.get(&npc("hydra_snake_attack_melee"));
    let dealt = (100.0 * bite.unwrap().hits[0].2.hit.factor).trunc();
    let half = |health: f64, snake: &MobView| (health / snake.max_health - 0.5).abs() < 1e-6;
    for (ms, event) in &seen {
        match event {
            WorldEvent::MobSpawned(snake) => snakes.push((*ms, snake.clone())),
            WorldEvent::MobHealth { mob, .. } => health.push(*mob),
            WorldEvent::AbilityEntityGone { entity, position } => rests.push((*entity, *position)),
            WorldEvent::MobAttack { mob, .. } => drop(began.insert(*mob, *ms)),
            WorldEvent::EffectAdded {
                holder,
                effect,
                prefab,
                ..
            } if *holder == alice && *prefab == npc("hydra_snake_attack_debuff_effect") => {
                held.push(*effect);
                copies.push((*ms, *effect));
            }
            WorldEvent::EffectRemoved { effect, .. } => {
                held.retain(|copy| copy != effect);
                ended.insert(*effect, *ms);
            }
            WorldEvent::EffectRefreshed { effect, .. } => assert!(!held.contains(effect)),
            // Each bite, cut to a whole point as every hit is, with the copies she holds then.
            WorldEvent::PlayerHurt {
                attacker, amount, ..
            } if began.contains_key(attacker) => {
                let snake = snakes.iter().find(|(_, snake)| snake.entity == *attacker);
                let told = snake.and_then(|(_, snake)| {
                    snake.told.iter().find(|(stat, _)| *stat == OUTGOING_DAMAGE)
                });
                let damage = f64::from((dealt * told.unwrap().1).trunc());
                let stacked = damage * (1.0 + 0.05 * held.len() as f64);
                let after = ms - began[attacker];
                let cut = (-1e-3..=1.001).contains(&(stacked - amount));
                assert!((367..407).contains(&after) && cut, "{after} {amount}");
                most = most.max(held.len());
            }
            _ => {}
        }
    }
    assert_eq!(snakes.len(), 5);
    for (_, snake) in &snakes {
        let at_rest = |r: &[f32; 3]| (0..3).all(|k| (r[k] - snake.position[k]).abs() < 1e-3);
        let rested = rests
            .iter()
            .any(|r| shots.iter().any(|s| s.1 == r.0) && at_rest(&r.1));
        let untagged = !snake.tags.iter().any(|tag| tag == "nokillcredit");
        let owned = snake.kind == "hydrasnek" && snake.owner == Some(hydra.entity);
        let own = snake.mods.iter().any(|(_, m)| m.modifier.amount == 0.5);
        let halved = half(snake.health, snake) && own && !health.contains(&snake.entity);
        assert!(owned && untagged && rested && halved, "{snake:?}");
    }
    // Each copy goes in the first tick past 5 s; those that end in time.
    let lasted = |(ms, id): &(u64, EntityId)| ended.get(id).map(|end| end - ms);
    let lasted: Vec<Option<u64>> = copies
        .iter()
        .filter(|c| c.0 + 5_040 <= at + 20_000)
        .map(lasted)
        .collect();
    assert!(
        most >= 2 && lasted.len() > 1 && lasted.iter().all(|end| *end == Some(5_040)),
        "{lasted:?}"
    );
    // Far off, the rest go 120 s after their births.
    place(&mut rig, 15.0, 80.0);
    seen.clear();
    run(&mut rig, at + 20_000..at + 122_000, &mut seen);
    for (born, snake) in snakes.iter().filter(|s| s.1.entity != first.entity) {
        let removed = seen.iter().find_map(|(ms, event)| match event {
            WorldEvent::MobRemoved { mob, .. } if *mob == snake.entity => Some(ms - born),
            _ => None,
        });
        assert!(removed.is_some_and(|after| (120_000..=120_040).contains(&after)));
    }
    // The Titan's summons at the most, each a pool's: a shot that lands bears nothing.
    let summons = content.data.tuning().world.titan_summons;
    let full = rig.outside(at + 122_000, |instance, now| {
        let who = (hydra.entity, hydra.entity, None);
        let pool = npc("hydra_acidspit_spawn_snake");
        let births = (0..summons).flat_map(|_| instance.apply_effect(who, &pool, Via::Hit, now));
        births.collect::<Vec<_>>()
    });
    let mob = |e: &&WorldEvent| matches!(e, WorldEvent::MobSpawned(_));
    let up = [feet[0] - 10.0 * cos, GROUND + 3.0, feet[2] + 10.0 * sin];
    let drop = EntitySpawn {
        velocity: [0.0, -5.0, 0.0],
        mob: true,
        ..EntitySpawn::new(&shot, up, hydra.entity)
    };
    let dropped = born(&rig.spawn(drop, at + 122_000))[0].entity;
    seen.clear();
    run(&mut rig, at + 122_040..at + 124_000, &mut seen);
    let gone = |e: &(u64, WorldEvent)| matches!(e.1, WorldEvent::AbilityEntityGone { entity, .. } if entity == dropped);
    let later = seen.iter().map(|e| &e.1).filter(mob).count();
    assert_eq!(to(&full, 1).into_iter().filter(mob).count(), summons);
    assert!(later == 0 && seen.iter().any(gone));
}

/// The install's effects a mob's 0x108 fires are refreshed or added as their bases say.
#[test]
fn the_installs_effects_a_mobs_periodic_spawner_fires_are_refreshed_as_their_base_says() {
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let install = libretrv_content::Install::open(root).unwrap();
    let real = WorldContent::from_install(&install, "en").unwrap();
    let spin = prefab_key("abilities/NPC/spin_short_damage");
    let pillar = prefab_key("abilities/npc/shadowtitan/luna_moonlight_pillar_aoe_players_effect");
    let aura = |fires: &str, period: f64, finds: bool| {
        let sphere = MeleeShape::Sphere { radius: 8.0 };
        let pulse = Pulse {
            applies: Applies {
                effect: fires.to_owned(),
                by_holder: true,
                ..Applies::default()
            },
            period,
            shape: (!finds).then_some(sphere),
            ..still_pulse()
        };
        let path = format!("abilities/test/aura_{}", fires.rsplit('/').next().unwrap());
        Prefab {
            finder: (finds.then(|| finder_of(16, 8.0, &[HOSTILE], NONE))).map(Box::new),
            ..effect(&path, 0x108, -1.0, &[], EffectDetail::Pulse(pulse))
        }
    };
    // `from` made up at `path` as `change` says, dealing nothing, so that only the pillar's hits
    // open Alice's hit window.
    let made = |from: &str, path: &str, change: fn(&mut Prefab)| {
        let mut made = real.prefabs.get(from).unwrap().clone();
        made.path = format!("abilities/test/{path}");
        change(&mut made);
        if let Some(EffectDetail::Damage(damage)) = made.effect.as_mut().map(|e| &mut e.detail) {
            for part in [&mut damage.start, &mut damage.tick, &mut damage.end] {
                part.hit = DamageInfo::DEFAULT;
            }
        }
        made
    };
    // The spin; the pillar made up to end at a 0x142 of 1 s, to take 2 refreshes at most (f8),
    // and to take its own caster's alone (f18), which two mobs fire.
    let spin = made(&spin, "spin", |_| {});
    let ends = made(&pillar, "ends", |made| made.lifetime = Some(1.0));
    let most = made(&pillar, "most", |made| made.refreshes.most = 2);
    let own = made(&pillar, "own", |made| made.refreshes.own_caster = true);
    let auras = [
        aura(&spin.path, 0.2, true),
        aura(&pillar, 0.04, false),
        aura(&ends.path, 0.04, false),
        aura(&most.path, 0.04, false),
        aura(&own.path, 0.04, false),
        aura(&own.path, 0.04, false),
    ];
    let made = [spin.clone(), ends.clone(), most.clone(), own.clone()];
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| {
        let prefabs = auras.iter().chain(&made).cloned();
        let prefabs = Prefabs::from_prefabs(prefabs.chain(real.prefabs.iter().cloned()));
        real.with_prefabs(prefabs)
    });
    rig.join(1);
    // Five stand beside her at most, a sixth with the first.
    let mut mobs = rig.mobs(1, standing_mob(), 5);
    mobs.extend(rig.mobs(1, standing_mob(), 1));
    let mut told = Vec::new();
    for (mob, aura) in mobs.iter().zip(&auras) {
        told.extend(rig.outside(0, |instance, now| {
            instance.apply_effect((*mob, *mob, None), &aura.path, Via::Hit, now)
        }));
    }
    // What Alice is told of each effect, and of each mob's hits on her.
    let (mut seen, mut names) = (BTreeMap::<_, Vec<_>>::new(), BTreeMap::new());
    let mut hits = BTreeMap::<_, Vec<u64>>::new();
    let mut note = |ms: u64, told: &[Outgoing]| {
        for event in to(told, 1) {
            let (effect, what) = match event {
                WorldEvent::EffectAdded { effect, prefab, .. } => {
                    names.insert(*effect, prefab.clone());
                    (effect, '+')
                }
                WorldEvent::EffectRefreshed { effect, .. } => (effect, '~'),
                WorldEvent::EffectRemoved { effect, .. } => (effect, '-'),
                WorldEvent::PlayerHurt { attacker, .. } => {
                    hits.entry(*attacker).or_default().push(ms);
                    continue;
                }
                _ => continue,
            };
            let name = names[effect].clone();
            seen.entry(name).or_default().push((ms, what));
        }
    };
    note(0, &told);
    for ms in (40..3_000).step_by(40) {
        let told = rig.tick(ms);
        note(ms, &told);
    }
    // One spin at a time, gone in the first tick at 0.6 s, its life and 0.1 s, the next at the
    // fire in that tick, after its removal.
    let copies = (0..5).flat_map(|k| [(600 * k, '+'), (600 * k + 600, '-')]);
    assert_eq!(seen[&spin.path], copies.take(9).collect::<Vec<_>>());
    // One pillar, refreshed at each fire, its hits at its add and in the first tick at or past each
    // 0.5 s on.
    let refreshed = (40..3_000).step_by(40).map(|ms| (ms, '~'));
    let pillars: Vec<_> = [(0, '+')].into_iter().chain(refreshed).collect();
    assert_eq!(seen[&pillar], pillars);
    let ticks = (0..6).map(|k: u64| (500 * k).div_ceil(40) * 40);
    assert_eq!(hits[&mobs[1]], ticks.collect::<Vec<_>>());
    // The made-up pillars: the first goes in the first tick past its 0x142 though refreshed, and
    // comes anew at the next fire; the second's third fire adds a copy; the third is held twice.
    let times = |path: &str, what: char| -> Vec<u64> {
        let told = seen[path].iter().filter(|e| e.1 == what);
        told.map(|e| e.0).collect()
    };
    assert_eq!(times(&ends.path, '-'), [1_040, 2_080]);
    assert_eq!(times(&ends.path, '+'), [0, 1_040, 2_080]);
    let thirds: Vec<u64> = (0..3_000).step_by(120).collect();
    assert_eq!(times(&most.path, '+'), thirds);
    assert_eq!(times(&own.path, '+'), [0, 0]);
}

/// A Hydrakken's rampage pulls Alice and Bob, not Carol, with auras ending at their 0x142, then
/// stomps round its posed feet; rampages 16.6 s apart at least.
#[test]
fn the_installs_hydrakken_pulls_everyone_near_then_stomps_round_its_feet() {
    let Some(real) = installed() else { return };
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let players: Vec<EntityId> = (1..=3).map(|n| rig.join_seeded(n, most(1e6))).collect();
    let content = Arc::clone(&rig.instance().sim.content);
    let mut seed = titan_seed(&content, 4);
    seed.health = Some(seed.max_health * 0.15);
    hits_for(&mut seed, 10.0);
    draw_only(&mut seed, Some(35));
    let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let hydra = spawned.unwrap().mobs[0].clone();
    let (feet, yaw) = (hydra.position, hydra.yaw);
    let off = |ahead: f32, aside: f32| {
        let [x, _, z] = cells::turned([aside, 0.0, ahead], yaw);
        [feet[0] + x, feet[2] + z]
    };
    for (n, [x, z]) in [(1, off(3.0, 0.0)), (2, off(40.0, 0.0)), (3, off(0.0, 25.0))] {
        rig.place(n, x, z);
    }
    let rampages = |told: &[Outgoing]| {
        let mut events = to(told, 1).into_iter();
        events.any(
            |e| matches!(e, WorldEvent::MobAttack { mob, slot: 0, .. } if *mob == hydra.entity),
        )
    };
    let at = (40..6_000).step_by(40).find(|&ms| rampages(&rig.tick(ms)));
    let (at, mut seen) = (at.expect("a rampage"), Vec::new());
    run(&mut rig, at + 40..at + 2_200, &mut seen);
    let pulls = [
        npc("hydra_magnet_attract_effect"),
        npc("hydra_magnet_pulldown_effect"),
    ];
    // Its splitter, told on it in f0 for two ticks, and its auras in f1.
    let splitter = npc("hydra_magnet_splitter");
    let (mut pulled, mut adds, mut split) = (BTreeMap::new(), 0, BTreeMap::new());
    let mut auras = BTreeSet::new();
    for (ms, event) in &seen {
        match event {
            WorldEvent::EffectAdded {
                holder,
                effect,
                prefab,
                map,
                ..
            } if *holder == hydra.entity && *prefab == splitter => {
                assert!(*ms == at + 40 && *map == EffectMap::F0);
                split.insert(*effect, *ms);
            }
            WorldEvent::EffectAdded {
                holder,
                effect,
                map,
                ..
            } if *holder == hydra.entity => {
                assert!(*ms == at + 40 && *map == EffectMap::F1);
                auras.insert(*effect);
            }
            WorldEvent::EffectAdded {
                holder,
                effect,
                prefab,
                caster,
                ..
            } if pulls.contains(prefab) => {
                assert!(*ms == at + 40 && *caster == hydra.entity && players.contains(holder));
                pulled.insert(*effect, *ms);
                adds += 1;
            }
            WorldEvent::EffectRemoved { effect, .. } if split.contains_key(effect) => {
                assert_eq!(ms - split.remove(effect).unwrap(), 80);
            }
            WorldEvent::EffectRemoved { effect, .. } => {
                let lasted = ms - pulled.remove(effect).unwrap();
                assert!((2_000..=2_040).contains(&lasted), "{lasted}");
            }
            WorldEvent::PlayerHurt { .. } => panic!("pushed while pulled at {ms}"),
            _ => {}
        }
    }
    assert!(adds == 6 && pulled.is_empty() && split.is_empty() && auras.len() == 2);
    // Held at its origin, Alice and Bob; the stomps by the bones its keys name, as it plays.
    for n in [1, 2] {
        rig.place(n, feet[0], feet[2]);
    }
    seen.clear();
    run(&mut rig, at + 2_200..at + 6_000, &mut seen);
    let stomp = npc("hydra_stomp_damage");
    let blast = content
        .prefabs
        .get(&stomp)
        .and_then(|p| p.explosion.as_deref());
    let hit = &blast.unwrap().hit.hit;
    let damage = hit.flat as f64 + f64::from(hit.factor) * 10.0;
    let rampage = content
        .keys
        .get("npc/shadowtitan/hydra", "rampage")
        .unwrap();
    let on = |bone: &str, ms: u64, spot: [f32; 3]| {
        let pose = rampage.pose(bone, (ms - at) as f32 / 1000.0).unwrap();
        let offset = cells::turned(pose.position.map(|axis| axis * 2.0), yaw);
        (0..3).all(|k| (spot[k] - feet[k] - offset[k]).abs() < 1e-2)
    };
    let (mut feet_hit, mut hurt) = ([0, 0], BTreeMap::new());
    for (ms, event) in &seen {
        match event {
            WorldEvent::AbilityEntitySpawned(view) if view.prefab == stomp => {
                let left = on("VFX_foot_L", *ms, view.position);
                let right = on("VFX_foot_R", *ms, view.position);
                assert!(left != right, "{view:?}");
                feet_hit[usize::from(right)] += 1;
            }
            WorldEvent::PlayerHurt {
                victim,
                attacker,
                amount,
                ..
            } => {
                let cut = (-1e-3..1.0).contains(&(damage - amount));
                assert!(*attacker == hydra.entity && cut, "{amount} of {damage}");
                *hurt.entry(*victim).or_insert(0) += 1;
            }
            _ => {}
        }
    }
    assert_eq!(feet_hit, [3, 2]);
    assert_eq!(hurt, BTreeMap::from([(players[0], 5), (players[1], 5)]));
    // The auras go at their 0x142, 3 s after their add.
    let ended = seen.iter().filter_map(|(ms, event)| match event {
        WorldEvent::EffectRemoved { effect, .. } if auras.contains(effect) => Some(*ms),
        _ => None,
    });
    assert_eq!(ended.collect::<Vec<_>>(), [at + 3_080; 2]);
    // For 100 s past the first's pulls, each rampage brings its six and its two auras alone.
    let end = at + 100_200;
    seen.clear();
    run(&mut rig, at + 6_000..end, &mut seen);
    let (mut begins, mut fired, mut auras) = (vec![at], BTreeMap::new(), BTreeMap::new());
    for (ms, event) in &seen {
        match event {
            WorldEvent::MobAttack { mob, slot: 0, .. } if *mob == hydra.entity => begins.push(*ms),
            WorldEvent::EffectAdded { holder, prefab, .. }
                if *holder == hydra.entity && *prefab == splitter => {}
            WorldEvent::EffectAdded { holder, .. } if *holder == hydra.entity => {
                *auras.entry(*ms).or_insert(0) += 1;
            }
            WorldEvent::EffectAdded { prefab, .. } if pulls.contains(prefab) => {
                *fired.entry(*ms).or_insert(0) += 1;
            }
            WorldEvent::EffectRefreshed { component, .. } if *component == PULL_COMPONENT => {
                *fired.entry(*ms).or_insert(0) += 1;
            }
            _ => {}
        }
    }
    let expected: BTreeMap<u64, i32> = (begins[1..].iter())
        .filter(|&&begin| begin + 40 < end)
        .map(|begin| (begin + 40, 6))
        .collect();
    assert!(
        begins.windows(2).all(|w| w[1] - w[0] >= 16_600),
        "{begins:?}"
    );
    assert!(
        begins.len() > 5 && fired == expected,
        "{begins:?} {fired:?}"
    );
    let two = expected
        .keys()
        .map(|ms| (*ms, 2))
        .collect::<BTreeMap<u64, i32>>();
    assert_eq!(auras, two);
}

/// A Dreadnought's salvo shields it from physical hits for 6 s, its 24 rockets leave its posed pods
/// and burst on Bob, and their fire pulses every 0.5 s until 60 s.
#[test]
fn the_installs_dreadnought_shields_itself_at_its_salvo_whose_rockets_burst_and_burn() {
    let Some(real) = installed() else { return };
    let typed = |path: &str, damage_type| {
        let mut blast = blast_with(path, 6.0, 1, MARK);
        blast.explosion.as_mut().unwrap().hit.hit.damage_type = damage_type;
        blast
    };
    let (physical, spell) = ("abilities/test/physical", "abilities/test/spell");
    let piercing = "abilities/test/piercing";
    let mut pierces = typed(piercing, 0);
    pierces.explosion.as_mut().unwrap().hit.hit.passes_shields = true;
    let made = [
        typed(physical, 0),
        typed(spell, 1),
        pierces,
        bare(MARK, 1.0),
    ];
    let mut rig = titan_rig(real, made.into());
    let (alice, bob) = (rig.join_seeded(1, most(1e6)), rig.join_seeded(2, most(1e6)));
    let content = Arc::clone(&rig.instance().sim.content);
    let npc = |path: &str| prefab_key(&format!("abilities/npc/shadowtitan/dreadnought_{path}"));
    let mut seed = titan_seed(&content, 5);
    seed.health = Some(seed.max_health * 0.7);
    hits_for(&mut seed, 10.0);
    draw_only(&mut seed, Some(7));
    let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let titan = spawned.unwrap().mobs[0].clone();
    let (feet, yaw, id) = (titan.position, titan.yaw, titan.entity);
    let off = |ahead: f32| [feet[0] + ahead * yaw.sin(), feet[2] + ahead * yaw.cos()];
    let ([ax, az], [bx, bz]) = (off(4.0), off(-60.0));
    rig.place(1, ax, az);
    rig.place(2, bx, bz);
    let salvoes = |told: &[Outgoing]| {
        let mut events = to(told, 1).into_iter();
        events.any(|e| matches!(e, WorldEvent::MobAttack { mob, slot: 0, .. } if *mob == id))
    };
    let at = (40..6_000).step_by(40).find(|&ms| salvoes(&rig.tick(ms)));
    let (at, mut seen) = (at.expect("a salvo"), Vec::new());
    let (spawn, area) = (npc("immunity_medium_spawn"), npc("salvo_effect_area"));
    let (mut areas, mut fire) = (Vec::new(), None);
    for ms in (at + 40..at + 14_000).step_by(40) {
        let blast = |path| EntitySpawn::new(path, feet, alice);
        let by_hand = |instance: &mut Instance, now| {
            instance.apply_effect((id, id, None), &spawn, Via::Hit, now)
        };
        let mut told = Vec::new();
        match ms - at {
            280 => rig.instance().sim.dice = Dice::landing_at(0.75),
            1_000 | 6_480 => drop(rig.spawn(blast(physical), ms)),
            1_040 => drop(rig.spawn(blast(spell), ms)),
            5_280 => told = rig.outside(ms, by_hand),
            10_800 => {
                rig.instance().sim.dice = Dice::landing_at(0.75);
                told = rig.outside(ms, by_hand);
            }
            11_000 => {
                let classed = DamageInfo {
                    flat: 300,
                    damage_type: 4,
                    ..DamageInfo::DEFAULT
                };
                let strike = Strike::Ability;
                let (session, now) = (SessionId(1), rig.at(ms));
                let struck = rig
                    .registry
                    .strike(session, strike, Some(&classed), now, &|_| true);
                told = struck.unwrap().events;
            }
            11_040 => drop(rig.spawn(blast(piercing), ms)),
            _ => {}
        }
        told.extend(rig.tick(ms));
        let events = to(&told, 1).into_iter().cloned();
        seen.extend(events.map(|event| (ms - at, event)));
        let landed = born(&told).into_iter().filter(|view| view.prefab == area);
        areas.extend(landed.map(|view| (ms, view.entity, view.position)));
        if areas.len() < 24 || fire.is_some() {
            continue;
        }
        // Bob 2 off a fire of the last tick, as far from the others as he may stand.
        let gap = |[x, z]: [f32; 2], other: [f32; 3]| (x - other[0]).hypot(z - other[2]);
        let last = areas.iter().filter(|fired| fired.0 == ms);
        let spots = last.flat_map(|&(_, fired, [x, _, z])| {
            let around = (0..16u8).map(|n| f32::from(n) * TAU / 16.0);
            around.map(move |turn| (fired, [x + 2.0 * turn.sin(), z + 2.0 * turn.cos()]))
        });
        let room = |(fired, spot): &(EntityId, [f32; 2])| {
            let others = areas.iter().filter(|other| other.1 != *fired);
            let gaps = others.map(|other| gap(*spot, other.2));
            gaps.fold(f32::MAX, f32::min)
        };
        let best = spots.max_by(|a, b| room(a).total_cmp(&room(b))).unwrap();
        assert!(room(&best) > 4.0, "{areas:?}");
        rig.place(2, best.1[0], best.1[1]);
        fire = Some((ms - at, best.0));
    }
    let tick = |ms: u64| seen.iter().filter(move |seen| seen.0 == ms);
    let tick = |ms: u64| tick(ms).map(|seen| &seen.1);
    // Its shields: physical at its key, gone in the first tick past 6 s on (so its spawn's copy
    // held); by hand, none 5 s on and one 10.5 s on, physical by the same dice.
    let shields = [
        npc("immunity_medium_physical"),
        npc("immunity_medium_spell"),
    ];
    let shielded = |(ms, event): &(u64, WorldEvent)| match event {
        WorldEvent::EffectAdded { effect, prefab, .. } if shields.contains(prefab) => {
            Some((*ms, *effect, prefab.clone()))
        }
        _ => None,
    };
    let added: Vec<(u64, EntityId, String)> = seen.iter().filter_map(shielded).collect();
    let starts: Vec<u64> = added.iter().map(|add| add.0).collect();
    let shield = added[0].1;
    assert!(starts == [280, 10_800] && added.iter().all(|add| add.2 == shields[0]));
    let ends =
        |e: &WorldEvent| matches!(e, WorldEvent::EffectRemoved { effect, .. } if *effect == shield);
    let removed = (6_240..=6_400).find(|&ms| tick(ms).any(ends));
    assert_eq!(removed, Some(6_320));
    let cooled = |(ms, e): &(u64, WorldEvent)| match e {
        WorldEvent::MobCooled {
            mob,
            path,
            effect: true,
            ..
        } if *mob == id => Some((*ms, path.clone())),
        _ => None,
    };
    let cooled: Vec<(u64, String)> = seen.iter().filter_map(cooled).collect();
    assert_eq!(cooled, [(10_280, spawn.clone())]);
    // Alice's physical blast under the first and her type-4 strike under the second take
    // nothing and show the shield, the blast marking it; her spell blast and her f24 one take what
    // her physical one takes after the shield.
    let shows = |e: &WorldEvent, shield: EntityId| match e {
        WorldEvent::DamageModified { holder, effect } => *holder == id && *effect == shield,
        _ => false,
    };
    let mark = prefab_key(MARK);
    let marks = |e: &WorldEvent| match e {
        WorldEvent::EffectAdded { holder, prefab, .. } => *holder == id && *prefab == mark,
        _ => false,
    };
    let nothing =
        |e: &WorldEvent| matches!(e, WorldEvent::NothingDealt { target, .. } if *target == id);
    let took = |ms: u64| {
        tick(ms).find_map(|e| match e {
            WorldEvent::MobHit { mob, amount, .. } if *mob == id => Some(*amount),
            _ => None,
        })
    };
    for (cut, (_, shield, _)) in [1_040, 11_000].into_iter().zip(&added) {
        assert_eq!(tick(cut).filter(|e| shows(e, *shield)).count(), 1);
        assert!(tick(cut).any(nothing) && took(cut).is_none());
    }
    assert!(tick(1_040).any(marks));
    let full = took(6_520).unwrap();
    assert!(full > 0.0 && took(1_080) == Some(full) && took(11_080) == Some(full));
    // 24 rockets, each at its key's tick, from the pod its spawner names posed then.
    let creature = content.prefabs.get("npc/shadowtitan/dreadnought").unwrap();
    let timed = content.prefabs.get(&npc("salvo")).unwrap().timed.clone();
    let timed = timed.unwrap();
    let times = content.keys.get(&creature.path, &timed.begin).unwrap();
    let pod = |key: &str| {
        let mut keys = creature.text_keys.iter();
        let entry = keys.find(|entry| entry.key.eq_ignore_ascii_case(key))?;
        match &content.prefabs.get(&entry.effect)?.effect.as_ref()?.detail {
            EffectDetail::Spawn(spawn) if spawn.throw.is_some() => spawn.bone.clone(),
            _ => None,
        }
    };
    let keys = (0..256).filter_map(|n| times.nth(n));
    let keys = keys.take_while(|(t, _)| f64::from(*t) < timed.lasts());
    let pods: Vec<(f32, String)> = keys.filter_map(|(t, key)| Some((t, pod(key)?))).collect();
    let rocket = npc("salvo_effect_projectile");
    let rockets = seen.iter().filter_map(|(ms, e)| match e {
        WorldEvent::AbilityEntitySpawned(view) if view.prefab == rocket && *ms < 6_000 => {
            Some((*ms, view.entity, view.position))
        }
        _ => None,
    });
    let mut rockets: Vec<(u64, EntityId, [f32; 3])> = rockets.collect();
    rockets.sort_unstable_by_key(|&(ms, rocket, _)| (ms, rocket));
    assert_eq!((rockets.len(), pods.len()), (24, 24));
    for ((ms, _, from), (key, pod)) in rockets.iter().zip(&pods) {
        let elapsed = *ms as f32 / 1_000.0;
        assert!((0.0..0.041).contains(&(elapsed - key)), "{elapsed} {key}");
        let posed = times.pose(pod, elapsed).unwrap().position;
        let posed = cells::turned(posed.map(|axis| axis * 0.9), yaw);
        let near = (0..3).all(|k| (from[k] - feet[k] - posed[k]).abs() < 1e-2);
        assert!(near, "{pod} at {elapsed}");
    }
    // Bob takes the burst a tick after the fire lands, then its pulse on each tick past every 0.5 s
    // from the last (none caught up).
    let (landed, fired) = fire.expect("24 fires");
    let damage = |hit: &DamageInfo| hit.flat as f64 + f64::from(hit.factor) * 10.0;
    let burst = content.prefabs.get(&npc("salvo_effect_explosion")).unwrap();
    let burst = damage(&burst.explosion.as_deref().unwrap().hit.hit);
    let pulse = content.prefabs.get(&npc("salvo_effect_damage")).unwrap();
    let Some(EffectDetail::Damage(pulse)) = pulse.effect.as_ref().map(|e| &e.detail) else {
        panic!("the fire's damage");
    };
    let pulse = damage(&pulse.start.hit);
    let hurts = |(ms, e): &(u64, WorldEvent)| match e {
        WorldEvent::PlayerHurt {
            victim,
            form,
            amount,
            ..
        } if *victim == bob => Some((*ms, matches!(form, HitForm::Effect { .. }), *amount)),
        _ => None,
    };
    let hurt: Vec<(u64, bool, f64)> = seen.iter().filter_map(hurts).collect();
    let cut = |expected: f64, amount: f64| (-1e-3..1.0).contains(&(expected - amount));
    let (first, pulses) = (hurt[0], &hurt[1..]);
    assert!(
        first.0 == landed + 40 && !first.1 && cut(burst, first.2),
        "{hurt:?}"
    );
    assert!(pulses.len() >= 9 && pulses.iter().all(|hit| hit.1 && cut(pulse, hit.2)));
    let times = std::iter::once(landed).chain(pulses.iter().map(|hit| hit.0));
    let times: Vec<u64> = times.collect();
    assert!(times.windows(2).all(|w| w[1] - w[0] == 520), "{hurt:?}");
    // The fire goes in the first tick past 60 s.
    rig.place(2, bx, bz);
    let mut later = Vec::new();
    run(&mut rig, at + 14_000..at + landed + 60_080, &mut later);
    let gone = later.iter().find(|(_, e)| match e {
        WorldEvent::AbilityEntityGone { entity, .. } => *entity == fired,
        _ => false,
    });
    assert_eq!(gone.map(|(ms, _)| ms - at - landed), Some(60_040));
}

/// A Dreadnought's stomp, skewer and blast hit from its posed bones (OBSERVED 103-463 capture: one
/// wedge hit of its blast).
#[test]
fn the_installs_dreadnought_stomps_skewers_and_blasts_from_its_posed_bones() {
    let Some(real) = installed() else { return };
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let players: Vec<EntityId> = (1..=3).map(|n| rig.join_seeded(n, most(1e6))).collect();
    let content = Arc::clone(&rig.instance().sim.content);
    let npc = |path: &str| prefab_key(&format!("abilities/npc/shadowtitan/dreadnought_{path}"));
    let creature = content.prefabs.get("npc/shadowtitan/dreadnought").unwrap();
    let state = |used: &str| {
        let timed = content.prefabs.get(&npc(used)).unwrap().timed.as_deref();
        content
            .keys
            .get(&creature.path, &timed.unwrap().begin)
            .unwrap()
    };
    let shaped = |path: &str| match &content.prefabs.get(&npc(path)).unwrap().effect {
        Some(effect) => match &effect.detail {
            EffectDetail::ShapedHit(shaped) => shaped.as_ref().clone(),
            _ => panic!("{path}"),
        },
        None => panic!("{path}"),
    };
    // Whether `amount` is the hit of the shaped hit at `path`, PD 10, within a point.
    let deals = |path: &str, amount: f64| {
        let hit = shaped(path).hit.hit;
        (-1e-3..1.0).contains(&(hit.flat as f64 + f64::from(hit.factor) * 10.0 - amount))
    };
    let off = |feet: [f32; 3], yaw: f32, [aside, ahead]: [f32; 2]| {
        let [x, _, z] = cells::turned([aside, 0.0, ahead], yaw);
        [feet[0] + x, feet[2] + z]
    };
    // A Dreadnought at `health` drawing sequence `drawn` alone from `ms`, the players at `spots`
    // (aside, ahead) from it: it, where it stood at the end and Alice's events from its draw.
    let mut ms = 0;
    let mut fight = |rig: &mut Rig, (health, drawn), spots: &[[f32; 2]]| {
        let mut seed = titan_seed(&content, 5);
        seed.health = Some(seed.max_health * health);
        hits_for(&mut seed, 10.0);
        draw_only(&mut seed, Some(drawn));
        let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.at(ms));
        let titan = spawned.unwrap().mobs[0].clone();
        for (n, spot) in (1..).zip(spots) {
            let [x, z] = off(titan.position, titan.yaw, *spot);
            rig.place(n, x, z);
        }
        let draws = |told: &[Outgoing]| {
            let mut events = to(told, 1).into_iter();
            events.any(|e| matches!(e, WorldEvent::MobAttack { mob, .. } if *mob == titan.entity))
        };
        let mut span = (ms + 40..ms + 8_000).step_by(40);
        let (at, mut seen) = (span.find(|&t| draws(&rig.tick(t))).unwrap(), Vec::new());
        run(rig, at + 40..at + 6_000, &mut seen);
        ms = at + 6_000;
        let stood = rig.view().sim.at(titan.entity, rig.at(ms)).unwrap();
        rig.registry.despawn_mobs(SessionId(1), rig.at(ms)).unwrap();
        let seen: Vec<(u64, WorldEvent)> = seen.into_iter().map(|(t, e)| (t - at, e)).collect();
        (titan, stood, seen)
    };
    let hurt = |seen: &[(u64, WorldEvent)], who: EntityId| -> Vec<(u64, f64, Option<[f32; 3]>)> {
        let hurts = seen.iter().filter_map(|(t, e)| match e {
            WorldEvent::PlayerHurt {
                victim,
                amount,
                form: crate::combat::HitForm::Direct,
                push,
                ..
            } if *victim == who => Some((*t, *amount, *push)),
            _ => None,
        });
        hurts.collect()
    };
    // The tick from the draw that a key of `used` fires in, and how far in it is then.
    let key = |used: &str, event: &str| {
        let at = state(used).first(event).unwrap();
        let fires = |t: &u64| at <= Duration::from_millis(*t).as_secs_f32();
        let tick = (40..).step_by(40).find(fires).unwrap();
        (tick, Duration::from_millis(tick).as_secs_f32())
    };
    // The stomp: Bob 3 and Carol 7 out from the foot it stamps, on its far side from Alice.
    let (struck, stamp) = key("stomp", "VFX_stomp_FL");
    let foot = state("stomp").pose("AP_foot_FL", stamp).unwrap().position;
    let ([fx, _, fz], out) = (foot.map(|axis| axis * 0.9), foot[0].signum());
    let bob = [fx + 3.0 * out, fz];
    let spots = [[0.0, 4.6], bob, [bob[0] + 4.0 * out, fz]];
    let (titan, [x, _, z], seen) = fight(&mut rig, (0.9, 3), &spots);
    let stomp = |hit: &[(u64, f64, Option<[f32; 3]>)]| {
        hit.len() == 1 && hit[0].0 == struck && deals("stomp_effect_aoe_damage", hit[0].1)
    };
    let [alice, bob_hit] = [hurt(&seen, players[0]), hurt(&seen, players[1])];
    assert!(stomp(&alice) && stomp(&bob_hit) && hurt(&seen, players[2]).is_empty());
    let [bx, bz] = off(titan.position, titan.yaw, bob);
    let (away, push) = ([bx - x, bz - z], bob_hit[0].2.unwrap());
    let along = (away[0] * push[0] + away[1] * push[2]) / away[0].hypot(away[1]);
    assert!((along - push[0].hypot(push[2])).abs() < 1e-3, "{push:?}");
    // The skewer, and its wedge on the yaw alone against Alice's body.
    let (titan, stood, seen) = fight(&mut rig, (0.5, 10), &[[0.0, 4.5], [0.0, -60.0]]);
    let ((stab, into), alice) = (key("skewer", "VFX_skewer"), hurt(&seen, players[0]));
    let once = alice.len() == 1 && alice[0].0 == stab;
    assert!(once && deals("skewer_effect_damage", alice[0].1));
    let finder = shaped("skewer_effect_damage").finder;
    let (bone, offset, shape) = (finder.bone, finder.offset, finder.shape.unwrap());
    let pose = state("skewer").pose(&bone.unwrap(), into).unwrap();
    let [ax, az] = off(titan.position, titan.yaw, [0.0, 4.5]);
    let body = ([ax, GROUND + 0.6, az], [ax, GROUND + 0.9, az]);
    let meets = |turn| {
        let offset = crate::combat::rotate(turn, offset);
        let at = [0, 1, 2].map(|k| pose.position[k] * 0.9 + offset[k]);
        let sweep = crate::combat::Sweep::new([crate::combat::Anchor { at, turn }]);
        let (on_bone, sweep) = (true, sweep.map(Arc::new));
        let reach = MeleeReach {
            shape,
            on_bone,
            sweep,
        };
        reach.reaches_capsule(stood, Some(titan.yaw), body, Capsule::PLAYER.radius)
    };
    assert!(meets(pose.orientation) && !meets([0.0, 0.0, 0.0, 1.0]));
    // The blast: its splitter told for two ticks at its key, and one of its wedges on
    // Alice.
    let (titan, _, seen) = fight(&mut rig, (0.7, 6), &[[0.0, 3.0], [0.0, -60.0]]);
    let ((shot, _), splitter) = (key("blast", "VFX_blast"), npc("blast_effect_splitter"));
    let on = |e: &WorldEvent| match e {
        WorldEvent::EffectAdded {
            effect,
            holder,
            prefab,
            ..
        } => (*holder == titan.entity && *prefab == splitter).then_some(*effect),
        _ => None,
    };
    let (told, effect) = seen.iter().find_map(|(t, e)| Some((*t, on(e)?))).unwrap();
    let off = |e: &WorldEvent| matches!(e, WorldEvent::EffectRemoved { effect: gone, .. } if *gone == effect);
    let gone = seen.iter().find(|(_, e)| off(e)).map(|seen| seen.0);
    assert_eq!((told, gone), (shot, Some(shot + 80)));
    let alice = hurt(&seen, players[0]);
    let blast = |hit: &(u64, f64, _)| hit.0 == shot && deals("blast_effect_aoe_damage_l", hit.1);
    assert!(alice.len() == 1 && alice.iter().all(blast));
}

/// A Dreadnought's autocannon cone sweeps across Alice from its posed gun, and its incinerate hits
/// at every other key and sets four burns 15 out for 30 s.
#[test]
fn the_installs_dreadnought_sweeps_its_autocannon_and_incinerates_from_its_posed_bones() {
    let Some(real) = installed() else { return };
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let players: Vec<EntityId> = (1..=2).map(|n| rig.join_seeded(n, most(1e6))).collect();
    let content = Arc::clone(&rig.instance().sim.content);
    let npc = |path: &str| prefab_key(&format!("abilities/npc/shadowtitan/dreadnought_{path}"));
    let creature = content.prefabs.get("npc/shadowtitan/dreadnought").unwrap();
    let state = |used: &str| {
        let timed = content.prefabs.get(&npc(used)).unwrap().timed.as_deref();
        content
            .keys
            .get(&creature.path, &timed.unwrap().begin)
            .unwrap()
    };
    let effect = |path: &str| {
        content
            .prefabs
            .get(&npc(path))
            .and_then(|p| p.effect.clone())
    };
    // Whether `amount` is the start hit of the damage at `path`, PD 10, within a point.
    let deals = |path: &str, amount: f64| match effect(path).unwrap().detail {
        EffectDetail::Damage(damage) => {
            let hit = damage.start.hit;
            (-1e-3..1.0).contains(&(hit.flat as f64 + f64::from(hit.factor) * 10.0 - amount))
        }
        _ => false,
    };
    let off = |feet: [f32; 3], yaw: f32, [aside, ahead]: [f32; 2]| {
        let [x, _, z] = cells::turned([aside, 0.0, ahead], yaw);
        [feet[0] + x, feet[2] + z]
    };
    type Seen = Vec<(u64, Vec<WorldEvent>, ([f32; 3], f32))>;
    // A Dreadnought at `health` drawing sequence `drawn` alone from `ms`, Alice at `alice` (aside,
    // ahead) from it, Bob at `bob` from where it stands at its draw: it and, each tick from its
    // draw for `span` ms, the events to Alice and where it stands and faces.
    let mut ms = 0;
    let mut fight = |rig: &mut Rig, (health, drawn), [alice, bob]: [[f32; 2]; 2], span| {
        let mut seed = titan_seed(&content, 5);
        seed.health = Some(seed.max_health * health);
        hits_for(&mut seed, 10.0);
        draw_only(&mut seed, Some(drawn));
        let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.at(ms));
        let titan = spawned.unwrap().mobs[0].clone();
        let [x, z] = off(titan.position, titan.yaw, alice);
        rig.place(1, x, z);
        let [x, z] = off(titan.position, titan.yaw, [0.0, -60.0]);
        rig.place(2, x, z);
        let draws = |told: &[Outgoing]| {
            let mut events = to(told, 1).into_iter();
            events.any(|e| matches!(e, WorldEvent::MobAttack { mob, .. } if *mob == titan.entity))
        };
        let mut span_to_draw = (ms + 40..ms + 8_000).step_by(40);
        let at = span_to_draw.find(|&t| draws(&rig.tick(t))).unwrap();
        let stands = |rig: &Rig, t| {
            let sim = &rig.view().sim;
            let id = titan.entity;
            (sim.at(id, rig.at(t)).unwrap(), sim.yaw(id).unwrap())
        };
        let (feet, yaw) = stands(rig, at);
        let [x, z] = off(feet, yaw, bob);
        rig.place(2, x, z);
        let mut seen: Seen = Vec::new();
        for t in (at + 40..at + span).step_by(40) {
            let told = to(&rig.tick(t), 1).into_iter().cloned().collect();
            seen.push((t - at, told, stands(rig, t)));
        }
        ms = at + span;
        rig.registry.despawn_mobs(SessionId(1), rig.at(ms)).unwrap();
        (titan, seen)
    };
    let hurt = |seen: &Seen, who: EntityId| -> Vec<(u64, f64)> {
        let hurts = seen.iter().flat_map(|(t, told, _)| {
            told.iter().filter_map(move |e| match e {
                WorldEvent::PlayerHurt { victim, amount, .. } if *victim == who => {
                    Some((*t, *amount))
                }
                _ => None,
            })
        });
        hurts.collect()
    };
    // The tick from the draw that each key `event` of `used` fires in.
    let keys = |used: &str, event: &str| -> Vec<u64> {
        let times = state(used);
        let keys = (0..256).filter_map(|n| times.nth(n));
        let keys = keys.filter(|(_, key)| key.eq_ignore_ascii_case(event));
        keys.map(|(at, _)| {
            let fires = |t: &u64| at <= Duration::from_millis(*t).as_secs_f32();
            (40..).step_by(40).find(fires).unwrap()
        })
        .collect()
    };
    // The autocannon: Alice hit by every other copy, 0.32 s apart, while its cone sweeps across
    // her, after its key and before its end. Not pinned: the gun's offset, in world axes.
    let (_, seen) = fight(&mut rig, (0.9, 4), [[0.0, 8.0], [-8.0, 0.0]], 7_400);
    let fired = keys("autocannon", "VFX_autocannon")[0];
    let lasts = effect("autocannon_effect_spawn_aoe").unwrap().base.duration;
    let lasts = fired + u64::try_from(Duration::from_secs_f32(lasts).as_millis()).unwrap();
    let alice = hurt(&seen, players[0]);
    let hit: Vec<u64> = alice.iter().map(|hurt| hurt.0).collect();
    let (first, last) = (hit[0], hit[hit.len() - 1]);
    assert!(
        hit.len() >= 2 && fired < first && last + 80 < lasts,
        "{hit:?}"
    );
    assert!(hit.windows(2).all(|w| w[1] - w[0] == 320), "{hit:?}");
    let shot = |hurt: &(u64, f64)| deals("autocannon_effect_aoe_damage", hurt.1);
    assert!(alice.iter().all(shot) && hurt(&seen, players[1]).is_empty());
    // The incinerate: a hit at every other key, then four patches on an arc 15 out, each gone 30 s
    // on.
    let (_, seen) = fight(&mut rig, (0.5, 11), [[0.0, 6.0], [0.0, -60.0]], 33_600);
    let used = content
        .prefabs
        .get(&npc("incinerate"))
        .unwrap()
        .timed
        .as_ref();
    let used = Duration::from_secs_f64(used.unwrap().length).as_millis();
    let alice = hurt(&seen, players[0]);
    let alice = alice.iter().filter(|hurt| u128::from(hurt.0) < used);
    let flame = |hurt: &&(u64, f64)| deals("incinerate_effect_aoe_damage", hurt.1);
    assert!(alice.clone().all(|hurt| flame(&hurt)));
    let flames = keys("incinerate", "VFX_incinerate");
    let landed: Vec<u64> = flames.into_iter().step_by(2).collect();
    assert_eq!(alice.map(|hurt| hurt.0).collect::<Vec<_>>(), landed);
    let (burnt, patch) = (
        keys("incinerate", "VFX_burn")[0],
        npc("incinerate_effect_burn_target"),
    );
    let (_, told, (feet, yaw)) = seen.iter().find(|seen| seen.0 == burnt).unwrap();
    let gone: BTreeMap<EntityId, u64> = (seen.iter())
        .flat_map(|(t, told, _)| told.iter().map(move |e| (t, e)))
        .filter_map(|(t, e)| match e {
            WorldEvent::AbilityEntityGone { entity, .. } => Some((*entity, *t)),
            _ => None,
        })
        .collect();
    let mut angles = Vec::new();
    for e in told {
        let WorldEvent::AbilityEntitySpawned(view) = e else {
            continue;
        };
        let [dx, dy, dz] = [0, 1, 2].map(|k| view.position[k] - feet[k]);
        let out = (dx.hypot(dz) - 15.0).abs() < 1e-3 && dy.abs() < 1e-3;
        assert!(view.prefab == patch && out && gone.get(&view.entity) == Some(&(burnt + 30_040)));
        angles.push((dx.atan2(dz) - yaw).to_degrees());
    }
    let arc = [-22.5, -7.5, 7.5, 22.5];
    assert!(
        angles.len() == 4 && angles.iter().zip(arc).all(|(a, b)| (a - b).abs() < 1e-2),
        "{angles:?}"
    );
}

/// An event of a test's: when, what, whom it names, where and how much.
type Logged = (u64, String, EntityId, [f32; 3], f64);

/// What `seen` holds past `from`, timed from it: a mob's use, an entity's birth or a bullet's (by
/// its prefab) and going, an effect's add (by its prefab) and removal on its holder, a player's
/// hurt and death, a mob's birth (by its kind, with its most), move, hit or death, and removal.
fn log(seen: &[(u64, WorldEvent)], from: u64) -> Vec<Logged> {
    let mut log = Vec::new();
    for (ms, e) in seen.iter().filter(|seen| seen.0 > from) {
        let (what, id, at, amount) = match e {
            WorldEvent::MobAttack { mob, slot, .. } => ("used", *mob, [0.0; 3], f64::from(*slot)),
            WorldEvent::AbilityEntitySpawned(v) => (&*v.prefab, v.entity, v.position, 0.0),
            WorldEvent::BulletFired {
                bullet,
                prefab,
                origin,
                ..
            } => (&**prefab, *bullet, *origin, 0.0),
            WorldEvent::AbilityEntityGone { entity, position } => ("gone", *entity, *position, 0.0),
            WorldEvent::MobSpawned(v) => (&*v.kind, v.entity, v.position, v.max_health),
            WorldEvent::MobMoved { mob, position, .. } => ("moved", *mob, *position, 0.0),
            WorldEvent::MobHit {
                mob, amount, died, ..
            } => (
                ["struck", "killed"][usize::from(*died)],
                *mob,
                [0.0; 3],
                *amount,
            ),
            WorldEvent::MobRemoved { mob, position } => ("mob gone", *mob, *position, 0.0),
            WorldEvent::EffectAdded { holder, prefab, .. } => (&**prefab, *holder, [0.0; 3], 0.0),
            WorldEvent::EffectRemoved { holder, .. } => ("removed", *holder, [0.0; 3], 0.0),
            WorldEvent::PlayerHurt { victim, amount, .. } => ("hurt", *victim, [0.0; 3], *amount),
            WorldEvent::PlayerDied { victim, .. } => ("died", *victim, [0.0; 3], 0.0),
            _ => continue,
        };
        log.push((ms - from, what.to_owned(), id, at, amount));
    }
    log
}

/// The entries of `log` of `what`, naming `who` or, with none, anyone.
fn logged<'l>(log: &'l [Logged], what: &str, who: Option<EntityId>) -> Vec<&'l Logged> {
    let named = |e: &&Logged| e.1 == what && who.is_none_or(|who| e.2 == who);
    log.iter().filter(named).collect()
}

/// A Dreadnought's World Ender rings its moved mark and kills Bob through a 0x106
/// shield; an unmarked one finds a mark on its box's edge; the Daughter's backslash kills Carol.
#[test]
fn the_installs_dreadnought_drops_its_world_ender_on_its_mark_through_shield_and_save() {
    let Some(real) = installed() else { return };
    let mut shield = shield();
    shield.effect.as_mut().unwrap().base.duration = 60.0;
    let mut rig = titan_rig(real, vec![shield]);
    let alice = rig.join_seeded(1, most(1e6));
    let (bob, carol) = (rig.join_seeded(2, most(2e3)), rig.join_seeded(3, most(2e3)));
    let content = Arc::clone(&rig.instance().sim.content);
    // Whether an event names the stationary target that goes with `titan`, its id read from the
    // instance alone.
    let names_mark = |rig: &Rig, titan| {
        let mut marks = rig.view().sim.ents.marker.iter();
        let mark = marks.find(|(_, on)| **on == Marked::Mob(titan));
        let mark = mark.map(|(id, _)| format!("{id:?}"));
        move |e: &WorldEvent| {
            mark.as_ref()
                .is_some_and(|id| format!("{e:?}").contains(id.as_str()))
        }
    };
    // Floor `floor`'s Titan at 30 % using its slot `slot` alone, PD 10, born at `ms` beside the
    // first of `by`'s players, the mobs before it gone, marked at its birth spot or not, no one
    // told of its mark, its marks then put at `marks` (aside, up, ahead) from it if any, `by` at
    // (aside, ahead) from it: it, its first draw and what it drew within 8 s.
    let titan = |rig: &mut Rig,
                 (floor, slot): (usize, u8),
                 (marked, marks): (bool, &[[f32; 3]]),
                 ms,
                 by: &[(u64, [f32; 2])]| {
        let mut seed = titan_seed(&content, floor);
        seed.health = Some(seed.max_health * 0.3);
        hits_for(&mut seed, 10.0);
        let mut plan = (**seed.plan.as_ref().unwrap()).clone();
        for sequence in &mut plan.sequences {
            let alone = u32::from(sequence.moves[0].slot == slot);
            (sequence.weight, sequence.condition) = (alone, None);
        }
        (seed.plan, seed.marked) = (Some(Arc::new(plan)), marked);
        let (session, now) = (SessionId(by[0].0), rig.at(ms));
        rig.registry.despawn_mobs(session, now).unwrap();
        let spawned = rig.registry.spawn_mobs(session, seed, 1, now).unwrap();
        let (view, mut seen) = (spawned.mobs[0].clone(), Vec::new());
        let names = names_mark(rig, view.entity);
        assert!(!spawned.events.iter().any(|out| names(&out.event)));
        let sim = &rig.view().sim;
        let mut held = sim.ents.marker.iter();
        let mark = held.find(|(_, on)| **on == Marked::Mob(view.entity));
        let mark = mark.and_then(|(id, _)| sim.at(*id, now));
        assert_eq!(mark, marked.then_some(view.position));
        let at = |[aside, up, ahead]: [f32; 3]| {
            let [x, _, z] = cells::turned([aside, 0.0, ahead], view.yaw);
            [0, 1, 2].map(|k| view.position[k] + [x, up, z][k])
        };
        if !marks.is_empty() {
            rig.outside(ms, |instance, _| {
                instance.sim.unmark(Marked::Mob(view.entity));
                for &spot in marks {
                    instance.sim.mark(at(spot), Marked::Mob(view.entity));
                }
            });
        }
        for &(session, [aside, ahead]) in by {
            let [x, _, z] = cells::turned([aside, 0.0, ahead], view.yaw);
            rig.place(session, view.position[0] + x, view.position[2] + z);
        }
        run(rig, ms + 40..ms + 8_000, &mut seen);
        let at = logged(&log(&seen, ms), "used", Some(view.entity))[0].0 + ms;
        (view, at, seen)
    };
    rig.outside(0, |instance, now| {
        instance.apply_effect((bob, bob, None), SHIELD, Via::Hit, now)
    });
    let near = [(1, [0.0, 4.0]), (2, [25.0, 0.0]), (3, [-33.0, 0.0])];
    let moved = [[0.0, 0.0, 8.0]];
    let (dreadnought, at, mut seen) = titan(&mut rig, (5, 9), (true, &moved), 0, &near);
    let [x, _, z] = cells::turned(moved[0], dreadnought.yaw);
    let mark = [0, 1, 2].map(|k| dreadnought.position[k] + [x, 0.0, z][k]);
    let names = names_mark(&rig, dreadnought.entity);
    run(&mut rig, 8_000..at + 14_400, &mut seen);
    assert!(!seen.iter().any(|(_, e)| names(e)));
    // Its `Target` entries at rest and heading 0, whichever way it faces.
    let entries = ["worldender_effect_vfx", "worldender_projectile"];
    let entries = entries.map(|path| npc(&format!("dreadnought_{path}")));
    let rests = |e: &WorldEvent| match e {
        WorldEvent::AbilityEntitySpawned(view) if entries.contains(&view.prefab) => {
            Some(view.yaw == Some(0.0) && view.velocity.is_none_or(|v| v == [0.0; 3]))
        }
        _ => None,
    };
    let rests: Vec<bool> = seen.iter().filter_map(|(_, e)| rests(e)).collect();
    assert_eq!(rests, [true, true]);
    let seen = log(&seen, at);
    let born = |path: &str| logged(&seen, &npc(path), None);
    let gone = |id| logged(&seen, "gone", Some(id)).first().map(|gone| gone.0);
    // The reticle at the mark from its key, never removed.
    let [&(shown, _, reticle, spot, _)] = born("dreadnought_worldender_effect_vfx")[..] else {
        panic!("{seen:?}")
    };
    assert!((1_667..1_707).contains(&shown) && spot == mark);
    assert_eq!(gone(reticle), None);
    // The delay told on the Titan for 1 s, the ring born with it and gone 10 s on, which hits
    // Alice for 8 × PD each 0.5 s (the install's 8).
    let pulse = 80.0;
    let delay = npc("dreadnought_worldender_projectile_delay");
    let [&(added, ..)] = logged(&seen, &delay, Some(dreadnought.entity))[..] else {
        panic!("{seen:?}")
    };
    let removed = logged(&seen, "removed", Some(dreadnought.entity));
    assert!((3_600..3_640).contains(&added) && removed[0].0 == added + 1_000);
    let [&(ringed, _, ring, ..)] = born("dreadnought_worldender_aoe_area")[..] else {
        panic!("{seen:?}")
    };
    assert!(ringed == added && gone(ring) == Some(added + 10_040));
    let hurt = logged(&seen, "hurt", Some(alice));
    let burns: Vec<u64> = (hurt.iter())
        .filter_map(|e| (pulse - e.4).abs().lt(&1.0).then_some(e.0))
        .collect();
    assert!(burns.len() >= 19 && burns.iter().all(|&burn| burn < added + 10_040));
    let mut gaps = burns.windows(2).map(|w| w[1] - w[0]);
    assert!(gaps.all(|gap| (480..=520).contains(&gap)));
    // The bomb 19 over the mark as the delay ends; its blast kills Bob, his one hit.
    let [&(dropped, _, _, bomb, _)] = born("dreadnought_worldender_projectile")[..] else {
        panic!("{seen:?}")
    };
    assert!(dropped == added + 1_000 && bomb == [mark[0], mark[1] + 19.0, mark[2]]);
    let fell = |seen, who| {
        [
            logged(seen, "hurt", Some(who)),
            logged(seen, "died", Some(who)),
        ]
    };
    let fell = |seen, who| fell(seen, who).map(|entries| entries.len());
    let died = logged(&seen, "died", Some(bob))[0].0;
    assert!(fell(&seen, bob) == [1, 1] && (dropped + 1_600..dropped + 1_800).contains(&died));
    // Once it is gone, an unmarked one finds the mark on its box's edge, 1 over its feet, and not
    // the one 1.5 over them, nor its mark.
    let edges = [[0.0, 1.5, 0.0], [0.0, 1.0, 0.0]];
    let (later, _, seen) = titan(&mut rig, (5, 9), (false, &edges), at + 14_400, &near[..1]);
    let [x, y, z] = later.position;
    let seen = log(&seen, 0);
    let reticles = logged(&seen, &npc("dreadnought_worldender_effect_vfx"), None);
    let spots: Vec<[f32; 3]> = reticles.iter().map(|reticle| reticle.3).collect();
    assert_eq!(spots, [[x, y + 1.0, z]]);
    // The Daughter's backslash, 200 % of the most health with f24, kills Carol from whole.
    let daughter = content.prefabs.get("npc/shadowtitan/luna").unwrap();
    let backslash = npc("luna_sword_backslash");
    let swing = content.swings.get(&daughter.path, &backslash).unwrap();
    let pose = swing.at(swing.hit_windows()[0].0).unwrap().position;
    let scale = daughter.scale.unwrap_or(1.0);
    let carol_at = [(3, [pose[0] * scale, pose[2] * scale])];
    let (_, _, last) = titan(&mut rig, (6, 9), (false, &[]), at + 30_000, &carol_at);
    assert_eq!(fell(&log(&last, 0), carol), [1, 1]);
}

/// A Dreadnought leaps the high arc onto its mark at its `leap` event, hits Bob
/// for 6 × PD, leaves Dave at 1 by his death save, and rises in place with its target dead.
#[test]
fn the_installs_dreadnought_leaps_onto_its_mark_and_slams() {
    let Some(real) = installed() else { return };
    let lethal = "abilities/test/lethal";
    let mut blast = blast_with(lethal, 1.0, 1, "");
    let hit = &mut blast.explosion.as_mut().unwrap().hit.hit;
    (hit.flat, hit.passes_shields) = (1_000_000_000, true);
    let mut rig = titan_rig(real, vec![blast]);
    let (bob, carol) = (rig.join_seeded(2, most(1e6)), rig.join_seeded(3, most(1e6)));
    rig.join_seeded(1, most(1e6));
    let dave = rig.join_seeded(4, most(20.0));
    let content = Arc::clone(&rig.instance().sim.content);
    let titan = content.prefabs.get("npc/shadowtitan/dreadnought").unwrap();
    let gravity = -titan.gravity.unwrap();
    // A Dreadnought leaping alone, born at `ms` beside `by`'s first player, its spot marked 15
    // ahead, `by` at (aside, ahead) of it: it, the mark, what session 1 saw, its leap's begin.
    let leaper = |rig: &mut Rig, ms: u64, by: &[(u64, [f32; 2])]| {
        let mut seed = titan_seed(&content, 5);
        seed.health = Some(seed.max_health * 0.7);
        hits_for(&mut seed, 10.0);
        let mut plan = (**seed.plan.as_ref().unwrap()).clone();
        for sequence in &mut plan.sequences {
            sequence.weight = u32::from(sequence.moves[0].slot == 6);
        }
        seed.plan = Some(Arc::new(plan));
        let (session, now) = (SessionId(by[0].0), rig.at(ms));
        rig.registry.despawn_mobs(session, now).unwrap();
        let view = rig.registry.spawn_mobs(session, seed, 1, now).unwrap().mobs[0].clone();
        let at = |[aside, ahead]: [f32; 2]| {
            let [x, _, z] = cells::turned([aside, 0.0, ahead], view.yaw);
            [view.position[0] + x, view.position[1], view.position[2] + z]
        };
        let (mark, entity) = (at([0.0, 15.0]), view.entity);
        rig.outside(ms, |instance, _| {
            instance.sim.mark(mark, Marked::Mob(entity))
        });
        for &(session, spot) in by {
            rig.place(session, at(spot)[0], at(spot)[2]);
        }
        let mut seen = Vec::new();
        for ms in (ms + 40..ms + 8_000).step_by(40) {
            run(rig, ms..ms + 1, &mut seen);
            if (seen.iter()).any(|e| matches!(e.1, WorldEvent::MobAttack { slot: 6, .. })) {
                return (view, mark, seen, ms);
            }
        }
        panic!("no leap: {seen:?}")
    };
    let near = [
        (1, [0.0, 4.0]),
        (2, [6.0, 15.0]),
        (3, [-10.0, 15.0]),
        (4, [-4.0, 15.0]),
    ];
    let (view, mark, mut seen, began) = leaper(&mut rig, 0, &near);
    let id = view.entity;
    run(&mut rig, began + 40..began + 8_000, &mut seen);
    // The slow at its begin; at its jump the slow gone, the high arc at 25 onto the mark.
    let told = |seen: &[(u64, WorldEvent)], ms: u64, what: fn(&WorldEvent) -> bool| {
        seen.iter().any(|(t, e)| *t == ms && what(e))
    };
    let sheet = |e: &WorldEvent| matches!(e, WorldEvent::MobSheetChanged { .. });
    assert!(told(&seen, began, sheet));
    let leapt = |seen: &[(u64, WorldEvent)]| {
        (seen.iter()).find_map(|(t, e)| match e {
            WorldEvent::MobLeapt { velocity, .. } => Some((*t, *velocity)),
            _ => None,
        })
    };
    let (jumped, velocity) = leapt(&seen).unwrap();
    let ([vx, vy, vz], way) = (
        velocity,
        [mark[0] - view.position[0], mark[2] - view.position[2]],
    );
    let ground = vx.hypot(vz);
    assert!((began + 2_133..began + 2_173).contains(&jumped) && told(&seen, jumped, sheet));
    assert!((ground.hypot(vy) - 25.0).abs() < 0.01 && vy > ground);
    assert!((2.0 * vy * ground / gravity - 15.0).abs() < 0.1);
    assert!((vx * way[1] - vz * way[0]).abs() < 0.01);
    // Its yaw held from its jump; down beside the mark; Bob hit and pushed 15 up, Dave saved,
    // Carol not hit.
    let hurt = |who| {
        (seen.iter()).find_map(|(t, e)| match e {
            WorldEvent::PlayerHurt {
                victim,
                amount,
                push,
                saved,
                ..
            } if *victim == who => Some((*t, *amount, *push, saved.is_some())),
            _ => None,
        })
    };
    let (hit, amount, push, _) = hurt(bob).unwrap();
    assert!(hurt(carol).is_none() && (amount - 60.0).abs() < 0.5);
    assert!(push.is_some_and(|push| (push[1] - 15.0).abs() < 0.01));
    assert!(hurt(dave).is_some_and(|(t, _, _, saved)| t == hit && saved));
    // Its moves from its jump at `velocity` within `span` to its landing.
    let moves = |seen: &[(u64, WorldEvent)], span: std::ops::Range<u64>, velocity| {
        let moves = seen.iter().filter(|(t, _)| span.contains(t));
        let moves = moves.filter_map(|(_, e)| match e {
            WorldEvent::MobMoved {
                yaw,
                velocity,
                position,
                ..
            }
            | WorldEvent::MobPosition {
                yaw,
                velocity,
                position,
                ..
            } => Some((*yaw, *velocity, *position)),
            _ => None,
        });
        let mut from = moves
            .skip_while(|&(_, v, _)| v != velocity)
            .collect::<Vec<_>>();
        let landed = from.iter().position(|&(_, v, _)| v == [0.0; 3]).unwrap();
        from.truncate(landed + 1);
        from
    };
    let flown = moves(&seen, jumped..hit + 200, velocity);
    let landed = flown.last().unwrap().2;
    assert!(crate::mobs::angle_between(flown[0].0, vx.atan2(vz)) < 1e-3);
    assert!(flown.iter().all(|&(yaw, ..)| yaw == flown[0].0));
    let motion = |e: &WorldEvent| match e {
        WorldEvent::MobMoved { mob, .. }
        | WorldEvent::MobPosition { mob, .. }
        | WorldEvent::MobVelocity { mob, .. } => *mob == id,
        _ => false,
    };
    let motions = |t: u64| seen.iter().filter(|(at, e)| *at == t && motion(e)).count();
    assert!((jumped..=hit).step_by(40).all(|t| motions(t) <= 2));
    let short = [mark[0] - way[0] / 30.0, mark[2] - way[1] / 30.0];
    assert!((landed[0] - short[0]).hypot(landed[2] - short[1]) <= 1.0);
    // Its next leap 15 s from its begin at the soonest; none once the mark is gone.
    run(&mut rig, began + 8_000..began + 21_000, &mut seen);
    let leaps = |seen: &[(u64, WorldEvent)]| {
        let leaps = seen
            .iter()
            .filter(|(_, e)| matches!(e, WorldEvent::MobAttack { slot: 6, .. }));
        leaps.map(|(t, _)| *t).collect::<Vec<_>>()
    };
    assert!(matches!(leaps(&seen)[..], [_, again] if again >= began + 15_000));
    rig.outside(0, |instance, _| instance.sim.unmark(Marked::Mob(id)));
    run(&mut rig, began + 21_000..began + 38_000, &mut seen);
    assert_eq!(leaps(&seen).len(), 2);
    // Bob its target, dead before its jump, Alice beyond its search: up at 10, down where it stood.
    for gone in [3, 4] {
        rig.registry.leave(&mut rig.store, SessionId(gone)).unwrap();
    }
    let far = [(2, [0.0, 4.0]), (1, [0.0, -60.0])];
    let (view, _, _, began) = leaper(&mut rig, began + 38_000, &far);
    let bob_at = rig.view().sim.at(bob, rig.at(began)).unwrap();
    drop(rig.spawn(EntitySpawn::new(lethal, bob_at, view.entity), began + 40));
    let mut seen = Vec::new();
    run(&mut rig, began + 40..began + 8_000, &mut seen);
    let (jumped, velocity) = leapt(&seen).unwrap();
    let died =
        |e: &WorldEvent| matches!(e, WorldEvent::PlayerDied { victim, .. } if *victim == bob);
    assert!(seen.iter().any(|(t, e)| *t < jumped && died(e)));
    assert_eq!(velocity, [0.0, 10.0, 0.0]);
    let flown = moves(&seen, jumped..began + 8_000, velocity);
    let (stood, landed) = (flown[0].2, flown.last().unwrap().2);
    assert!((landed[0] - stood[0]).hypot(landed[2] - stood[2]) < 0.01);
}

/// The Daughter's crest from her posed `VFX_L_hand` bears a Sawblade that cuts every other copy,
/// breaks at Bob's fifth hit and goes 1 s after her death.
#[test]
fn the_installs_daughter_flings_a_crest_that_lands_as_a_sawblade_that_stands_cuts_and_breaks() {
    let Some(real) = installed() else { return };
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let most = most(1e6);
    let alice = rig.join_seeded(1, most);
    let _ = (rig.join_seeded(2, most), rig.join_seeded(3, most));
    let content = Arc::clone(&rig.instance().sim.content);
    let mut seed = titan_seed(&content, 6);
    hits_for(&mut seed, 10.0);
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    for sequence in &mut plan.sequences {
        let alone = u32::from(sequence.moves[0].slot == 14);
        (sequence.weight, sequence.condition) = (alone, None);
        sequence.moves[0].cooldown = Duration::from_secs(600);
    }
    (seed.plan, seed.ai) = (Some(Arc::new(plan)), seed.ai.chasing_at(0.0));
    seed.tags.push(crate::mobs::NO_ROTATE_TAG.to_owned());
    let path = seed.prefab.as_ref().unwrap().path.clone();
    let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let daughter = spawned.unwrap().mobs[0].clone();
    let (her, [x0, y0, z0], yaw) = (daughter.entity, daughter.position, daughter.yaw);
    // Where `ahead` of her is, or of `from` and its `aside`.
    let spot = |from: [f32; 3], aside: f32, ahead: f32| {
        let [x, _, z] = cells::turned([aside, 0.0, ahead], yaw);
        [from[0] + x, from[2] + z]
    };
    let put = |rig: &mut Rig, session, [x, z]: [f32; 2]| rig.place(session, x, z);
    put(&mut rig, 1, spot([x0, y0, z0], 0.0, 8.0));
    put(&mut rig, 2, spot([x0, y0, z0], 60.0, -60.0));
    put(&mut rig, 3, spot([x0, y0, z0], -60.0, -60.0));
    let mut seen = Vec::new();
    run(&mut rig, 40..6_000, &mut seen);
    let told = log(&seen, 0);
    let times = |told: &[Logged], what: &str, who| -> Vec<u64> {
        logged(told, what, who).iter().map(|e| e.0).collect()
    };
    let at = times(&told, "used", Some(her));
    // Her crest leaves her posed hand at its key and hits Alice, whole, for 5 × PD.
    let (crest, fling) = (npc("luna_hands_fling_bullet"), npc("luna_hands_fling"));
    let crests = logged(&told, &crest, None);
    let (shot, _, bullet, origin, _) = crests[0].clone();
    let hand = content.shots.get(&path, &fling).unwrap().shots[0].origin;
    let scale = content.prefabs.get(&path).unwrap().scale.unwrap();
    let posed = cells::turned(hand.map(|k| k * scale), yaw);
    let posed = (0..3).all(|k| (origin[k] - [x0, y0, z0][k] - posed[k]).abs() < 1e-3);
    assert!(at.len() == 1 && crests.len() == 1 && (733..773).contains(&(shot - at[0])) && posed);
    let hurt = logged(&told, "hurt", Some(alice));
    let factor = content.prefabs.get(&crest).unwrap().hits[0].2.hit.factor;
    assert!((hurt[0].4 - f64::from(10.0 * factor)).abs() < 1.0);
    let whole = seen.iter().find_map(|(_, e)| match e {
        WorldEvent::PlayerHurt {
            amount: a,
            health_after: h,
            ..
        } => Some(a + h),
        _ => None,
    });
    // Where it stops, a Sawblade of hers at its prefab's MaxHealth, telling level −1.
    let disks = logged(&told, "moon_disk", None);
    let (born, _, first, landed, max) = disks[0].clone();
    let rest = logged(&told, "gone", Some(bullet))[0].3;
    let hers = |e: &(u64, WorldEvent)| match &e.1 {
        WorldEvent::MobSpawned(v) => v.owner == Some(her) && v.level == Some(-1),
        _ => false,
    };
    let rested = (0..3).all(|k| (rest[k] - landed[k]).abs() < 1e-2);
    assert!(disks.len() == 1 && max == 5.0 && rested && seen.iter().any(hers));
    // Alice, in it, holds one of its 5.5 % copies at a time, each 0.2 s, the next at its fire a
    // tick later; every other one hurts her, the rest in her hit window, in her name.
    let touch = prefab_key("abilities/npc/affixes/sawblade_damage_effect");
    let mut adds = times(&told, &touch, Some(alice));
    adds.retain(|ms| *ms <= born + 1_000);
    let removed = times(&told, "removed", Some(alice));
    let cut = |e: &&&Logged| e.0 <= born + 1_000 && (e.4 / whole.unwrap() - 0.055).abs() < 1e-6;
    let cuts: Vec<u64> = hurt[1..].iter().filter(cut).map(|e| e.0).collect();
    let next = |w: &[u64]| w[1] - w[0] == 240 && removed.contains(&(w[0] + 200));
    assert!(adds.len() >= 4 && adds.windows(2).all(next), "{adds:?}");
    let other = |w: &[u64]| w[1] - w[0] == 480;
    assert!(
        cuts.len() >= 2 && cuts.windows(2).all(other),
        "{cuts:?} {adds:?}"
    );
    let named = |seen: &[(u64, WorldEvent)], ms: u64| {
        seen.iter().find_map(|(at, e)| match e {
            WorldEvent::PlayerHurt {
                victim, attacker, ..
            } if *at == ms && *victim == alice => Some(*attacker),
            _ => None,
        })
    };
    assert!(
        cuts.iter().all(|ms| named(&seen, *ms) == Some(her)),
        "{cuts:?}"
    );
    // Bob hits it once. With Alice 5 from it and Bob 20, it stands where it landed.
    let strike = |rig: &mut Rig, s, flat, ms| {
        let mut blow = DamageInfo::DEFAULT;
        (blow.flat, blow.damage_type) = (flat, 0);
        let now = rig.at(ms);
        let out = rig
            .registry
            .strike(SessionId(s), Strike::Ability, Some(&blow), now, &|_| true);
        let out = out.unwrap().events;
        let told: Vec<_> = to(&out, 1).into_iter().map(|e| (ms, e.clone())).collect();
        log(&told, 0)
    };
    let (mut hits, mine) = (Vec::new(), |e: &Logged| {
        (e.2 == first).then(|| (e.1.clone(), e.4))
    });
    put(&mut rig, 1, spot(landed, 0.0, 5.0));
    put(&mut rig, 2, spot(landed, 0.0, 1.0));
    let told = strike(&mut rig, 2, 1_000, born + 1_040);
    hits.extend(told.iter().filter_map(mine));
    put(&mut rig, 2, spot(landed, 0.0, 20.0));
    seen.clear();
    run(&mut rig, born + 1_040..born + 11_040, &mut seen);
    let told = log(&seen, 0);
    let moved = logged(&told, "moved", Some(first));
    let still = |e: &&Logged| e.3[0] == landed[0] && e.3[2] == landed[2] && e.3 == moved[0].3;
    assert!(moved.iter().all(still), "{moved:?}");
    let turned =
        |e: &&(u64, WorldEvent)| matches!(e.1, WorldEvent::MobTurned { mob, .. } if mob == first);
    let told_motion = moved.len() + seen.iter().filter(turned).count();
    assert!(told_motion <= 4, "{told_motion}");
    // Each of Bob's hits takes 1, and the fifth breaks it, 10 s after the first.
    put(&mut rig, 2, spot(landed, 0.0, 1.0));
    for k in 1..5 {
        let told = strike(&mut rig, 2, 1_000, born + 11_040 + 40 * k);
        hits.extend(told.iter().filter_map(mine));
    }
    let took = |k| (["struck", "killed"][usize::from(k == 4)].to_owned(), 1.0);
    assert_eq!(hits, (0..5).map(took).collect::<Vec<_>>());
    // Crests set down 40 and 20 from her, and 20 and 1 aside: one Sawblade gone at the next
    // tick, its 0x210's 30 passed, and two, which crowd apart.
    let ms = born + 12_000;
    let drop = |rig: &mut Rig, [x, z]: [f32; 2], ms| {
        let mut down = EntitySpawn::new(&crest, [x, GROUND + 3.0, z], her);
        (down.velocity, down.mob) = ([0.0, -5.0, 0.0], true);
        rig.spawn(down, ms)
    };
    // Alice clear of them, but within the 86 blocks a player is shown mobs (`mob_view_enter`).
    put(&mut rig, 1, spot([x0, y0, z0], 20.0, -30.0));
    put(&mut rig, 2, spot([x0, y0, z0], -60.0, 60.0));
    drop(&mut rig, spot([x0, y0, z0], 0.0, -40.0), ms);
    drop(&mut rig, spot([x0, y0, z0], 0.0, -20.0), ms);
    drop(&mut rig, spot([x0, y0, z0], 1.0, -20.0), ms);
    seen.clear();
    run(&mut rig, ms + 40..ms + 2_000, &mut seen);
    let told = log(&seen, 0);
    let mut disks = logged(&told, "moon_disk", None);
    let [fx, fz] = spot([x0, y0, z0], 0.0, -40.0);
    let far = |e: &&Logged| (e.3[0] - fx).hypot(e.3[2] - fz) < 0.5;
    let (first_far, _) = disks.iter().copied().partition::<Vec<_>, _>(far);
    disks.retain(|e| !far(e));
    let [(went, _, far, _, _)] = &first_far[..] else {
        panic!("{first_far:?}");
    };
    assert_eq!(times(&told, "mob gone", Some(*far)), [went + 40]);
    let ((_, _, second, at, _), [sx, sz]) = (disks[0].clone(), spot([x0, y0, z0], 0.0, -20.0));
    assert!(disks.len() == 2 && (at[0] - sx).hypot(at[2] - sz) < 0.5);
    let pushed = |id| {
        let pushed =
            |e: &(u64, WorldEvent)| matches!(e.1, WorldEvent::MobPushed { mob, .. } if mob == id);
        seen.iter().any(pushed)
    };
    assert!(pushed(second) && pushed(disks[1].2));
    // They go 1 s after her death, with no death or experience of their own; a crest set down
    // then bears nothing. Alice in one is hurt by it in no one's name once she is gone, 80 ms
    // after her death.
    put(&mut rig, 3, spot([x0, y0, z0], 0.0, 1.0));
    let killed = strike(&mut rig, 3, 1_000_000_000_000, ms + 2_000);
    assert_eq!(times(&killed, "killed", Some(her)).len(), 1);
    assert!(times(&killed, "mob gone", Some(second)).is_empty());
    drop(&mut rig, spot([x0, y0, z0], 0.0, -10.0), ms + 2_000);
    rig.place(1, at[0], at[2]);
    seen.clear();
    run(&mut rig, ms + 2_040..ms + 4_000, &mut seen);
    let told = log(&seen, 0);
    let late: Vec<u64> = logged(&told, "hurt", Some(alice))
        .iter()
        .map(|e| e.0)
        .collect();
    let removal = ms + 2_120;
    let gone = |at: &u64| *at > removal;
    assert!(late.iter().any(gone), "{late:?}");
    assert!(
        late.iter()
            .filter(|ms| gone(ms))
            .all(|ms| named(&seen, *ms) == Some(EntityId(0)))
    );
    let of_it = |what| times(&told, what, Some(second));
    assert_eq!(of_it("mob gone"), [ms + 3_000]);
    assert_eq!(times(&told, "mob gone", Some(disks[1].2)), [ms + 3_000]);
    let hit = of_it("struck").len() + of_it("killed").len();
    assert!(hit == 0 && times(&told, "moon_disk", None).is_empty());
    let learnt = |e: &(u64, WorldEvent)| matches!(e.1, WorldEvent::ExperienceGained { .. });
    assert!(!seen.iter().any(learnt));
}

/// A standing, unturning Daughter at 59 %, PD 10, Alice 8 ahead, all at 1,000,000 health, a stone
/// wall 5 ahead where `walled`: the rig, her birth, Alice.
fn daughter_at_59(real: &WorldContent, walled: bool) -> (Rig, crate::mobs::MobView, EntityId) {
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real.clone());
    let most = most(1e6);
    let alice = rig.join_seeded(1, most);
    let _ = (rig.join_seeded(2, most), rig.join_seeded(3, most));
    let mut seed = titan_seed(real, 6);
    hits_for(&mut seed, 10.0);
    seed.ai = seed.ai.chasing_at(0.0);
    seed.health = Some(seed.max_health * 0.59);
    seed.tags.push(crate::mobs::NO_ROTATE_TAG.to_owned());
    let her = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let her = her.unwrap().mobs[0].clone();
    let ahead = |aside: f32, ahead: f32| {
        let [x, _, z] = cells::turned([aside, 0.0, ahead], her.yaw);
        [her.position[0] + x, her.position[2] + z]
    };
    for (session, [aside, along]) in [(1, [0.0, 8.0]), (2, [60.0, -60.0]), (3, [-60.0, -60.0])] {
        let [x, z] = ahead(aside, along);
        rig.place(session, x, z);
    }
    let cells = (-40i16..=40)
        .map(|k| ahead(f32::from(k) / 10.0, 5.0))
        .flat_map(|[x, z]| (32..48).map(move |y| [x.floor() as i32, y, z.floor() as i32]));
    let cells: BTreeSet<[i32; 3]> = cells.filter(|_| walled).collect();
    rig.wall(&cells.into_iter().collect::<Vec<_>>());
    (rig, her, alice)
}

/// `daughter_at_59`'s pistol thrown on the dice's lob from her posed `VFX_spawn` shoots Alice
/// 1.33 s apart, and her moonlight and phase 4 come on time.
#[test]
fn the_installs_daughter_throws_her_pistol_on_a_lob_where_it_stands_and_shoots() {
    let Some(real) = installed() else { return };
    let flower = "abilities/item/flowerball_explosion";
    let flower =
        libretrv_content::tables::Readiness::of_chain(flower, &real.prefabs).unknown_classes;
    assert!(flower.iter().any(|class| class == RANKED_INLINE_CLASS));
    let mut blast = blast_with("abilities/test/lethal", 1.0, 1, "");
    let hit = &mut blast.explosion.as_mut().unwrap().hit.hit;
    (hit.flat, hit.passes_shields) = (1_000_000_000, true);
    let prefabs = Prefabs::from_prefabs(real.prefabs.iter().cloned().chain([blast]));
    let real = real.with_prefabs(prefabs);
    // Her fight to her throw's begin and 1 s on, the dice then at `roll`: when it began.
    let throw = |rig: &mut Rig, her, roll, seen: &mut Vec<(u64, WorldEvent)>| {
        let throws =
            |e: &WorldEvent| matches!(e, WorldEvent::MobAttack { mob, slot: 7, .. } if *mob == her);
        let mut ms = 40;
        while !seen.iter().any(|(_, e)| throws(e)) {
            run(rig, ms..ms + 40, seen);
            ms += 40;
        }
        run(rig, ms..ms + 960, seen);
        rig.instance().sim.dice = Dice::landing_at(roll);
        ms - 40
    };
    // The bullets fired: when, whose, from where, at what velocity, under what gravity, facing
    // where, for how long.
    type Fired = (u64, EntityId, [f32; 3], [f32; 3], Option<f32>, f32, f32);
    let fired = |seen: &[(u64, WorldEvent)], whose: EntityId| -> Vec<Fired> {
        let fired = seen.iter().filter_map(|(ms, e)| match e {
            WorldEvent::BulletFired {
                owner,
                origin,
                velocity,
                gravity,
                yaw,
                life,
                ..
            } if *owner == whose => {
                let life = life.as_secs_f32();
                Some((*ms, *owner, *origin, *velocity, *gravity, *yaw, life))
            }
            _ => None,
        });
        fired.collect()
    };
    // Whether `thrown` flies along the lob `k` to Alice's box centre.
    let lob = |rig: &Rig, alice, thrown: &Fired, k: usize| {
        let aim = rig.view().sim.box_centre(alice, rig.at(thrown.0)).unwrap();
        let lobs = crate::traps::lob::lobs(thrown.2, aim, [0.0; 3], 20.0, -20.0);
        lobs.len() == 2 && (0..3).all(|axis| (lobs[k].2[axis] * 20.0 - thrown.3[axis]).abs() < 1e-3)
    };
    let phase_4 = [0.0, 1.0, 2.0, 9.0, 10.0];
    let (mut rig, view, alice) = daughter_at_59(&real, false);
    let (her, mut seen) = (view.entity, Vec::new());
    let began = throw(&mut rig, her, 0.25, &mut seen);
    run(&mut rig, began + 1_000..began + 9_800, &mut seen);
    let thrown = fired(&seen, her)[0];
    let keys = real
        .keys
        .get("npc/shadowtitan/luna", "ranged_transition_to_1h");
    let elapsed = (thrown.0 - began) as f32 / 1e3;
    let pose = keys
        .unwrap()
        .pose(libretrv_content::tables::THROW_BONE, elapsed)
        .unwrap();
    let posed = cells::turned(pose.position.map(|axis| axis * 0.7), view.yaw);
    let posed = (0..3).all(|k| (thrown.2[k] - view.position[k] - posed[k]).abs() < 1e-3);
    assert!((1_033..1_073).contains(&(thrown.0 - began)) && posed && thrown.5 == view.yaw);
    assert!(thrown.4 == Some(-20.0) && lob(&rig, alice, &thrown, 1));
    // Where it stops, hers, the Moon Pistol: its burst, its shots; her moonlight, a phase 4 move.
    let told = log(&seen, 0);
    let (born, _, pistol, at, _) = logged(&told, "moon_pistol", None)[0].clone();
    let hers = |e: &(u64, WorldEvent)| {
        matches!(&e.1, WorldEvent::MobSpawned(v)
            if v.entity == pistol && v.owner == Some(her))
    };
    // Its burst comes a tick after the throw hit Alice, in her hit window: what of it
    // hurts her first is a bolt.
    let thrown_hit = |e: &(u64, WorldEvent)| {
        e.0 == born && matches!(e.1, WorldEvent::PlayerHurt { victim, .. } if victim == alice)
    };
    let by_it = |e: &&(u64, WorldEvent)| {
        matches!(e.1, WorldEvent::PlayerHurt { attacker, amount, .. }
            if attacker == pistol && amount == 10.0)
    };
    let first = seen.iter().find(by_it).unwrap().0;
    assert!(seen.iter().any(hers) && seen.iter().any(thrown_hit) && first > born + 40);
    let shots = fired(&seen, pistol);
    let bolt = |s: &Fired| {
        let speed = s.3.iter().map(|k| k * k).sum::<f32>().sqrt();
        (speed - 25.0).abs() < 1e-3 && (s.6 - 0.7).abs() < 1e-4
    };
    assert!(shots.len() >= 4 && shots[0].0 < born + 2_000 && shots.iter().all(bolt));
    assert!(shots.windows(2).all(|w| w[1].0 - w[0].0 >= 1_330));
    let used = &logged(&told, "used", Some(her))[1..];
    let lit = logged(&told, &npc("luna_moonlight_pillar_aoe_players"), Some(her));
    assert!(used[1].4 == 8.0 && (2_067..2_107).contains(&(used[1].0 - began)));
    // Its pillar is told to no one.
    assert!(lit.is_empty() && used[2].0 >= used[1].0 + 5_200);
    assert!(phase_4.contains(&used[2].4) && logged(&told, "mob gone", Some(pistol)).is_empty());
    rig.place(2, at[0], at[2] + 1.0);
    let mut blow = DamageInfo::DEFAULT;
    (blow.flat, blow.damage_type) = (1_000, 0);
    let now = rig.at(began + 9_800);
    let out = (rig.registry).strike(SessionId(2), Strike::Ability, Some(&blow), now, &|_| true);
    let out = out.unwrap().events;
    let struck = log(
        &to(&out, 1)
            .into_iter()
            .map(|e| (1, e.clone()))
            .collect::<Vec<_>>(),
        0,
    );
    let struck = logged(&struck, "struck", Some(pistol));
    assert!(struck.len() == 1 && struck[0].4 == 0.0);
    // With no one within its search it drops its target and stands, and stays, Alice going about
    // far off.
    let far = |rig: &mut Rig, session, [aside, along]: [f32; 2]| {
        let [x, _, z] = cells::turned([aside, 0.0, along], view.yaw);
        rig.place(session, view.position[0] + x, view.position[2] + z);
    };
    far(&mut rig, 2, [0.0, -70.0]);
    seen.clear();
    let about = [
        [60.0, 60.0],
        [-60.0, 60.0],
        [60.0, -60.0],
        [70.0, 0.0],
        [-70.0, 20.0],
    ];
    for (k, at) in (0..).zip(about) {
        far(&mut rig, 1, at);
        let from = began + 9_840 + 4_000 * k;
        run(&mut rig, from..from + 4_000, &mut seen);
    }
    let told = log(&seen, 0);
    let motion = |e: &&(u64, WorldEvent)| {
        e.0 >= began + 12_840
            && matches!(e.1, WorldEvent::MobMoved { mob, .. } | WorldEvent::MobTurned { mob, .. }
                if mob == pistol)
    };
    let shot = |f: &Fired| f.0 >= began + 12_840;
    assert!(!seen.iter().any(|e| motion(&e)) && !fired(&seen, pistol).iter().any(shot));
    assert!(logged(&told, "mob gone", Some(pistol)).is_empty());
    // The other lob; Alice killed at 1.5 s, her moonlight comes, then for Bob a phase 4 move.
    let (mut rig, view, alice) = daughter_at_59(&real, false);
    let (her, mut seen) = (view.entity, Vec::new());
    let began = throw(&mut rig, her, 0.75, &mut seen);
    run(&mut rig, began + 1_000..began + 1_520, &mut seen);
    assert!(lob(&rig, alice, &fired(&seen, her)[0], 0));
    let there = rig.view().sim.at(alice, rig.at(began + 1_520)).unwrap();
    let lethal = EntitySpawn::new("abilities/test/lethal", there, her);
    drop(rig.spawn(lethal, began + 1_520));
    run(&mut rig, began + 1_560..began + 7_400, &mut seen);
    let [x, _, z] = cells::turned([0.0, 0.0, 6.0], view.yaw);
    rig.place(2, view.position[0] + x, view.position[2] + z);
    run(&mut rig, began + 7_400..began + 10_000, &mut seen);
    let died = |e: &(u64, WorldEvent)| {
        matches!(e.1, WorldEvent::PlayerDied { victim, .. } if victim == alice)
            && e.0 < began + 1_600
    };
    let told = log(&seen, 0);
    let used = &logged(&told, "used", Some(her))[1..];
    assert!(seen.iter().any(died) && used[1].4 == 8.0);
    assert!((2_067..2_107).contains(&(used[1].0 - began)));
    assert!(phase_4.contains(&used[2].4) && logged(&told, "moon_pistol", None).len() == 1);
    // Behind the wall, from her feet to Alice's.
    let (mut rig, view, alice) = daughter_at_59(&real, true);
    let mut seen = Vec::new();
    let began = throw(&mut rig, view.entity, 0.25, &mut seen);
    run(&mut rig, began + 1_000..began + 1_100, &mut seen);
    let thrown = fired(&seen, view.entity)[0];
    let feet = rig.view().sim.at(alice, rig.at(thrown.0)).unwrap();
    let line = unit([0, 1, 2].map(|k| feet[k] - view.position[k])).unwrap();
    assert!((0..3).all(|k| (line[k] * 20.0 - thrown.3[k]).abs() < 1e-3));
}

/// The Daughter's moonlight stops Alice's health coming back, grows by 0.1 at each refresh and ends
/// within 0.15 s of its last fire; Bob's `nova_dot_effect` grows too.
#[test]
fn the_installs_daughters_moonlight_grows_at_each_refresh_and_stops_health_coming_back() {
    let Some(real) = installed() else { return };
    let mut seed = titan_seed(&real, 6);
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    // A HealthRegen of 10, without which no health comes back (FACT `FUN_1408c2810`).
    let most = |seed: PlayerSeed| {
        let mut seed = most(1e6)(seed);
        seed.base_stats[crate::stats::HEALTH_REGEN] = 10.0;
        seed
    };
    let (alice, bob) = (rig.join_seeded(1, most), rig.join_seeded(2, most));
    let share = 0.02 * rig.registry.player_health(SessionId(1)).unwrap().max;
    hits_for(&mut seed, 100.0);
    draw_only(&mut seed, None);
    seed.ai = seed.ai.chasing_at(0.0);
    seed.tags.push(crate::mobs::NO_ROTATE_TAG.to_owned());
    let spawned = rig.registry.spawn_mobs(SessionId(1), seed, 1, rig.t0);
    let view = spawned.unwrap().mobs[0].clone();
    let her = view.entity;
    let ahead = |rig: &mut Rig, session, along: f32| {
        let [x, _, z] = cells::turned([0.0, 0.0, along], view.yaw);
        rig.place(session, view.position[0] + x, view.position[2] + z);
    };
    ahead(&mut rig, 1, 3.0);
    let pillar = prefab_key("abilities/npc/shadowtitan/luna_moonlight_pillar_aoe_players");
    let lit = |i: &mut Instance, now| i.sim.apply((her, her, None), &pillar, Via::Applier, now);
    drop(rig.outside(40, lit));
    let mut seen = Vec::new();
    run(&mut rig, 80..3_040, &mut seen);
    ahead(&mut rig, 1, 12.0);
    run(&mut rig, 3_040..4_200, &mut seen);
    ahead(&mut rig, 1, 3.0);
    run(&mut rig, 4_200..4_800, &mut seen);
    // Alice's: (ms, what, amount), what one of + a copy, ~ a refresh, - its end, m and M its
    // modifier on and off, h a hurt, r health back.
    use WorldEvent as E;
    let mut patches = Vec::new();
    let told: Vec<(u64, char, f64)> = (seen.iter())
        .filter_map(|(ms, e)| match e {
            E::EffectAdded { holder, .. } if *holder == alice => Some((*ms, '+', 0.0)),
            E::EffectRefreshed { holder, grown, .. } if *holder == alice => {
                patches.push(grown.clone());
                Some((*ms, '~', 0.0))
            }
            E::EffectRemoved { holder, .. } if *holder == alice => Some((*ms, '-', 0.0)),
            E::EffectStatsChanged { player, change, .. } if *player == alice => {
                let added = change
                    .added
                    .iter()
                    .map(|(_, m)| (m.stat, m.op, m.amount, &*m.label));
                let on = added.eq([(4, 4, 0.0, "dot_moon_blessing")]);
                Some((*ms, if on { 'm' } else { 'M' }, 0.0))
            }
            E::PlayerHurt { victim, amount, .. } if *victim == alice => Some((*ms, 'h', *amount)),
            E::HealthRegenerated { entity, .. } if *entity == alice => Some((*ms, 'r', 0.0)),
            _ => None,
        })
        .collect();
    // Her first fire, 1 s in: a copy, its modifier, its start hit; no health back while held.
    let what: String = told.iter().map(|e| e.1).collect();
    let out = what.find('-').unwrap();
    let (first, gone) = (told[0].0, told[out].0);
    assert!(what.starts_with("+mh") && (1_040..1_080).contains(&first));
    assert!(!what[1..out].contains(['r', '+', 'M']) && &what[out..out + 2] == "-M");
    // Each refresh grows the start and tick hits by 0.1 × PD; each tick, 0.5 s on the grid from
    // its start, deals 2 % MH and 0.1 × PD × (1 + the refreshes so far).
    for (n, g) in (1u16..).zip(&patches[..what[..out].matches('~').count()]) {
        let near = |f: f32| (f - 0.1 * (1.0 + f32::from(n))).abs() < 1e-4;
        let grown = |e: &crate::GrownHit| e.factor.is_some_and(near) && e.flat.is_none();
        assert!(
            g.iter().map(|e| e.hit).eq([1, 3]) && g.iter().all(grown),
            "{n} {g:?}"
        );
    }
    let (mut refreshes, mut ticks) = (0.0, Vec::new());
    for &(ms, kind, amount) in &told[..out] {
        refreshes += f64::from(u8::from(kind == '~'));
        if kind == 'h' {
            assert!((amount - share - 10.0 * (1.0 + refreshes)).abs() < 1e-3);
            ticks.push(ms);
        }
    }
    let grid = |(ms, k): (&u64, u64)| (first + 500 * k..first + 500 * k + 40).contains(ms);
    assert!(
        ticks.len() >= 4 && ticks.iter().zip(0..).all(grid),
        "{ticks:?}"
    );
    // Out at 3 s: gone within 0.15 s of the last fire, and health comes back; in again at 4.2 s, a
    // copy at 0.1 × PD.
    let last = told[..out].iter().rev().find(|e| e.1 == '~').unwrap().0;
    let back = what[out..].find('r').map(|r| told[out + r].0);
    assert!(gone - last <= 150 && back.is_some_and(|r| r < 4_200));
    let again = &told[out + what[out..].find('+').unwrap()..];
    assert!(again[0].0 >= 4_200 && again[1].1 == 'm' && (again[2].2 - share - 10.0).abs() < 1e-3);
    // Bob's gem damage over time on her, added and refreshed: its modifier on, its hits grown.
    let nova = prefab_key("abilities/gems/nova_dot_effect");
    let novas = rig.outside(4_800, |instance, now| {
        let sim = &mut instance.sim;
        [0, 1]
            .map(|_| sim.apply((her, bob, None), &nova, Via::Hit, now).events)
            .concat()
    });
    let refreshed = |e: &&E| matches!(e, E::EffectRefreshed { holder, grown, .. } if *holder == her && !grown.is_empty());
    let sheet = |e: &&E| matches!(e, E::MobSheetChanged { mob, change } if *mob == her && change.added.iter().any(|(_, m)| m.modifier.label == "dot_moon_blessing"));
    assert!(to(&novas, 1).iter().any(refreshed) && to(&novas, 1).iter().any(sheet));
}

/// The Daughter's sword burst hits from her posed `VFX_hilt`, then meteors every
/// 4 s burst and leave geysers on Bob, none once she is dead.
#[test]
fn the_installs_daughter_bursts_her_sword_and_drops_meteors_that_burst_and_leave_geysers() {
    let Some(real) = installed() else { return };
    let mut seed = titan_seed(&real, 6);
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let most = most(1e6);
    let (alice, bob) = (rig.join_seeded(1, most), rig.join_seeded(2, most));
    rig.join_seeded(3, most);
    let share = 0.02 * rig.registry.player_health(SessionId(2)).unwrap().max;
    let content = Arc::clone(&rig.instance().sim.content);
    let npc = |path: &str| prefab_key(&format!("abilities/npc/shadowtitan/luna_{path}"));
    hits_for(&mut seed, 100.0);
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    let always = Some(Condition::Always);
    plan.phases.as_mut().unwrap()[0] = vec![crate::mobs::BossWay {
        next: 5,
        condition: always,
        used: None,
    }];
    let sixth = plan.sequences.iter_mut().filter(|s| s.moves[0].slot >= 12);
    sixth.for_each(|s| s.moves[0].cooldown = Duration::from_secs(600));
    (seed.plan, seed.ai) = (Some(Arc::new(plan)), seed.ai.chasing_at(0.0));
    seed.tags.push(crate::mobs::NO_ROTATE_TAG.to_owned());
    let path = seed.prefab.as_ref().unwrap().path.clone();
    let view = rig
        .registry
        .spawn_mobs(SessionId(1), seed, 1, rig.t0)
        .unwrap()
        .mobs[0]
        .clone();
    let (her, feet, yaw) = (view.entity, view.position, view.yaw);
    let spot = |[aside, ahead]: [f32; 2]| {
        let [x, _, z] = cells::turned([aside, 0.0, ahead], yaw);
        [feet[0] + x, feet[2] + z]
    };
    for (session, at) in [(1, [0.0, 8.0]), (2, [60.0, -60.0]), (3, [-60.0, -60.0])] {
        let [x, z] = spot(at);
        rig.place(session, x, z);
    }
    // Alice steps under her 1.68 s into her explosion, so that its pillar's ticks on her leave
    // its burst out of her hit window. Bob goes 1 aside of the first meteor at its
    // birth; Carol kills her at a meteor's past 32 s.
    use WorldEvent as E;
    let meteor = npc("spawn_meteor_effect");
    let views = |seen: &[(u64, WorldEvent)], of: &str| -> Vec<(u64, AbilityEntityView)> {
        let views = seen.iter().filter_map(|(t, e)| match e {
            E::AbilityEntitySpawned(v) if v.prefab == of => Some((*t, v.clone())),
            _ => None,
        });
        views.collect()
    };
    let (mut seen, mut first, mut killed, mut began) = (Vec::new(), None, None, None);
    let (explode, mut held) = (npc("moonlight_pillar_explode_aoe_players"), Vec::new());
    for ms in (40..40_000).step_by(40) {
        let told = rig.tick(ms);
        if rig.view().sim.effects.on(her).any(|e| e.prefab == explode) {
            held.push(ms);
        }
        let told: Vec<(u64, WorldEvent)> =
            to(&told, 1).into_iter().map(|e| (ms, e.clone())).collect();
        let uses = |e: &(u64, WorldEvent)| matches!(e.1, E::MobAttack { mob, .. } if mob == her);
        began = began.or(told.iter().any(uses).then_some(ms));
        if began.is_some_and(|began| ms == began + 1_680) {
            let [x, z] = spot([0.0, 3.0]);
            rig.place(1, x, z);
        }
        let at = views(&told, &meteor).first().map(|(_, v)| v.position);
        if let (None, Some([x, _, z])) = (first, at) {
            first = at;
            // Clear of the fourth geyser (r 1.5) by his capsule (r 0.6): 2.06 from it.
            rig.place(2, x + 1.0, z - 0.5);
        } else if let (None, Some(_), true) = (killed, at, ms > 32_000) {
            let [x, z] = spot([0.0, 1.0]);
            rig.place(3, x, z);
            let mut blow = DamageInfo::DEFAULT;
            (blow.flat, blow.damage_type, killed) = (1_000_000_000_000, 0, Some(ms));
            let now = rig.at(ms);
            drop((rig.registry).strike(SessionId(3), Strike::Ability, Some(&blow), now, &|_| true));
        }
        seen.extend(told);
    }
    let told = log(&seen, 0);
    let times =
        |what: &str, who| -> Vec<u64> { logged(&told, what, who).iter().map(|e| e.0).collect() };
    let hurt = |who, amount: f64| {
        let hurt = logged(&told, "hurt", Some(who)).into_iter();
        hurt.filter(move |e| (e.4 - amount).abs() < 1e-3)
            .map(|e| e.0)
    };
    // Her explosion: its pillar for 3.25 s, its sword burst at her posed hilt hitting Alice for
    // 1 × PD, and her next use a phase 6 move.
    let uses = logged(&told, "used", Some(her));
    let begin = uses[0].0;
    assert!(uses[0].4 == 11.0 && (12.0..=14.0).contains(&uses[1].4) && uses[1].0 >= begin + 3_533);
    let pillar = times(&explode, Some(her));
    let lasted: Vec<u64> = (begin..begin + 3_280).step_by(40).collect();
    assert!(pillar.is_empty() && held == lasted, "{held:?}");
    let sword = logged(&told, &npc("moonlight_pillar_explode_explosion"), None);
    let state = content.keys.get(&path, "1h_transition_to_unarmed").unwrap();
    let into = Duration::from_millis(sword[0].0 - begin).as_secs_f32();
    let pose = state.pose("VFX_hilt", into).unwrap().position;
    let scale = content.prefabs.get(&path).unwrap().scale.unwrap();
    let posed = cells::turned(pose.map(|k| k * scale), yaw);
    let key = state.first("VFX_swordExplode").unwrap();
    assert!(sword.len() == 1 && (0.0..0.04).contains(&(into - key)));
    assert!((0..3).all(|k| (sword[0].3[k] - feet[k] - posed[k]).abs() < 1e-3));
    assert!(hurt(alice, 100.0).eq([sword[0].0 + 40]));
    // A meteor of hers every 4 s from 6.567 s, at a cell's centre on the floor 1 to 8 from her,
    // by its spawn's scatter.
    let spawner = content.prefabs.get(&npc("spawn_meteor")).unwrap();
    let Some(EffectDetail::Spawn(spawner)) = spawner.effect.as_ref().map(|e| &e.detail) else {
        panic!("no 0x11A");
    };
    let scatter = libretrv_content::tables::Scatter {
        radius: [1.0, 8.0],
        drops: true,
    };
    assert_eq!(spawner.scatter.as_deref(), Some(&scatter));
    let meteors = views(&seen, &meteor);
    let bursts = views(&seen, &npc("spawn_meteor_effect_explosion"));
    let dropped: Vec<u64> = meteors.iter().map(|m| m.0).collect();
    assert!((begin + 6_567..begin + 6_607).contains(&dropped[0]) && dropped.len() >= 7);
    let apart = |w: &[u64]| (3_960..=4_040).contains(&(w[1] - w[0]));
    assert!(dropped.windows(2).all(apart));
    for (_, m) in &meteors {
        let ([x, y, z], centred) = (m.position, |k: f32| k.fract().abs() == 0.5);
        let off = (x - feet[0]).hypot(z - feet[2]);
        assert!(m.caster == her && centred(x) && centred(z) && y == GROUND);
        assert!((1.0 - 0.71..=8.71).contains(&off), "{off}");
    }
    // Its burst, hers, where it stood 1 s on, its geyser in its spawn: Bob hit for 1.25 × PD + 10,
    // and its f31 of 70 wearing most the cell under it, by the exe's falloff.
    let (burst_at, burst) = &bursts[0];
    let carries = (burst.effects.iter()).any(|e| e.prefab == npc("spawn_meteor_effect_geyser"));
    assert!(burst.caster == her && burst.position == meteors[0].1.position && carries);
    assert!((dropped[0] + 1_000..dropped[0] + 1_120).contains(burst_at));
    assert_eq!(hurt(bob, 135.0).next(), Some(burst_at + 40));
    let worn = seen.iter().filter(|(t, _)| *t == burst_at + 40);
    let worn = worn.filter_map(|(_, e)| match *e {
        E::BlockDamaged {
            pos,
            amount,
            hitter,
            ..
        } if hitter == her => Some((amount, pos)),
        _ => None,
    });
    let [x, _, z] = burst.position.map(|k| k.floor() as i32);
    let under = BlockPos::new(x, GROUND as i32 - 1, z);
    assert!(
        worn.max()
            .is_some_and(|(most, at)| at == under && most <= 70)
    );
    // Bob holds her moonlight from 1 s after it, its hits hers and growing by 0.1 × PD.
    let light = npc("moonlight_pillar_aoe_players_effect");
    let lit = seen.iter().find_map(|(t, e)| match e {
        E::EffectAdded {
            holder,
            prefab,
            caster,
            ..
        } if *holder == bob && *prefab == light => Some((*t, *caster)),
        _ => None,
    });
    let after = |t: u64| (burst_at + 1_000..burst_at + 1_080).contains(&t);
    assert!(lit.is_some_and(|(t, by)| by == her && after(t)));
    let bitten = seen.iter().filter_map(|(_, e)| match e {
        E::PlayerHurt {
            victim,
            attacker,
            amount,
            form,
            ..
        } if *victim == bob => {
            let hers = matches!(form, HitForm::Effect { .. }) && *attacker == her;
            hers.then_some((amount - share) / 10.0)
        }
        _ => None,
    });
    let bitten: Vec<f64> = bitten.collect();
    let whole = bitten.iter().all(|n| n.fract() == 0.0);
    assert!(bitten[0] == 1.0 && whole && bitten.iter().any(|n| *n > 100.0));
    // The burst goes 24 s on, its geyser with it.
    let gone = times("gone", Some(burst.entity));
    assert!(gone.len() == 1 && (burst_at + 24_000..burst_at + 24_080).contains(&gone[0]));
    assert_eq!(times("removed", Some(burst.entity)), gone);
    // Killed at a meteor's birth: no more, and that meteor's burst is never born.
    let (killed, last) = (killed.unwrap(), &meteors.last().unwrap().1);
    assert!(times("mob gone", Some(her)).iter().any(|t| *t > killed));
    assert!(dropped.last() == Some(&killed) && bursts.last().unwrap().0 < killed);
    let fused = times("gone", Some(last.entity));
    let fuse = killed + 1_000..killed + 1_200;
    assert!(fused.len() == 1 && fuse.contains(&fused[0]), "{fused:?}");
}

// stealth and a lure

const FLIP: &str = "abilities/test/flip";
const CLOAK: &str = "abilities/test/cloak";
const STEALTH: &str = "abilities/test/stealth";
const DECOY_SPAWNER: &str = "abilities/test/decoy_spawner";
const DECOY: &str = "abilities/test/decoy";

/// [`DECOY`], an immobile minion of health −1 and 1 s that lures.
fn decoy() -> Prefab {
    use libretrv_content::tables::REDIRECT_AGGRO_EFFECT;
    let mut stats = vec![0.0; STAT_COUNT];
    stats[2] = 1.0;
    Prefab {
        path: prefab_key(DECOY),
        kind: 0x58,
        components: vec![0x02, 0x0A, 0x0E, 0x2E, 0x56, 0x140, 0x142, 0xDE],
        health: Some(-1.0),
        stats: Some(stats),
        bounds: Some([0.5, 1.5, 0.5]),
        behaviour: Some(Behaviour {
            class: "immobile".into(),
            ..Behaviour::DEFAULT
        }),
        at_spawn: Some(AtSpawn {
            inline: vec![InlineEffect {
                class: REDIRECT_AGGRO_EFFECT.into(),
                effects: Vec::new(),
                prefab: None,
            }],
            effects: Vec::new(),
        }),
        lifetime: Some(1.0),
        ..Prefab::default()
    }
}

/// A rig whose self-cast [`FLIP`] puts on a held 0x5C of 2.5 s {f3, f6} holding a `noaggro`
/// 0x1D2, then a 0x11A spawning [`decoy`], as the neon ninja's Shadow Flip; the flip is tagged
/// `nointeractiondespawn`, as the install's.
fn flip_rig() -> Rig {
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    let mut flip = item_burst(CLOAK);
    flip.path = prefab_key(FLIP);
    if let UseKind::SelfCast(cast) = &mut flip.kind {
        cast.effects.push(prefab_key(DECOY_SPAWNER));
    }
    let cloak = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(STEALTH)],
        held: true,
        ends_children: true,
        ends_at_begin: true,
        ..ApplyEffects::default()
    });
    let prefabs = vec![
        effect(CLOAK, 0x5C, 2.5, &[], cloak),
        Prefab {
            tags: vec![NO_AGGRO.into()],
            ..bare(STEALTH, -1.0)
        },
        spawner(DECOY_SPAWNER, DECOY, &[]),
        decoy(),
    ];
    let tagged = ItemDef {
        tags: vec!["nointeractiondespawn".into()],
        ..ItemDef::new(FLIP)
    };
    let rig = Rig::with_content(vec![flip], prefabs, |content| {
        content.with_items(ItemCatalog::from_items(vec![tagged]))
    });
    assert!(rig.view().content().abilities.engine_ready(FLIP));
    rig
}

/// A flip turns a near chaser to the decoy, and stealth keeps mobs off until it ends.
#[test]
fn a_flip_turns_a_near_chaser_to_the_decoy_and_stealth_keeps_mobs_off_until_it_ends() {
    let mut rig = flip_rig();
    let alice = rig.join(1);
    rig.join(2);
    let near = rig.mob_at(testmob(), 1.5, 0.5);
    let far = rig.mob_at(testmob(), 25.5, 0.5);
    rig.place(2, 0.5, 200.5);
    let states = |events: &[Outgoing], of: EntityId| -> Vec<MobState> {
        let states = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::MobState { mob, state } if *mob == of => Some(*state),
            _ => None,
        });
        states.collect()
    };
    let chase = |target| MobState::Chase { target };
    // Awake, the near mob aggroes on Alice; the far one chases her as one she hit.
    assert_eq!(states(&rig.tick(280), near), [chase(alice)]);
    rig.outside(320, |instance, now| {
        let far = instance.sim.ents.brain.get_mut(&far).unwrap();
        far.ai.provoke(alice, now);
    });
    let begin = begin(BURST_ITEM, 1, FLIP);
    let flipped = rig.input(1, 320, begin);
    let [decoy] = sown(&flipped)[..] else {
        panic!("one decoy");
    };
    assert_eq!(decoy.health, Some(1.0));
    // Its spawner is Alice, who holds the 0x11A, named in its 0x0C f2.
    assert_eq!(decoy.parent, Some(alice));
    let decoy = decoy.entity;
    assert_eq!(states(&flipped, near), [chase(decoy)]);
    assert!(states(&flipped, far).is_empty());
    let (mut seen_near, mut seen_far) = (Vec::new(), Vec::new());
    for ms in (360..=3_400).step_by(40) {
        let events = rig.tick(ms);
        seen_near.extend(states(&events, near).into_iter().map(|state| (ms, state)));
        seen_far.extend(states(&events, far).into_iter().map(|state| (ms, state)));
    }
    // The decoy goes at 1 s; the near mob gives up then and stands home, healed there, taking no
    // one until the stealth ends 2.5 s after the flip.
    let near_states: Vec<MobState> = seen_near.iter().map(|&(_, state)| state).collect();
    let after = [MobState::GiveUp, chase(alice)];
    assert_eq!(near_states, after);
    assert!((1_320..=1_400).contains(&seen_near[0].0), "{seen_near:?}");
    assert!((2_820..=2_880).contains(&seen_near[1].0), "{seen_near:?}");
    // The far mob drops her at once and never turns to the decoy.
    assert_eq!(seen_far.first(), Some(&(360, MobState::GiveUp)));
    assert!(!seen_far.iter().any(|(_, state)| *state == chase(decoy)));
}

// a taunt

const TAUNT: &str = "abilities/test/taunt";
const SOURCES_TAUNT: &str = "abilities/test/sources_taunt";

/// A taunted mob chases its taunter through hits and lures until the taunt ends, then picks anew.
#[test]
fn a_taunted_mob_chases_its_taunter_through_hits_and_lures_until_its_end_then_picks_anew() {
    use libretrv_content::tables::{TAUNT_COMPONENT, Taunt};
    let taunt = |path, taunter| {
        let detail = EffectDetail::Taunt(Taunt { taunter });
        effect(path, TAUNT_COMPONENT, 3.0, &[], detail)
    };
    let mut sources = item_burst(SOURCES_TAUNT);
    sources.path = prefab_key("abilities/test/sources");
    let prefabs = vec![
        taunt(TAUNT, Taunt::OWNER),
        taunt(SOURCES_TAUNT, 2),
        spawner(DECOY_SPAWNER, DECOY, &[]),
        decoy(),
    ];
    let mut rig = Rig::new(vec![item_burst(DECOY_SPAWNER), sources], prefabs);
    let abilities = &rig.view().content().abilities;
    assert!(abilities.engine_ready(BURST) && !abilities.engine_ready("abilities/test/sources"));
    let alice = rig.join(1);
    let bob = rig.join(2);
    let mob = rig.mob_at(testmob(), 3.5, 0.5);
    rig.place(2, 5.5, 0.5);
    let states = |events: &[Outgoing]| -> Vec<MobState> {
        let states = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::MobState { mob: of, state } if *of == mob => Some(*state),
            _ => None,
        });
        states.collect()
    };
    let chase = |target| MobState::Chase { target };
    // A strike at `ms` by `session`'s player of 1, putting on `on_hit`.
    let strike = |rig: &mut Rig, session, ms, on_hit| {
        let hit = hit(1, on_hit);
        let melee = Some(crate::EngineMelee {
            hit: &hit,
            slot_type: Some(1),
            tags: &[],
        });
        let now = rig.at(ms);
        let damage = (Some(&hit.hit), melee);
        let struck =
            (rig.registry).strike_with(SessionId(session), Strike::Ability, damage, now, &|_| true);
        struck.unwrap().events
    };
    assert_eq!(states(&rig.tick(280)), [chase(bob)]);
    let on_mob = |event: &&WorldEvent| match event {
        WorldEvent::EffectAdded { holder, .. } => *holder == mob,
        WorldEvent::MobHit { mob: hit, .. } => *hit == mob,
        _ => false,
    };
    let told = |events: &[Outgoing]| to(events, 2).into_iter().filter(on_mob).count();
    assert_eq!(told(&strike(&mut rig, 1, 320, TAUNT)), 2);
    assert_eq!(states(&rig.tick(360)), [chase(alice)]);
    assert_eq!(told(&strike(&mut rig, 2, 400, "")), 1);
    // Her own lure would pull a mob that chases her but for the taunt.
    assert_eq!(sown(&burst(&mut rig, 1, 400)).len(), 1);
    // The mob's states told at each tick of `span`.
    let run = |rig: &mut Rig, span: std::ops::RangeInclusive<u64>| -> Vec<(u64, MobState)> {
        let ticks = span.step_by(40).map(|ms| (ms, states(&rig.tick(ms))));
        let ticks: Vec<_> = ticks.collect();
        (ticks.into_iter())
            .flat_map(|(ms, told)| told.into_iter().map(move |state| (ms, state)))
            .collect()
    };
    let mut seen = run(&mut rig, 440..=2_280);
    strike(&mut rig, 1, 2_320, TAUNT);
    // Bob beside the mob, on its far side from Alice, before the first hit's taunt would end.
    let at = rig.outside(3_000, |instance, now| {
        instance.sim.ents.brain[&mob].ai.position(now)
    });
    rig.place(2, at[0] + 0.4, at[2]);
    seen.extend(run(&mut rig, 3_000..=5_280));
    assert!(seen.is_empty(), "{seen:?}");
    let seen = run(&mut rig, 5_320..=5_600);
    let [(ended, state)] = seen[..] else {
        panic!("{seen:?}");
    };
    assert!(
        state == chase(bob) && (5_320..=5_400).contains(&ended),
        "{seen:?}"
    );
    // On Bob it moves nothing; Alice dead (two spikes past her hit window, the first saved), hers
    // turns no one.
    let taunts = |rig: &mut Rig, holder, ms| {
        rig.outside(ms, |instance, now| {
            let put = instance
                .sim
                .apply((holder, alice, None), TAUNT, Via::Hit, now);
            assert!(matches!(put.outcome(), Some(Outcome::Added(_))));
        });
    };
    let spike = |rig: &mut Rig, ms| rig.outside(ms, |i, now| i.sim.spiked(alice, 2.0, now));
    taunts(&mut rig, bob, 5_600);
    spike(&mut rig, 5_600);
    let mut seen = run(&mut rig, 5_640..=5_960);
    spike(&mut rig, 6_000);
    taunts(&mut rig, mob, 6_000);
    seen.extend(run(&mut rig, 6_040..=6_800));
    assert!(seen.is_empty(), "{seen:?}");
}

// a pull on mobs

const PULL: &str = "abilities/test/pull";
const VACUUM: &str = "abilities/test/vacuum";
const HOLD: &str = "abilities/test/hold";

/// A rig of Alice's vacuum [`BURST`] pulling foes, refused on `nomagnetattract`, and four still
/// mobs about her.
fn pull_rig() -> (Rig, EntityId, [EntityId; 4]) {
    use libretrv_content::tables::Pull;
    let pull = EffectDetail::Pull(Pull {
        inner: 0.5,
        outer: 10.0,
        speed: 25.0,
        ramp: 0.5,
        mode: 0,
        path: -1,
    });
    let vacuum = EffectDetail::Pulse(Pulse {
        applies: Applies {
            effect: prefab_key(PULL),
            by_holder: true,
            ..Applies::default()
        },
        period: 0.45,
        ..still_pulse()
    });
    let stun = EffectDetail::Stun(Stun {
        freezes_animation: true,
        field_3: false,
    });
    let prefabs = vec![
        Prefab {
            finder: Some(Box::new(finder_of(16, 10.0, &[HOSTILE, HURTABLE], NONE))),
            ..effect(VACUUM, 0x108, 1.0, &[], vacuum)
        },
        effect(PULL, PULL_COMPONENT, 1.5, &[Pull::IMMUNE], pull),
        effect(HOLD, 0x1E4, 10.0, &[], stun),
    ];
    let mut rig = Rig::new(vec![item_burst(VACUUM)], prefabs);
    assert!(rig.view().content().abilities.engine_ready(BURST));
    let alice = rig.join(1);
    rig.join(2);
    let mut still = testmob();
    (still.search, still.ai.p_start) = (0.0, 0.0);
    let tagged = Prefab {
        tags: vec![Pull::IMMUNE.into()],
        ..Prefab::default()
    };
    let immune = MobSeed {
        prefab: Some(Arc::new(tagged)),
        ..still.clone()
    };
    let east = rig.mob_at(still.clone(), 8.5, 0.5);
    let west = rig.mob_at(still.clone(), -11.5, 0.5);
    let north = rig.mob_at(immune, 0.5, 6.5);
    let south = rig.mob_at(still, 0.5, -6.5);
    rig.place(2, 40.5, 40.5);
    rig.outside(240, |instance, now| {
        let put = instance
            .sim
            .apply((south, alice, None), HOLD, Via::Hit, now);
        assert!(matches!(put.outcome(), Some(Outcome::Added(_))));
    });
    (rig, alice, [east, west, north, south])
}

/// A pull brings mobs in reach to its caster, the stunned too, and ends with its caster gone.
#[test]
fn a_pull_brings_mobs_in_reach_to_its_caster_stunned_too_and_ends_with_its_caster_gone() {
    use crate::mobs::{distance, distance_3d};
    let (mut rig, alice, [east, west, north, south]) = pull_rig();
    let at = |rig: &mut Rig, mob, ms| {
        rig.outside(ms, |instance, now| {
            instance.sim.ents.brain[&mob].ai.position(now)
        })
    };
    let from_alice = |at: [f32; 3]| distance_3d(at, [0.5, GROUND, 0.5]);
    rig.tick(240);
    rig.outside(280, |instance, now| {
        for (holder, caster) in [(west, alice), (alice, west)] {
            let put = instance
                .sim
                .apply((holder, caster, None), PULL, Via::Hit, now);
            assert!(matches!(put.outcome(), Some(Outcome::Added(_))));
        }
    });
    let before = [west, north].map(|mob| at(&mut rig, mob, 280));
    burst(&mut rig, 1, 280);
    let (mut told, mut nearest) = (0, f32::MAX);
    for ms in (320..=1_800).step_by(40) {
        let events = rig.tick(ms);
        told += (to(&events, 2).into_iter())
            .filter(|event| match event {
                WorldEvent::MobPushed { mob, .. } | WorldEvent::MobVelocity { mob, .. } => {
                    *mob == east
                }
                _ => false,
            })
            .count();
        let here = at(&mut rig, east, ms);
        nearest = nearest.min(from_alice(here));
        if ms == 400 {
            assert!(distance(here, [8.5, GROUND, 0.5]) < 1.5, "{here:?}");
        }
        if ms == 1_280 {
            for mob in [east, south] {
                let near = from_alice(at(&mut rig, mob, ms));
                assert!(near < 0.75, "{mob}: {near}");
            }
        }
    }
    assert!(told > 0 && nearest > 0.4, "{told} {nearest}");
    for (mob, was) in [west, north].into_iter().zip(before) {
        assert_eq!(at(&mut rig, mob, 1_800), was, "{mob}");
    }
    // Alice gone 0.3 s on: her pull on the east mob ends at the next tick, and it stops.
    let (mut rig, _, [east, ..]) = pull_rig();
    rig.tick(240);
    burst(&mut rig, 1, 280);
    for ms in (320..=560).step_by(40) {
        rig.tick(ms);
    }
    rig.registry.leave(&mut rig.store, SessionId(1)).unwrap();
    let events = rig.tick(600);
    let ended = to(&events, 2)
        .into_iter()
        .any(|event| matches!(event, WorldEvent::EffectRemoved { holder, .. } if *holder == east));
    let stopped = to(&events, 2).into_iter().any(|event| match event {
        WorldEvent::MobVelocity { mob, velocity } => *mob == east && *velocity == [0.0; 3],
        _ => false,
    });
    assert!(ended && stopped, "{events:?}");
    let still = at(&mut rig, east, 600);
    assert!(still != [8.5, GROUND, 0.5] && at(&mut rig, east, 900) == still);
    // Alice a block up: the east mob comes in under her and stays, never told back east.
    let (mut rig, _, [east, ..]) = pull_rig();
    rig.tick(240);
    let up = Position::new(0.5, GROUND + 1.0, 0.5);
    let moved = rig
        .registry
        .move_player(SessionId(1), up, Rotation::default(), [0.0; 3]);
    moved.unwrap();
    burst(&mut rig, 1, 280);
    let mut told = Vec::new();
    for ms in (320..=2_400).step_by(40) {
        for event in to(&rig.tick(ms), 2) {
            match event {
                WorldEvent::MobPushed { mob, velocity }
                | WorldEvent::MobVelocity { mob, velocity }
                | WorldEvent::MobPosition { mob, velocity, .. }
                    if *mob == east =>
                {
                    told.push((ms, velocity[0]));
                }
                _ => {}
            }
        }
    }
    let under = distance(at(&mut rig, east, 2_400), [0.5, GROUND, 0.5]);
    let settled = told.iter().all(|&(ms, _)| ms < 1_600);
    let back = told.iter().any(|&(_, x)| x > 0.0);
    let calm = settled && !back && told.len() < 40;
    assert!(under < 0.1 && calm, "{under} {told:?}");
}

// an animated use

/// An animated use fires its state's keys from its begin, and a snare holds its begin.
#[test]
fn an_animated_use_fires_its_states_keys_from_its_begin_and_a_snare_holds_it_before_its_picker_cools()
 {
    use libretrv_content::tables::{ANIMATED_USE, Animated, FUEL_PICK_USE, FuelDef, FuelDefs};
    use libretrv_content::tables::{FuelMode, FuelPick, INTERRUPTIBLE, MoveKeys};
    let path = |name: &str| prefab_key(&format!("abilities/test/cf2_{name}"));
    let used = |name, component, kind| AbilityUse {
        path: path(name),
        components: vec![component],
        kind,
        ..AbilityUse::default()
    };
    let tiers = vec![(0.0, path("leap"))];
    let pick = FuelPick {
        kind: 9,
        tiers,
        cooldown: 10.0,
        field_3: false,
    };
    let leap = Animated {
        state: "leap".into(),
        cooldown: 2.0,
        ..Animated::default()
    };
    let uses = vec![
        used("picker", FUEL_PICK_USE, UseKind::FuelPick(pick)),
        used("leap", ANIMATED_USE, UseKind::Animated(leap)),
    ];
    let key = TextKey {
        key: "leap".into(),
        effect: path("gain"),
    };
    let gain = EffectDetail::Fuel {
        kind: 9,
        amount: 1.0,
    };
    let snare = Prefab {
        tags: vec![Animated::NO_DODGE.into()],
        ..bare(&path("snare"), 10.0)
    };
    let keys = EffectDetail::Keys(vec![key]);
    let prefabs = vec![
        effect(&path("keys"), 0x278, -1.0, &[], keys),
        effect(&path("gain"), 0x20C, 0.0, &[], gain),
        snare,
    ];
    let keys = [(0.3, "leap"), (0.5, "other"), (0.6, INTERRUPTIBLE)];
    let clip = Clip {
        duration: 0.8,
        keys: keys.map(|(at, key)| (at, key.to_owned())).to_vec(),
        ..Clip::default()
    };
    let class = |id: &str| ClassInfo {
        id: id.into(),
        display_key: None,
        display_name: None,
        is_variant: false,
    };
    // Alice, holding K, and the mage's id.
    let fresh = || {
        let pool = FuelDef {
            max: 1.0,
            mode: FuelMode::Keep,
            rate: 0.0,
            flags: Vec::new(),
        };
        let times = KeyTimes {
            clips: vec![clip.clone()],
        };
        let mut rig = Rig::with_content(uses.clone(), prefabs.clone(), |content| {
            let mut content = content.with_fuels(FuelDefs::from_defs([(9, pool)]));
            content.classes =
                ClassCatalog::from_classes(&[class("knight"), class("mage")]).unwrap();
            content.move_keys = MoveKeys::from_iter([(path("leap"), times)]);
            content
        });
        let alice = rig.join(1);
        rig.outside(0, |instance, now| {
            instance.apply_effect((alice, alice, None), &path("keys"), Via::Hit, now)
        });
        let mage = rig.registry.content().classes.by_key("mage").unwrap().id;
        (rig, alice, mage)
    };
    let picker = PickedBy {
        item: 1,
        path: path("picker"),
        fuel: Some(path("picker")),
    };
    let begin = |counter| AbilityInput::Picked {
        item: 2,
        counter,
        path: path("leap"),
        hit: ShotHit::Full,
        picker: picker.clone(),
    };
    let end = |counter| end(counter, &path("leap"));
    let gains = |events: &[Outgoing]| {
        let gain =
            |e: &&WorldEvent| matches!(e, WorldEvent::FuelChanged { new, .. } if *new == 1.0);
        to(events, 1).into_iter().filter(gain).count()
    };
    let cancelled = |events: &[Outgoing], counter: i64| {
        (to(events, 1).into_iter()).any(|event| {
            matches!(event, WorldEvent::InteractionCancelled { counter: c, .. } if *c == counter)
        })
    };
    let cooled = |events: &[Outgoing]| -> Vec<String> {
        let started = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::CooldownStarted { started, .. } => Some(started.path.clone()),
            _ => None,
        });
        started.collect()
    };
    // Each tick from `from` to `to` ms, and the ms of each that gained.
    let ticks = |rig: &mut Rig, from: u64, to: u64| -> (Vec<Outgoing>, Vec<u64>) {
        let (mut all, mut gained) = (Vec::new(), Vec::new());
        for ms in (from..=to).step_by(40) {
            let events = rig.tick(ms);
            gained.extend((gains(&events) > 0).then_some(ms));
            all.extend(events);
        }
        (all, gained)
    };
    // In the official order: the key, then the end.
    let (mut rig, ..) = fresh();
    assert!(rig.view().content().abilities.engine_ready(&path("leap")));
    ticks(&mut rig, 40, 960);
    let begun = rig.input(1, 1_000, begin(1));
    assert_eq!(cooled(&begun), [path("picker"), path("leap")]);
    let (mut seen, gained) = ticks(&mut rig, 1_040, 1_560);
    seen.extend(rig.input(1, 1_600, end(1)));
    let (later, more) = ticks(&mut rig, 1_640, 1_960);
    assert_eq!((gained, more), (vec![1_320], vec![]));
    assert_eq!(gains(&seen) + gains(&later), 1);
    rig.input(1, 2_000, begin(2));
    let (refused, _) = ticks(&mut rig, 2_040, 2_280);
    assert!(cancelled(&refused, 2) && cooled(&refused).is_empty());
    // Ours: an end before the key.
    let (mut rig, ..) = fresh();
    rig.input(1, 1_000, begin(1));
    rig.input(1, 1_100, end(1));
    assert_eq!(ticks(&mut rig, 1_040, 1_560).1, [1_320]);
    // Snared.
    let (mut rig, alice, _) = fresh();
    rig.outside(900, |instance, now| {
        instance.apply_effect((alice, alice, None), &path("snare"), Via::Hit, now)
    });
    let held = rig.input(1, 1_000, begin(1));
    let (after, gained) = ticks(&mut rig, 1_040, 1_560);
    assert!(cancelled(&after, 1) && gained.is_empty());
    assert!(cooled(&held).is_empty() && cooled(&after).is_empty());
    // A class switch drops the key.
    let (mut rig, _, mage) = fresh();
    rig.input(1, 1_000, begin(1));
    let switched = (rig.registry).switch_class(&mut rig.store, SessionId(1), mage);
    assert_eq!(gains(&switched.unwrap()), 0);
    assert!(ticks(&mut rig, 1_120, 1_560).1.is_empty());
}

// a ride trigger

/// A ride trigger holds its effect while its player glides from foot, and the glide's end ends it.
#[test]
fn a_ride_trigger_holds_its_effect_while_its_player_glides_from_foot_and_its_end_ends_it() {
    use crate::abilities::Ride;
    use libretrv_content::tables::RIDE_TRIGGER_COMPONENT;
    let path = |name: &str| prefab_key(&format!("abilities/test/cf3_{name}"));
    let rides = |name, applies: &str, slot, kind| {
        let applies = Applies {
            effect: path(applies),
            by_holder: true,
            removed_at_end: true,
            ..Applies::default()
        };
        let detail = EffectDetail::RideTrigger {
            applies,
            slot,
            kind,
        };
        effect(&path(name), RIDE_TRIGGER_COMPONENT, -1.0, &[], detail)
    };
    let list = EffectDetail::Apply(ApplyEffects {
        effects: vec![path("t")],
        held: true,
        ends_children: true,
        delay: 2.0,
        ..ApplyEffects::default()
    });
    let charm = |name: &str, effects: &[&str]| AbilityUse {
        path: path(name),
        components: vec![ITEM_EFFECTS_USE],
        kind: UseKind::ItemEffects(ItemEffects {
            effects: effects.iter().map(|name| path(name)).collect(),
            casts: false,
        }),
        ..AbilityUse::default()
    };
    let prefabs = vec![
        rides("r", "s", 13, -1),
        rides("r2", "s2", -1, 2),
        effect(&path("s"), 0x5C, -1.0, &[], list),
        bare(&path("t"), -1.0),
        bare(&path("s2"), -1.0),
    ];
    let uses = vec![charm("charm", &["r"]), charm("charm2", &["r2"])];
    let mut rig = Rig::new(uses, prefabs);
    let (alice, _bob) = (rig.join(1), rig.join(2));
    // What Bob is told of effects on Alice: the prefab of each add, and how many ended.
    let told = |events: &[Outgoing]| {
        let (mut added, mut removed) = (Vec::new(), 0);
        for event in to(events, 2) {
            match event {
                WorldEvent::EffectAdded { holder, prefab, .. } if *holder == alice => {
                    added.push(prefab.clone());
                }
                WorldEvent::EffectRemoved { holder, .. } if *holder == alice => removed += 1,
                _ => {}
            }
        }
        (added, removed)
    };
    let (none, t, s2) = ((vec![], 0), vec![path("t")], vec![path("s2")]);
    let ride = |slot, kind| {
        AbilityInput::Rode(Ride {
            slot,
            kind,
            ..Ride::FOOT
        })
    };
    let (glide, foot) = (ride(Some(13), Some(2)), AbilityInput::Rode(Ride::FOOT));
    let worn = vec![(1, path("charm"))];
    let worn = rig.registry.wear(SessionId(1), worn, Vec::new(), rig.at(0));
    assert_eq!(told(&worn), none);
    assert_eq!(told(&rig.input(1, 100, glide.clone())), none);
    assert_eq!(told(&ticks(&mut rig, 120, 2_080)), none);
    assert_eq!(told(&ticks(&mut rig, 2_120, 2_160)), (t.clone(), 0));
    assert_eq!(told(&rig.input(1, 3_100, foot.clone())), (vec![], 1));
    // Ended 1.5 s in, a glide never gives T; nor does one off a mount, kept at the mount's 12.
    rig.input(1, 4_000, glide.clone());
    assert_eq!(told(&ticks(&mut rig, 4_040, 5_480)), none);
    rig.input(1, 5_500, foot.clone());
    rig.input(1, 6_000, ride(Some(12), Some(0)));
    rig.input(1, 6_500, ride(Some(12), Some(2)));
    assert_eq!(told(&ticks(&mut rig, 6_540, 9_000)), none);
    rig.input(1, 9_000, foot.clone());
    // A glide, a ride off it and a glide again: one S, so one T, 2 s after the first.
    rig.input(1, 10_000, glide.clone());
    ticks(&mut rig, 10_040, 10_480);
    rig.input(1, 10_500, ride(Some(12), Some(2)));
    ticks(&mut rig, 10_540, 10_980);
    rig.input(1, 11_000, glide.clone());
    assert_eq!(told(&ticks(&mut rig, 11_040, 13_200)), (t.clone(), 0));
    // R2 worn mid-glide holds S2 at once, R's end taking S and T; a mount's kind 0 takes S2, and a
    // glide off the mount gives it back.
    let wear = |rig: &mut Rig, name: &str, ms| {
        let worn = vec![(1, path(name))];
        (rig.registry).wear(SessionId(1), worn, Vec::new(), rig.at(ms))
    };
    assert_eq!(told(&wear(&mut rig, "charm2", 13_300)), (s2.clone(), 1));
    let mounted = rig.input(1, 13_500, ride(Some(12), Some(0)));
    assert_eq!(told(&mounted), (vec![], 1));
    assert_eq!(
        told(&rig.input(1, 14_000, ride(Some(12), Some(2)))),
        (s2, 0)
    );
    // R worn mid-glide from foot holds S at once, so T comes 2 s on.
    rig.input(1, 14_500, foot);
    rig.input(1, 15_000, glide);
    assert_eq!(told(&wear(&mut rig, "charm", 15_500)), (vec![], 1));
    assert_eq!(told(&ticks(&mut rig, 15_540, 17_700)), (t, 0));
}

// a polymorph past its end

/// A polymorph past its end holds while its player is mounted or runs another item's use.
#[test]
fn a_polymorph_past_its_end_holds_while_its_player_is_mounted_or_runs_another_items_use() {
    use crate::abilities::Ride;
    use libretrv_content::tables::{POLYMORPH_COMPONENT, Polymorph};
    let path = |name: &str| prefab_key(&format!("abilities/test/gl4_{name}"));
    let form = Polymorph {
        animations: "zq_form.gsf".to_owned(),
        skeleton: "zq_form.skeleton.gr2".to_owned(),
        costume: "zq_form.skeleton.gr2".to_owned(),
        ..Polymorph::default()
    };
    let form = EffectDetail::Polymorph(form);
    let prefabs = vec![
        effect(&path("f"), POLYMORPH_COMPONENT, 15.0, &[], form),
        bare(&path("n"), 15.0),
        bullet(0.1, ""),
    ];
    let uses = [(0, "item"), (18, "flame")].map(|(slot, name)| AbilityUse {
        path: path(name),
        slot_type: Some(slot),
        ..shooter(30.0, 1.0)
    });
    let mut rig = Rig::new(uses.to_vec(), prefabs);
    let alice = rig.join(1);
    rig.join(2);
    let put = |rig: &mut Rig, ms| {
        for name in ["f", "n"] {
            rig.outside(ms, |instance, now| {
                instance.apply_effect((alice, alice, None), &path(name), Via::Hit, now)
            });
        }
    };
    // How many ends Bob is told on Alice, and whether she wears F.
    let ended = |events: &[Outgoing]| {
        let ends = to(events, 2).into_iter();
        ends.filter(|e| matches!(e, WorldEvent::EffectRemoved { holder, .. } if *holder == alice))
            .count()
    };
    let formed = |rig: &Rig| rig.registry.polymorph(SessionId(1)).is_some();
    let rode = |slot, kind, mounted| {
        let (slot, kind) = (Some(slot), Some(kind));
        AbilityInput::Rode(Ride {
            slot,
            kind,
            mounted,
        })
    };
    put(&mut rig, 0);
    rig.input(1, 1_000, rode(12, 0, true));
    assert_eq!(ended(&ticks(&mut rig, 40, 16_000)), 1);
    assert!(formed(&rig));
    assert_eq!(ended(&ticks(&mut rig, 16_040, 20_000)), 0);
    rig.input(1, 20_000, AbilityInput::Rode(Ride::FOOT));
    assert_eq!((ended(&rig.tick(20_040)), formed(&rig)), (1, false));
    // A use: of slot type 0 it holds F, of 18 not; nor does a glide from foot not mounted.
    let begin = |name: &str, counter| begin(7, counter, &path(name));
    let end = |name: &str, counter| end(counter, &path(name));
    put(&mut rig, 30_000);
    rig.input(1, 44_000, begin("item", 1));
    assert_eq!(ended(&ticks(&mut rig, 30_040, 48_000)), 1);
    rig.input(1, 48_000, end("item", 1));
    assert_eq!((ended(&rig.tick(48_040)), formed(&rig)), (1, false));
    put(&mut rig, 60_000);
    rig.input(1, 74_000, begin("flame", 2));
    assert_eq!(ended(&ticks(&mut rig, 60_040, 76_000)), 2);
    rig.input(1, 76_000, end("flame", 2));
    put(&mut rig, 90_000);
    rig.input(1, 104_000, rode(13, 2, false));
    assert_eq!(
        (ended(&ticks(&mut rig, 90_040, 106_000)), formed(&rig)),
        (2, false)
    );
}

// a block trigger

/// A 0x310 block trigger runs its lists as feet land, and Touchdown explodes.
#[test]
fn a_block_trigger_runs_its_lists_as_feet_land_and_touchdown_explodes() {
    use crate::abilities::Ride;
    use libretrv_content::tables::{BLOCK_TRIGGER_COMPONENT, BlockEntry, NO_BLOCK};
    let path = |name: &str| prefab_key(&format!("abilities/test/cf4_{name}"));
    let entry = |name: &str, blocks: &[u32], tracked| BlockEntry {
        effect: path(name),
        blocks: blocks.iter().map(|&id| i64::from(id)).collect(),
        tracked,
    };
    let feet = vec![
        entry("e1", &[], true),
        entry("e2", &[NO_BLOCK.into()], true),
        entry("e3", &[STONE.0], false),
    ];
    let detail = EffectDetail::BlockTrigger {
        feet,
        body: Vec::new(),
        with_caster: true,
    };
    let prefabs = vec![
        effect(&path("b"), BLOCK_TRIGGER_COMPONENT, -1.0, &[], detail),
        bare(&path("e1"), -1.0),
        bare(&path("e2"), -1.0),
        bare(&path("e3"), -1.0),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let (alice, bob) = (rig.join(1), rig.join(2));
    let east = Rotation::new(std::f32::consts::FRAC_PI_2, 0.0);
    let step = |rig: &mut Rig, session: u64, ms: u64, y: f32| {
        let (at, now) = (Position::new(0.5, y, 0.5), rig.at(ms));
        (rig.registry).move_player_at(SessionId(session), at, east, [0.0; 3], now)
    };
    let step = |rig: &mut Rig, session, ms, y| step(rig, session, ms, y).unwrap();
    // What session 1 is told is held on `holder`, by prefab, B aside.
    let mut held = BTreeMap::new();
    let mut follow = |events: &[Outgoing], holder: EntityId| {
        for event in to(events, 1) {
            match event {
                WorldEvent::EffectAdded {
                    holder: on,
                    effect,
                    prefab,
                    ..
                } if *prefab != path("b") => {
                    held.insert(*effect, (*on, prefab.clone()));
                }
                WorldEvent::EffectRemoved { effect, .. } => {
                    held.remove(effect);
                }
                _ => {}
            }
        }
        let on = held.values().filter(|(on, _)| *on == holder);
        on.map(|(_, prefab)| prefab.clone())
            .collect::<BTreeSet<_>>()
    };
    let named = |names: &[&str]| names.iter().map(|name| path(name)).collect::<BTreeSet<_>>();
    step(&mut rig, 1, 0, GROUND + 5.0);
    step(&mut rig, 2, 0, GROUND);
    let put = |rig: &mut Rig, holder, ms| {
        rig.outside(ms, |instance, now| {
            instance.apply_effect((holder, holder, None), &path("b"), Via::Hit, now)
        })
    };
    let added = put(&mut rig, alice, 100);
    assert_eq!(follow(&added, alice), named(&[]));
    let landed = step(&mut rig, 1, 200, GROUND);
    assert_eq!(follow(&landed, alice), named(&["e1", "e3"]));
    let rose = step(&mut rig, 1, 300, GROUND + 2.0);
    assert_eq!(follow(&rose, alice), named(&["e2", "e3"]));
    let back = step(&mut rig, 1, 400, GROUND);
    assert_eq!(follow(&back, alice), named(&["e1", "e3"]));
    assert_eq!(follow(&put(&mut rig, bob, 500), bob), named(&["e1", "e3"]));

    let Some(real) = installed() else {
        return;
    };
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let alice = rig.join(1);
    rig.join(2);
    let passive = "abilities/crimefighter/passive".to_owned();
    rig.registry
        .wear(SessionId(1), vec![(1, passive)], Vec::new(), rig.at(0));
    let [ahead, _behind] = [4.5, -3.5].map(|x| rig.mob_at(standing_mob(), x, 0.5));
    step(&mut rig, 1, 0, GROUND);
    let small = prefab_key("abilities/crimefighter/divebomb_effect_trigger_small");
    // The 0x310s laid on Alice and the effects ended, and the mobs hit, among `events`.
    let seen = |events: &[Outgoing]| {
        let (mut laid, mut ended) = (Vec::new(), Vec::new());
        for event in to(events, 1) {
            match event {
                WorldEvent::EffectAdded {
                    holder,
                    effect,
                    prefab,
                    ..
                } if *holder == alice && *prefab == small => laid.push(*effect),
                WorldEvent::EffectRemoved { effect, .. } => ended.push(*effect),
                _ => {}
            }
        }
        (laid, ended, mobs_hit(events))
    };
    let glide = AbilityInput::Rode(Ride {
        slot: Some(13),
        kind: Some(2),
        ..Ride::FOOT
    });
    let foot = AbilityInput::Rode(Ride::FOOT);
    step(&mut rig, 1, 100, GROUND + 5.0);
    rig.input(1, 150, glide.clone());
    let (laid, ..) = seen(&ticks(&mut rig, 160, 2_240));
    assert_eq!(laid.len(), 1);
    let mut events = step(&mut rig, 1, 2_300, GROUND);
    events.extend(ticks(&mut rig, 2_320, 2_600));
    let (_, ended, hit) = seen(&events);
    assert!(ended.contains(&laid[0]));
    assert_eq!(hit, [ahead]);
    // A second landing, then a glide cut by a jump at 1.5 s: nothing.
    events = step(&mut rig, 1, 2_700, GROUND + 3.0);
    events.extend(step(&mut rig, 1, 2_800, GROUND));
    events.extend(ticks(&mut rig, 2_820, 3_200));
    rig.input(1, 3_300, foot.clone());
    events.extend(step(&mut rig, 1, 3_400, GROUND + 5.0));
    rig.input(1, 3_500, glide.clone());
    rig.input(1, 5_000, foot.clone());
    events.extend(ticks(&mut rig, 3_520, 6_000));
    events.extend(step(&mut rig, 1, 6_000, GROUND));
    events.extend(ticks(&mut rig, 6_040, 6_400));
    let (laid, _, hit) = seen(&events);
    assert!(laid.is_empty() && hit.is_empty());
    // The client's own order: the fold 0.15 over the ground, then the move onto it, which explodes.
    step(&mut rig, 1, 6_500, GROUND + 5.0);
    rig.input(1, 6_600, glide);
    let (laid, ..) = seen(&ticks(&mut rig, 6_620, 8_700));
    assert_eq!(laid.len(), 1);
    let mut events = step(&mut rig, 1, 8_750, GROUND + 0.15);
    rig.input(1, 8_760, foot);
    events.extend(ticks(&mut rig, 8_780, 8_900));
    let (_, ended, hit) = seen(&events);
    assert!(!ended.contains(&laid[0]) && hit.is_empty());
    let mut events = step(&mut rig, 1, 8_950, GROUND);
    events.extend(ticks(&mut rig, 8_960, 9_300));
    let (_, ended, hit) = seen(&events);
    assert!(ended.contains(&laid[0]));
    assert_eq!(hit, [ahead]);
}

// a teleport

const DASH: &str = "abilities/test/dash";
const DASH_SPAWN: &str = "abilities/test/dash_spawn";
const DASH_SNARE: &str = "abilities/test/dash_snare";
const DASH_GUARD: &str = "abilities/test/dash_guard";
const DASH_ITEM: u64 = 9_030;

/// A dash clamped to 15 hits each mob on its way once, roots all but a `noroot` one, and pays 45.
#[test]
fn a_dash_clamped_to_15_hits_each_mob_on_its_way_once_roots_all_but_a_noroot_one_and_pays_45() {
    use libretrv_content::tables::{DASH_COMPONENT, DamageModifier, Dash};
    let mut hit = hit(50, DASH_SPAWN);
    hit.hit.factor = 4.5;
    let dash = AbilityUse {
        path: prefab_key(DASH),
        components: vec![DASH_COMPONENT],
        kind: UseKind::Dash(Dash {
            hit: hit.clone(),
            slow: 0.5,
            cost: 45,
            cooldown: 0.0,
        }),
        hits: vec![(DASH_COMPONENT, 1, hit)],
        ..AbilityUse::default()
    };
    let root = |stat| Modifier {
        stat,
        ..crate::mobs::sheet::slow(0.0, "stasisblade", Modifier::DEFAULT_FLAGS)
    };
    let snare = EffectDetail::Stats(StatEffect {
        modifiers: vec![root(8), root(9)],
        holder_is_source: false,
    });
    let guard = EffectDetail::DamageModifier(DamageModifier {
        damage: 1.0,
        push: 0.0,
        push_floor: 0.0,
        capacity: -1.0,
        energy: 1.0,
        shows: false,
        types: Vec::new(),
    });
    let list = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(DASH_SNARE), prefab_key(DASH_GUARD)],
        ..ApplyEffects::default()
    });
    let prefabs = vec![
        effect(DASH_SPAWN, 0x5C, 0.0, &[], list),
        effect(DASH_SNARE, 0x110, 2.0, &["noroot"], snare),
        effect(DASH_GUARD, 0x20A, 2.0, &["noroot"], guard),
    ];
    let mut rig = Rig::new(vec![dash], prefabs);
    assert!(rig.view().content().abilities.engine_ready(DASH));
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[PHYSICAL_DAMAGE] = 100.0;
        seed.base_stats[MAX_ENERGY] = 100.0;
        seed
    });
    rig.join(2);
    let tagged = Prefab {
        tags: vec!["noroot".into()],
        ..Prefab::default()
    };
    let noroot = MobSeed {
        prefab: Some(Arc::new(tagged)),
        ..testmob()
    };
    let [first, second] = [3.5, 6.5].map(|x| rig.mob_at(testmob(), x, 0.5));
    let immune = rig.mob_at(noroot, 9.5, 0.5);
    rig.mob_at(testmob(), 17.5, 0.5);
    let begin = |counter| begin(DASH_ITEM, counter, DASH);
    let end = |counter| end(counter, DASH);
    rig.input(1, 10, begin(1));
    let (target, position) = ([20.5, 32.5, 0.5], [0.5, 32.0, 0.5]);
    let aim = AbilityInput::PositionTarget {
        counter: 1,
        target,
        position,
    };
    let aimed = rig.input(1, 20, aim);
    let relayed = WorldEvent::DashAimed {
        player: alice,
        item: DASH_ITEM,
        target,
        position,
    };
    assert_eq!((to(&aimed, 1), to(&aimed, 2)), (vec![], vec![&relayed]));
    // Each hit, then what its effect puts on; nothing past 15, and no move told.
    let ended = rig.input(1, 30, end(1));
    let told: Vec<(EntityId, String)> = (to(&ended, 1).into_iter())
        .filter_map(|event| match event {
            WorldEvent::MobHit { mob, amount, .. } => Some((*mob, amount.to_string())),
            WorldEvent::EffectAdded { holder, prefab, .. } => Some((*holder, prefab.clone())),
            _ => None,
        })
        .collect();
    let (hurt, snare, guard) = (
        "500".to_owned(),
        prefab_key(DASH_SNARE),
        prefab_key(DASH_GUARD),
    );
    let held = |mob| {
        [
            (mob, hurt.clone()),
            (mob, snare.clone()),
            (mob, guard.clone()),
        ]
    };
    let wanted = [held(first), held(second)].concat();
    assert_eq!(told, [wanted, vec![(immune, hurt.clone())]].concat());
    let paid = WorldEvent::EnergySet {
        player: alice,
        energy: 55,
    };
    assert!(to(&ended, 1).contains(&&paid));
    let moved = |event: &&WorldEvent| matches!(event, WorldEvent::PlayerMoved { .. });
    assert!(!to(&ended, 1).iter().any(moved));
    // The root and the guard go 2 s on.
    let removed = |events: &[Outgoing]| {
        let gone = |event: &&WorldEvent| matches!(event, WorldEvent::EffectRemoved { .. });
        to(events, 1).into_iter().filter(gone).count()
    };
    assert_eq!(
        (removed(&rig.tick(1_960)), removed(&rig.tick(2_080))),
        (0, 4)
    );
    // With no target, its end pays nothing and hits nothing.
    rig.input(1, 2_100, begin(2));
    let bare_end = rig.input(1, 2_110, end(2));
    let acted = |event: &&WorldEvent| {
        matches!(
            event,
            WorldEvent::EnergySet { .. } | WorldEvent::MobHit { .. }
        )
    };
    assert!(!to(&bare_end, 1).iter().any(acted));
}

// a blink

const BLINK: &str = "abilities/test/blink";
const BLINK_DECOY: &str = "abilities/test/blink_decoy";
const BLINK_ITEM: u64 = 9_040;

/// A blink pays above zero at its `SetDirection`, leaves its decoy and stops short of a wall.
#[test]
fn a_blink_pays_above_zero_at_its_direction_leaves_its_decoy_and_stops_short_of_a_wall() {
    use libretrv_content::tables::{BLINK_USE, Blink, SPAWNER_COMPONENT};
    let blink = AbilityUse {
        path: prefab_key(BLINK),
        components: vec![BLINK_USE, SPAWNER_COMPONENT],
        kind: UseKind::Blink(Blink {
            distance: 8.0,
            cost: 40,
            cooldown: 0.5,
            cooldown_vfx: String::new(),
            cooldown_sound: String::new(),
            aim_3d: true,
            unread: false,
        }),
        spawner: Some(Spawner {
            prefab: prefab_key(BLINK_DECOY),
            ..Spawner::default()
        }),
        ..AbilityUse::default()
    };
    let mut lure = decoy();
    lure.path = prefab_key(BLINK_DECOY);
    lure.components.push(0x154);
    lure.lifetime = Some(4.0);
    let mut rig = Rig::new(vec![blink], vec![lure]);
    assert!(rig.view().content().abilities.engine_ready(BLINK));
    let seeded = |mut seed: PlayerSeed| {
        seed.base_stats[MAX_ENERGY] = 100.0;
        seed.base_stats[ENERGY_REGEN] = 0.0;
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    };
    let (alice, bob) = (rig.join_seeded(1, seeded), rig.join_seeded(2, seeded));
    rig.place(2, 0.5, 10.5);
    rig.outside(0, |instance, now| {
        let player = instance.sim.players.get_mut(&SessionId(1)).unwrap();
        let stats = player.energy_stats();
        let _ = player.energy(now).set(50, stats);
    });
    let begin = |counter| begin(BLINK_ITEM, counter, BLINK);
    let aim = |counter| AbilityInput::Blink {
        counter,
        direction: [1.0, 0.0, 0.0],
    };
    let end = |counter| end(counter, BLINK);
    let energy = |events: &[Outgoing]| -> Vec<i32> {
        (to(events, 1).into_iter())
            .filter_map(|event| match event {
                WorldEvent::EnergySet { energy, .. } => Some(*energy),
                _ => None,
            })
            .collect()
    };
    let cooled = |events: &[Outgoing]| {
        (to(events, 1).into_iter()).any(|event| {
            matches!(event, WorldEvent::CooldownStarted { player, started }
                if *player == alice && started.cooldown.duration == 0.5)
        })
    };
    let at = |rig: &Rig, session| rig.registry.player(SessionId(session)).unwrap().position;
    let moved = |events: &[Outgoing]| {
        let moved = |event: &&WorldEvent| matches!(event, WorldEvent::PlayerMoved { .. });
        to(events, 1).iter().any(moved)
    };
    // The cooldowns run from the first tick.
    let run = |rig: &mut Rig, ms: std::ops::RangeInclusive<u64>| -> Vec<Outgoing> {
        ms.step_by(40).flat_map(|ms| rig.tick(ms)).collect()
    };
    rig.tick(0);
    // The begin alone does nothing; the direction pays, bears the decoy, starts the cooldown and
    // moves her, untold.
    let begun = rig.input(1, 0, begin(1));
    assert!(energy(&begun).is_empty() && sown(&begun).is_empty());
    let blinked = rig.input(1, 20, aim(1));
    rig.input(1, 30, end(1));
    assert_eq!(energy(&blinked), [10]);
    assert!(cooled(&blinked) && !moved(&blinked), "{blinked:?}");
    let [decoy] = sown(&blinked)[..] else {
        panic!("{blinked:?}");
    };
    let ([x, y, z], decoy, yaw) = (decoy.position, decoy.entity, decoy.yaw.unwrap());
    assert!(
        (x, z) == (0.5, 0.5) && (y - GROUND).abs() < 0.01,
        "{:?}",
        [x, y, z]
    );
    assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-5, "{yaw}");
    assert_eq!(at(&rig, 1), Position::new(8.5, GROUND, 0.5));
    // Cooling at 0.3 s, then paid at 0.6 s down to −30, then refused at 1.2 s by her energy.
    let mut late = rig.input(1, 300, begin(2));
    late.extend(rig.input(1, 310, aim(2)));
    late.extend(run(&mut rig, 40..=580));
    late.extend(rig.input(1, 600, begin(3)));
    late.extend(rig.input(1, 610, aim(3)));
    rig.input(1, 620, end(3));
    late.extend(run(&mut rig, 640..=1_160));
    late.extend(rig.input(1, 1_200, begin(4)));
    late.extend(rig.input(1, 1_210, aim(4)));
    late.extend(run(&mut rig, 1_240..=1_480));
    assert_eq!(energy(&late), [-30]);
    assert_eq!(sown(&late).len(), 1);
    let refused = (to(&late, 1).into_iter())
        .filter_map(|event| match event {
            WorldEvent::InteractionCancelled { counter, .. } => Some(*counter),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(refused, [2, 4]);
    // Her first decoy goes 4 s after its birth, neither hit nor dead before.
    let mut gone = None;
    for ms in (1_520..=4_200).step_by(40) {
        for event in to(&rig.tick(ms), 1) {
            match event {
                WorldEvent::AbilityEntityGone { entity, .. } if *entity == decoy => {
                    gone = gone.or(Some(ms));
                }
                WorldEvent::MobHit { mob, .. } | WorldEvent::MobRemoved { mob, .. } => {
                    assert_ne!(*mob, decoy, "{event:?}");
                }
                _ => {}
            }
        }
    }
    assert!(
        gone.is_some_and(|ms| (4_020..=4_080).contains(&ms)),
        "{gone:?}"
    );
    // Bob in one pass, his direction after his end, a wall 5 ahead: stopped short of its face by
    // his box's half width; a second direction does nothing.
    rig.wall(&[[5, 32, 10], [5, 33, 10]]);
    let mut pass = rig.input(2, 4_300, begin(1));
    pass.extend(rig.input(2, 4_300, end(1)));
    pass.extend(rig.input(2, 4_300, aim(1)));
    let born =
        |event: &&WorldEvent| matches!(event, WorldEvent::MinionSpawned(view) if view.owner == bob);
    let paid = |event: &&WorldEvent| matches!(event, WorldEvent::EnergySet { .. });
    assert_eq!(to(&pass, 2).into_iter().filter(born).count(), 1);
    assert_eq!(to(&pass, 2).into_iter().filter(paid).count(), 1);
    let x = at(&rig, 2).x;
    let half = crate::motion::PLAYER_BOUNDS[0] * 0.99 / 2.0;
    assert!((5.0 - half - x).abs() < 0.01, "{x}");
    let again = rig.input(2, 4_300, aim(1));
    let none = !to(&again, 2).iter().any(|event| born(event) || paid(event));
    assert!(none, "{again:?}");
}

// a charge

const RUSH: &str = "abilities/test/rush";

/// A charge hits each mob on its way once and stops by its three rules, with its end hit.
#[test]
fn a_charge_hits_each_mob_on_its_way_once_and_where_it_stops_by_its_three_rules() {
    use libretrv_content::tables::{DASH_COMPONENT, Rush};
    let (path, end) = (hit(30, ""), hit(70, ""));
    let rush = AbilityUse {
        path: prefab_key(RUSH),
        components: vec![DASH_COMPONENT],
        kind: UseKind::Rush(Rush {
            end: end.clone(),
            path: path.clone(),
            radius: 1.5,
            slow: 0.5,
            cost: 40,
            cooldown: 0.0,
        }),
        hits: vec![(DASH_COMPONENT, 1, end), (DASH_COMPONENT, 12, path)],
        ..AbilityUse::default()
    };
    let mut rig = Rig::new(vec![rush], Vec::new());
    assert!(rig.view().content().abilities.engine_ready(RUSH));
    // No mob fights them, so the mobs stand.
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[MAX_ENERGY] = 200.0;
        seed.with_loading(true)
    });
    rig.join_seeded(2, |seed| seed.with_loading(true));
    let [a, b, c] = [3.5, 8.5, 13.5].map(|x| rig.mob_at(testmob(), x, 0.5));
    rig.place(1, 0.5, 0.5);
    let step = |rig: &mut Rig, x: f32, ms| {
        let at = Position::new(x, GROUND, 0.5);
        let still = (Rotation::default(), [0.0; 3]);
        let moved = rig
            .registry
            .move_player_at(SessionId(1), at, still.0, still.1, rig.at(ms));
        hurt(&moved.unwrap())
    };
    let charge = |rig: &mut Rig, counter, x: f32, ms| {
        let begin = begin(DASH_ITEM, counter, RUSH);
        let begun = rig.input(1, ms, begin);
        let (target, position) = ([x, 32.5, 0.5], [0.5, 32.0, 0.5]);
        let aim = AbilityInput::PositionTarget {
            counter,
            target,
            position,
        };
        let aimed = rig.input(1, ms + 10, aim);
        let end = crate::test_rig::end(counter, RUSH);
        (begun, aimed, rig.input(1, ms + 20, end))
    };
    let (begun, aimed, ended) = charge(&mut rig, 1, 14.5, 10);
    let relayed = WorldEvent::DashAimed {
        player: alice,
        item: DASH_ITEM,
        target: [14.5, 32.5, 0.5],
        position: [0.5, 32.0, 0.5],
    };
    assert_eq!(to(&aimed, 2), [&relayed]);
    let paid = WorldEvent::EnergySet {
        player: alice,
        energy: 160,
    };
    assert!(to(&ended, 1).contains(&&paid));
    assert!(to(&ended, 2).contains(&&WorldEvent::InteractionEnded { player: alice }));
    let changes = |events: &[Outgoing]| -> Vec<StatChange> {
        let hers = |event: &WorldEvent| match event {
            WorldEvent::StatsChanged { player, change } if *player == alice => Some(change.clone()),
            _ => None,
        };
        to(events, 2).into_iter().filter_map(hers).collect()
    };
    let slowed = changes(&begun);
    let [StatChange { added, .. }] = &slowed[..] else {
        panic!("{slowed:?}");
    };
    let [(key, slow)] = &added[..] else {
        panic!("{added:?}");
    };
    assert_eq!(
        (slow.stat, slow.amount, slow.label.as_str()),
        (8, 0.5, "charge")
    );
    assert!(
        changes(&ended)
            .iter()
            .any(|change| change.removed == [*key])
    );
    // Its way, each mob once; then a position no closer, the end hit on the third; then nothing.
    let way: Vec<(EntityId, i64)> = (1..=6u16)
        .flat_map(|k| step(&mut rig, 0.5 + 2.0 * f32::from(k), 60 + 50 * u64::from(k)))
        .collect();
    assert_eq!(way, [(a, 30), (b, 30), (c, 30)]);
    assert_eq!(step(&mut rig, 12.5, 400), [(c, 70)]);
    assert!(step(&mut rig, 14.5, 450).is_empty());
    // With no position, its stop at 5 s from its jump at 620, with the end hit on the first.
    step(&mut rig, 2.5, 500);
    charge(&mut rig, 2, -10.5, 600);
    let ticked = [1_600, 5_600].map(|ms| hurt(&rig.tick(ms)));
    assert_eq!(ticked, [vec![], vec![]]);
    assert_eq!(hurt(&rig.tick(5_640)), [(a, 70)]);
    // An aim within a block: nothing paid, and its way hits nothing.
    let (_, _, ended) = charge(&mut rig, 3, 3.0, 5_700);
    let pays = |event: &&WorldEvent| matches!(event, WorldEvent::EnergySet { .. });
    assert!(!to(&ended, 1).iter().any(pays));
    assert!(step(&mut rig, 4.5, 5_800).is_empty());
    // A later begin in flight: the end hit, then the begin.
    charge(&mut rig, 4, 14.5, 5_900);
    let begin = begin(DASH_ITEM, 5, RUSH);
    let begun = rig.input(1, 6_000, begin);
    assert_eq!(hurt(&begun), [(a, 70)]);
    let seen = to(&begun, 2);
    let first = |hit: fn(&&WorldEvent) -> bool| seen.iter().position(hit);
    let started = first(|event| matches!(event, WorldEvent::InteractionStarted { .. }));
    let landed = first(|event| matches!(event, WorldEvent::MobHit { .. }));
    assert!(landed.is_some() && landed < started);
    // Its aim at x 14.0 lies 0.48 above the feet: a position at 13.15, d² 0.96, flies on past the
    // three mobs; one at 13.35, d² 0.66, below 1.5 × 0.5 though not (1.5 × 0.5)², stops it.
    step(&mut rig, 0.5, 6_050);
    charge(&mut rig, 6, 14.5, 6_100);
    let way = step(&mut rig, 13.15, 6_200);
    assert_eq!(way, [(a, 30), (b, 30), (c, 30)]);
    assert_eq!(step(&mut rig, 13.35, 6_250), [(c, 70)]);
}

// a player's leap

const SLAM: &str = "abilities/test/slam";

/// A leap jumps at its release and slams where it lands, or at once if it does not jump.
#[test]
fn a_leap_jumps_at_its_release_flies_and_slams_where_it_lands_and_one_that_does_not_jump_slams_at_once()
 {
    use libretrv_content::tables::{DASH_COMPONENT, LeapUse};
    let slam = hit(70, STUN);
    let leap = AbilityUse {
        path: prefab_key(SLAM),
        components: vec![DASH_COMPONENT],
        kind: UseKind::Leap(LeapUse {
            states: Default::default(),
            hit: slam.clone(),
            radius: 3.0,
            slow: 0.5,
            speed: 1.0,
            rise: 15.0,
            cost: 10,
            carry: 1.0,
            sweep: 1.0,
            cooldown: 15.0,
            unread: true,
        }),
        hits: vec![(DASH_COMPONENT, 1, slam)],
        ..AbilityUse::default()
    };
    let stun = EffectDetail::Stun(Stun {
        freezes_animation: true,
        field_3: false,
    });
    let mut rig = Rig::new(vec![leap], vec![effect(STUN, 0x1E4, 4.0, &[], stun)]);
    assert!(rig.view().content().abilities.engine_ready(SLAM));
    // No mob fights them, so the mobs stand.
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[MAX_ENERGY] = 50.0;
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed.with_loading(true)
    });
    rig.join_seeded(2, |seed| seed.with_loading(true));
    let [near, far] = [2.5, 6.5].map(|x| rig.mob_at(testmob(), x, 0.5));
    rig.place(1, 0.5, 0.5);
    let leap = |rig: &mut Rig, counter, x: f32, ms| {
        let begin = begin(DASH_ITEM, counter, SLAM);
        let begun = rig.input(1, ms, begin);
        let (target, position) = ([x, GROUND, 0.5], [0.5, GROUND, 0.5]);
        let aim = AbilityInput::PositionTarget {
            counter,
            target,
            position,
        };
        let aimed = rig.input(1, ms + 10, aim);
        let end = end(counter, SLAM);
        (begun, aimed, rig.input(1, ms + 20, end))
    };
    let (begun, aimed, ended) = leap(&mut rig, 1, 10.5, 10);
    let relayed = WorldEvent::DashAimed {
        player: alice,
        item: DASH_ITEM,
        target: [10.5, GROUND, 0.5],
        position: [0.5, GROUND, 0.5],
    };
    assert_eq!(to(&aimed, 2), [&relayed]);
    let jumped = WorldEvent::DashLeapt {
        player: alice,
        item: DASH_ITEM,
        velocity: [1.0, 15.0, 0.0],
    };
    assert!(to(&ended, 2).contains(&&jumped));
    let paid = WorldEvent::EnergySet {
        player: alice,
        energy: 40,
    };
    assert!(to(&ended, 1).contains(&&paid));
    let slowed = |events: &[Outgoing]| -> Vec<StatChange> {
        let hers = |event: &WorldEvent| match event {
            WorldEvent::StatsChanged { player, change } if *player == alice => Some(change.clone()),
            _ => None,
        };
        to(events, 2).into_iter().filter_map(hers).collect()
    };
    let [StatChange { added, .. }] = &slowed(&begun)[..] else {
        panic!("not one slow");
    };
    let [(key, _)] = &added[..] else {
        panic!("{added:?}");
    };
    assert!(slowed(&ended).iter().any(|change| change.removed == [*key]));
    // Its flight: the slam within a tick of 2 × 15 / 29 s from its jump at 30.
    let stunned = |events: &[Outgoing]| {
        to(events, 1).into_iter().any(|event| {
            matches!(event, WorldEvent::EffectAdded { holder, prefab, .. }
                if *holder == near && *prefab == prefab_key(STUN))
        })
    };
    let mut slammed = Vec::new();
    for ms in (70..=1_400).step_by(40) {
        let events = rig.tick(ms);
        if !hurt(&events).is_empty() {
            slammed.push((ms, hurt(&events), stunned(&events)));
        }
    }
    let [(at, hits, true)] = &slammed[..] else {
        panic!("{slammed:?}");
    };
    assert!((990..=1_110).contains(at), "{at}");
    assert_eq!(hits, &[(near, 70)]);
    assert!(!hits.iter().any(|(mob, _)| *mob == far));
    // Aimed within a block, past its cooldown: nothing paid, the slam at once.
    rig.tick(15_080);
    rig.place(1, 0.5, 0.5);
    let (_, _, ended) = leap(&mut rig, 2, 1.0, 15_100);
    let pays = |event: &&WorldEvent| matches!(event, WorldEvent::EnergySet { .. });
    assert!(!to(&ended, 1).iter().any(pays));
    assert_eq!(hurt(&ended), [(near, 70)]);
    // Cooling 10 s on: not started.
    let (begun, _, _) = leap(&mut rig, 3, 10.5, 25_100);
    let started = |event: &&WorldEvent| matches!(event, WorldEvent::InteractionStarted { .. });
    assert!(!to(&begun, 2).iter().any(started));
}

/// A leap's end is heard after its slam at the landing, not at its release.
#[test]
fn a_leaps_end_is_heard_after_its_slam_at_the_landing_not_at_its_release() {
    use libretrv_content::tables::{DASH_COMPONENT, LeapUse};
    const WORN: &str = "abilities/test/leap_trigger";
    let slam = hit(10, "");
    let leap = AbilityUse {
        path: prefab_key(SLAM),
        slot_type: Some(2),
        components: vec![DASH_COMPONENT],
        kind: UseKind::Leap(LeapUse {
            states: Default::default(),
            hit: slam.clone(),
            radius: 3.0,
            slow: 0.5,
            speed: 0.0,
            rise: 15.0,
            cost: 0,
            carry: 0.0,
            sweep: 1.0,
            cooldown: 0.0,
            unread: true,
        }),
        hits: vec![(DASH_COMPONENT, 1, slam)],
        ..AbilityUse::default()
    };
    let trigger = Trigger {
        on_begin: 2,
        removes_at_end: true,
        ..hearing(by_holder(MARK))
    };
    let stun = EffectDetail::Stun(Stun {
        freezes_animation: true,
        field_3: false,
    });
    let prefabs = vec![
        effect(WORN, 0x12C, -1.0, &[], EffectDetail::Trigger(trigger)),
        bare(MARK, -1.0),
        effect(STUN, 0x1E4, 0.1, &[], stun),
    ];
    let mut rig = Rig::new(vec![leap], prefabs);
    // No mob fights them, so the mob stands.
    let alice = rig.join_seeded(1, |mut seed| {
        seed.base_stats[MAX_ENERGY] = 50.0;
        seed.with_loading(true)
    });
    rig.join_seeded(2, |seed| seed.with_loading(true));
    let mob = rig.mob_at(testmob(), 2.5, 0.5);
    rig.place(1, 0.5, 0.5);
    rig.outside(0, |instance, now| {
        instance
            .sim
            .apply((alice, alice, None), WORN, Via::Hit, now);
    });
    let mark = prefab_key(MARK);
    // What Bob is told in order: the slam's hit on the mob, and the marker put on or taken off.
    let told = |events: &[Outgoing]| -> Vec<&'static str> {
        let seen = to(events, 2).into_iter().filter_map(|event| match event {
            WorldEvent::MobHit { mob: hit, .. } if *hit == mob => Some("hit"),
            WorldEvent::EffectAdded { holder, prefab, .. }
                if *holder == alice && *prefab == mark =>
            {
                Some("on")
            }
            WorldEvent::EffectRemoved { holder, .. } if *holder == alice => Some("off"),
            _ => None,
        });
        seen.collect()
    };
    // A begin, its marker on at the next tick, then an aim at x `x` and the end.
    let leap = |rig: &mut Rig, counter, x: f32, ms| {
        let begin = begin(DASH_ITEM, counter, SLAM);
        let mut seen = told(&rig.input(1, ms, begin));
        seen.extend(told(&rig.tick(ms + 30)));
        assert_eq!(seen, ["on"]);
        let target = [x, GROUND, 0.5];
        let position = [0.5, GROUND, 0.5];
        let aim = AbilityInput::PositionTarget {
            counter,
            target,
            position,
        };
        rig.input(1, ms + 40, aim);
        let end = end(counter, SLAM);
        told(&rig.input(1, ms + 50, end))
    };
    // Aimed 11 ahead: on 0.3 s into the flight, off after the slam about 2 × 15 / 29 s on (the
    // long first step of the copy's fall lands it a little early).
    assert!(leap(&mut rig, 1, 11.5, 10).is_empty());
    assert!(told(&rig.tick(360)).is_empty());
    let mut landed = Vec::new();
    for ms in (400..=1_400).step_by(40) {
        let seen = told(&rig.tick(ms));
        if !seen.is_empty() {
            landed.push((ms, seen));
        }
    }
    let [(at, seen)] = &landed[..] else {
        panic!("{landed:?}");
    };
    assert!((900..=1_160).contains(at), "{at}");
    assert_eq!(seen, &["hit", "off"]);
    // Aimed within a block: the slam at once, then off.
    assert_eq!(leap(&mut rig, 2, 1.0, 2_000), ["hit", "off"]);
    // A begin mid-flight lands it: the slam, off, and on again at the next tick.
    assert!(leap(&mut rig, 3, 11.5, 3_000).is_empty());
    assert!(told(&rig.tick(3_300)).is_empty());
    let begin = begin(DASH_ITEM, 4, SLAM);
    assert_eq!(told(&rig.input(1, 3_400, begin)), ["hit", "off"]);
    assert_eq!(told(&rig.tick(3_440)), ["on"]);
    let end = |counter| end(counter, SLAM);
    assert_eq!(told(&rig.input(1, 3_500, end(4))), ["hit", "off"]);
    // Stunned, a leap's begin, aim and end queue, then another begin: when the stun goes, within
    // the begins' deadlines, the leap starts and jumps, and the later begin lands it first.
    rig.outside(4_000, |instance, now| {
        instance
            .sim
            .apply((alice, alice, None), STUN, Via::Hit, now);
    });
    let begin = |counter| crate::test_rig::begin(DASH_ITEM, counter, SLAM);
    let aim = AbilityInput::PositionTarget {
        counter: 5,
        target: [11.5, GROUND, 0.5],
        position: [0.5, GROUND, 0.5],
    };
    for (ms, input) in [
        (4_010, begin(5)),
        (4_020, aim),
        (4_030, end(5)),
        (4_040, begin(6)),
    ] {
        assert!(told(&rig.input(1, ms, input)).is_empty());
    }
    assert!(told(&rig.tick(4_060)).is_empty());
    // The stun's off, then the slam, the leap's end taking its begin's queued marker with it;
    // the later begin's marker on at the next tick, off at its end.
    assert_eq!(told(&rig.tick(4_150)), ["off", "hit"]);
    assert_eq!(told(&rig.tick(4_190)), ["on"]);
    assert_eq!(told(&rig.input(1, 4_200, end(6))), ["hit", "off"]);
}

/// The mobs hit among `events` to session 1, with how much.
fn hurt(events: &[Outgoing]) -> Vec<(EntityId, i64)> {
    let hit = |event: &&WorldEvent| match event {
        WorldEvent::MobHit { mob, amount, .. } => Some((*mob, *amount as i64)),
        _ => None,
    };
    to(events, 1).iter().filter_map(hit).collect()
}

// a renew and a swept sphere

const ROOTER: &str = "abilities/test/rooter";
const ROOT_BULLET: &str = "abilities/test/root_bullet";
const SWORD: &str = "abilities/test/sword";
const SWORD_BULLET: &str = "abilities/test/sword_bullet";
const RENEW: &str = "abilities/test/renew";
const BIG: &str = "abilities/test/big";
const BIG_BULLET: &str = "abilities/test/big_bullet";

/// A sword's 0x1C8 renews a held root alone, and its swept sphere meets a mob beside its way.
#[test]
fn a_swords_renew_restarts_a_held_root_alone_and_a_swept_sphere_meets_a_mob_beside_its_way() {
    use libretrv_content::tables::Renew;
    let gun = |path: &str, bullet: &str, pierces| {
        let mut gun = shooter(100.0, 1.0);
        gun.path = prefab_key(path);
        if let UseKind::Shooter(shooter) = &mut gun.kind {
            (shooter.bullets, shooter.pierces_bodies) = (vec![prefab_key(bullet)], pierces);
        }
        gun
    };
    let mut big = projectile(BIG_BULLET, 0x40F, None, hit(100, ""), 0.0);
    big.projectile.as_mut().unwrap().body = Some(MeleeShape::Sphere { radius: 2.0 });
    let root = |stat| Modifier {
        stat,
        ..crate::mobs::sheet::slow(0.0, "stasisblade", Modifier::DEFAULT_FLAGS)
    };
    let snare = EffectDetail::Stats(StatEffect {
        modifiers: vec![root(8), root(9)],
        holder_is_source: false,
    });
    let list = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(DASH_SNARE), prefab_key(DASH_GUARD)],
        ..ApplyEffects::default()
    });
    let renew = EffectDetail::Renew(Renew {
        effects: vec![prefab_key(DASH_SNARE)],
        by_source: false,
    });
    let prefabs = vec![
        effect(DASH_SPAWN, 0x5C, 0.0, &[], list),
        effect(DASH_SNARE, 0x110, 2.0, &[], snare),
        bare(DASH_GUARD, 2.0),
        projectile(ROOT_BULLET, 0x40F, None, hit(100, DASH_SPAWN), 0.0),
        projectile(SWORD_BULLET, 0x40F, None, hit(100, RENEW), 0.0),
        effect(RENEW, 0x1C8, -1.0, &[], renew),
        big,
    ];
    let guns = vec![
        gun(ROOTER, ROOT_BULLET, false),
        gun(SWORD, SWORD_BULLET, true),
        gun(BIG, BIG_BULLET, true),
    ];
    let mut rig = Rig::new(guns, prefabs);
    assert!(rig.view().content().abilities.engine_ready(SWORD));
    let alice = rig.join(1);
    rig.join(2);
    // Out of the mobs' sight, on Alice's line along x, C beside it.
    let [a, b] = [40.5, 43.5].map(|x| rig.mob_at(testmob(), x, 0.5));
    let c = rig.mob_at(testmob(), 46.5, 2.5);
    rig.place(2, 0.5, 200.5);
    let way = ([0.5, 33.2, 0.5], [1.0, 0.0, 0.0]);
    let mut told: Vec<(u64, WorldEvent)> = Vec::new();
    for ms in (40..=4_200).step_by(40) {
        let fired = [(40, ROOTER), (1_560, SWORD), (2_520, BIG)];
        let mut events = match fired.iter().find(|(at, _)| *at == ms) {
            Some((_, gun)) => rig.outside(ms, |instance, now| {
                instance.fire(shot(alice, gun, 1, way, now), now)
            }),
            None => Vec::new(),
        };
        events.extend(rig.tick(ms));
        told.extend(to(&events, 1).into_iter().map(|event| (ms, event.clone())));
    }
    // A's root and guard, its renew and B's; nothing on C.
    let added: Vec<(EntityId, &str, EntityId, Instant)> = (told.iter())
        .filter_map(|(_, event)| match event {
            WorldEvent::EffectAdded {
                holder,
                effect,
                prefab,
                start,
                ..
            } => Some((*holder, prefab.as_str(), *effect, *start)),
            _ => None,
        })
        .collect();
    let names: Vec<(EntityId, &str)> = added.iter().map(|&(holder, p, ..)| (holder, p)).collect();
    let [rooting, guarding, renewing] = [DASH_SNARE, DASH_GUARD, RENEW].map(prefab_key);
    let wanted = [
        (a, &rooting),
        (a, &guarding),
        (a, &renewing),
        (b, &renewing),
    ];
    assert_eq!(names, wanted.map(|(holder, p)| (holder, p.as_str())));
    let ((snare, rooted), guard) = ((added[0].2, added[0].3), added[1].2);
    // The snare alone restarts, 1.5 s on.
    let refreshed: Vec<(EntityId, EntityId, Instant)> = (told.iter())
        .filter_map(|(_, event)| match event {
            WorldEvent::EffectRefreshed {
                holder,
                effect,
                start,
                ..
            } => Some((*holder, *effect, *start)),
            _ => None,
        })
        .collect();
    let [(holder, effect, renewed)] = refreshed[..] else {
        panic!("one refresh: {refreshed:?}");
    };
    assert_eq!((holder, effect), (a, snare));
    let secs = |from: Instant, to: Instant| to.saturating_duration_since(from).as_secs_f32();
    assert!((1.4..1.6).contains(&secs(rooted, renewed)));
    // The guard goes 2 s after the root, the snare 2 s after its renew.
    let removed = |effect: EntityId| {
        let gone = told.iter().find(|(_, event)| {
            matches!(event, WorldEvent::EffectRemoved { effect: gone, .. } if *gone == effect)
        });
        rig.at(gone.expect("removed").0)
    };
    assert!((2.0..2.08).contains(&secs(rooted, removed(guard))));
    assert!((2.0..2.08).contains(&secs(renewed, removed(snare))));
    // The sword, a point, hits A and B; the sphere meets C too.
    let hit = |from: u64, until: u64| -> Vec<EntityId> {
        let during = told.iter().filter(|(ms, _)| (from..until).contains(ms));
        let hits = during.filter_map(|(_, event)| match event {
            WorldEvent::MobHit { mob, .. } => Some(*mob),
            _ => None,
        });
        hits.collect()
    };
    assert_eq!(hit(1_560, 2_520), [a, b]);
    assert!(hit(2_520, 4_240).contains(&c));
}

/// A hit's f20 goes on its shooter, refreshed by each hit, and none comes from a block.
#[test]
fn a_hits_f20_goes_on_its_shooter_refreshed_by_each_hit_and_none_from_a_block() {
    const SPAWNER: &str = "abilities/test/slowfall_spawner";
    const FALL: &str = "abilities/test/slowfall";
    const STEADY: &str = "abilities/test/stability";
    let mut bullet = bullet(0.25, "");
    if let Some(projectile) = bullet.projectile.as_mut() {
        projectile.hit = DamageParameters {
            second_effect: prefab_key(SPAWNER),
            ..hit(0, "")
        };
    }
    let list = ApplyEffects {
        effects: vec![prefab_key(FALL), prefab_key(STEADY)],
        ..ApplyEffects::default()
    };
    let stability = StatEffect {
        modifiers: vec![modifier(6, 1, 100.0, "")],
        holder_is_source: false,
    };
    let prefabs = vec![
        bullet,
        effect(SPAWNER, 0x5C, 0.0, &[], EffectDetail::Apply(list)),
        refreshable(effect(FALL, 0x1F8, 3.25, &[], EffectDetail::Other)),
        refreshable(effect(
            STEADY,
            0x110,
            3.25,
            &[],
            EffectDetail::Stats(stability),
        )),
    ];
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], prefabs);
    let (alice, _bob) = (rig.join(1), rig.join(2));
    let mob = rig.mob(1);
    rig.wall(&[[-2, 33, 0]]);
    let from = [0.5, 33.2, 0.5];
    // The effect events on Alice told to `session`: (prefab, id, refreshed).
    let on_alice = |events: &[Outgoing], session| -> Vec<(String, EntityId, bool)> {
        to(events, session)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::EffectAdded {
                    holder,
                    effect,
                    map: EffectMap::F1,
                    prefab,
                    caster,
                    ..
                } if *holder == alice && *caster == alice => Some((prefab.clone(), *effect, false)),
                WorldEvent::EffectRefreshed { holder, effect, .. } if *holder == alice => {
                    Some((String::new(), *effect, true))
                }
                WorldEvent::EffectAdded { holder, .. } if *holder == alice => {
                    panic!("{event:?}")
                }
                _ => None,
            })
            .collect()
    };
    // What Alice's hits, which deal nothing, struck.
    let struck = |events: &[Outgoing]| -> Vec<EntityId> {
        to(events, 1)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::NothingDealt { target, .. } => Some(*target),
                _ => None,
            })
            .collect()
    };
    // A bullet that stops on the block gives nothing.
    fired(&rig.fire(alice, from, [-1.0, 0.0, 0.0], 1, 0));
    let blocked = ticks(&mut rig, 40, 80);
    assert!(gone(&blocked).len() == 1 && on_alice(&blocked, 1).is_empty());
    // The first hit on the mob: both on Alice, told to both players, none on the mob.
    fired(&rig.fire(alice, from, [1.0, 0.0, 0.0], 2, 80));
    let first = ticks(&mut rig, 120, 160);
    assert_eq!(struck(&first), [mob]);
    let added = on_alice(&first, 1);
    assert_eq!(on_alice(&first, 2), added);
    let names: Vec<&str> = added.iter().map(|(name, ..)| name.as_str()).collect();
    assert_eq!(names, [prefab_key(FALL), prefab_key(STEADY)]);
    let ids: Vec<EntityId> = added.iter().map(|(_, id, _)| *id).collect();
    // Whether either player is told of an effect added to the mob.
    let on_mob = |events: &[Outgoing]| {
        [1, 2].into_iter().any(|session| {
            to(events, session).into_iter().any(
                |event| matches!(event, WorldEvent::EffectAdded { holder, .. } if *holder == mob),
            )
        })
    };
    assert!(!on_mob(&first));
    // The second, 120 ms later and while the mob still sleeps, refreshes both in place.
    fired(&rig.fire(alice, from, [1.0, 0.0, 0.0], 3, 200));
    let second = ticks(&mut rig, 240, 240);
    assert!(struck(&second) == [mob] && !on_mob(&second));
    let refreshed: Vec<(EntityId, bool)> = (on_alice(&second, 2).into_iter())
        .map(|(_, id, refreshed)| (id, refreshed))
        .collect();
    assert_eq!(refreshed, [(ids[0], true), (ids[1], true)]);
    // Both go 3.25 s after the second hit, not the first.
    rig.registry
        .despawn_mobs(SessionId(1), rig.at(280))
        .unwrap();
    let removed = |events: &[Outgoing]| -> Vec<EntityId> {
        to(events, 2)
            .into_iter()
            .filter_map(|event| match event {
                WorldEvent::EffectRemoved { holder, effect, .. } if *holder == alice => {
                    Some(*effect)
                }
                _ => None,
            })
            .collect()
    };
    assert!(removed(&ticks(&mut rig, 320, 3_440)).is_empty());
    assert_eq!(removed(&ticks(&mut rig, 3_480, 3_520)), ids);
}

/// Lucky Shot's triggers skip a blocked hit, execute a low victim once, and a dodge removes.
#[test]
fn lucky_shots_triggers_skip_a_blocked_hit_execute_a_low_victim_once_and_a_dodge_removes_by_path_and_tag()
 {
    const PROC: &str = "abilities/test/proc";
    const EXECUTE: &str = "abilities/test/execute";
    const ON_DODGE: &str = "abilities/test/on_dodge";
    const LUCKY: &str = "abilities/test/lucky";
    const GLIDE: &str = "abilities/test/glide";
    const SNIPE: &str = "abilities/test/snipe";
    const REMOVE: &str = "abilities/test/remove";
    const PLAIN: &str = "abilities/test/plain";
    const PLAIN_SHOOTER: &str = "abilities/test/plain_shooter";
    let mut bullet = bullet(0.25, "");
    bullet.tags = vec!["blocked".to_owned(), "snipe".to_owned()];
    if let Some(projectile) = bullet.projectile.as_mut() {
        projectile.hit = hit(300, "");
    }
    let sphere = Some(MeleeShape::Sphere { radius: 0.25 });
    let plain = projectile(PLAIN, 0x40F, sphere, hit(50, ""), 0.0);
    let mut plain_shooter = shooter(30.0, 1.0);
    plain_shooter.path = prefab_key(PLAIN_SHOOTER);
    if let UseKind::Shooter(shooter) = &mut plain_shooter.kind {
        shooter.bullets = vec![prefab_key(PLAIN)];
    }
    let (_, proc) = worn_trigger(PROC, LUCKY, |heard| {
        (heard.on_dealt, heard.cooldown) = (true, 5.0);
        heard.blocked_tags = vec!["blocked".to_owned()];
    });
    let (_, execute) = worn_trigger(EXECUTE, SNIPE, |heard| {
        (heard.on_low_victim, heard.health_share, heard.on_holder) = (true, 0.35, false);
        heard.dealt_tag = "snipe".to_owned();
    });
    let (_, on_dodge) = worn_trigger(ON_DODGE, REMOVE, |heard| heard.on_begin = 20);
    let mut none = hit(0, "");
    none.hit.damage_type = NEVER_APPLIED;
    let snipe = EffectDetail::Damage(Box::new(DamageOverTime {
        start: hit(1, ""),
        end: none.clone(),
        tick: none,
        ..over_time()
    }));
    let mut snipe = effect(SNIPE, 0x138, 0.1, &[], snipe);
    snipe.tags = vec!["snipe".to_owned()];
    let mut glide = bare(GLIDE, -1.0);
    glide.tags = vec!["glide".to_owned()];
    let remove = EffectDetail::Remove(Remove {
        paths: vec![prefab_key(LUCKY)],
        tags: vec!["glide".to_owned()],
    });
    let charm = AbilityUse {
        path: prefab_key(CHARM),
        components: vec![ITEM_EFFECTS_USE],
        kind: UseKind::ItemEffects(ItemEffects {
            effects: [PROC, EXECUTE, ON_DODGE, GLIDE].map(prefab_key).to_vec(),
            casts: false,
        }),
        ..AbilityUse::default()
    };
    let prefabs = vec![
        bullet,
        plain,
        proc,
        execute,
        on_dodge,
        snipe,
        glide,
        bare(LUCKY, 10.0),
        effect(REMOVE, 0x2F6, -1.0, &[], remove),
    ];
    let mut rig = Rig::new(vec![shooter(30.0, 1.0), plain_shooter, charm], prefabs);
    let (alice, _bob) = (rig.join(1), rig.join(2));
    let mob = rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1000.7), 1)[0];
    let worn = rig.registry.wear(
        SessionId(1),
        vec![(1, prefab_key(CHARM))],
        Vec::new(),
        rig.at(0),
    );
    // What Bob is told of effects on `holder`: (prefab, id) of each add, and each removal's id.
    let told = |events: &[Outgoing], holder: EntityId| {
        let (mut added, mut removed) = (Vec::new(), Vec::new());
        for event in to(events, 2) {
            match event {
                WorldEvent::EffectAdded {
                    holder: on,
                    prefab,
                    effect,
                    ..
                } if *on == holder => added.push((prefab.clone(), *effect)),
                WorldEvent::EffectRemoved {
                    holder: on, effect, ..
                } if *on == holder => removed.push(*effect),
                _ => {}
            }
        }
        (added, removed)
    };
    let mut worn = told(&worn, alice).0.into_iter();
    let (_, glide) = worn
        .find(|(name, _)| *name == prefab_key(GLIDE))
        .expect("told");
    // The mob's health after each hit Alice lands, as she is told, to a tenth.
    let health = |events: &[Outgoing]| -> Vec<f64> {
        let hits = to(events, 1).into_iter().filter_map(|event| match event {
            WorldEvent::MobHit {
                mob: on,
                health_after,
                ..
            } if *on == mob => Some((health_after * 10.0).round() / 10.0),
            _ => None,
        });
        hits.collect()
    };
    let mut shoot = |path: &str, draw: u64, ms: u64| {
        let aim = ([0.5, 33.2, 0.5], [1.0, 0.0, 0.0]);
        let mut events = rig.outside(ms, |instance, now| {
            instance.fire(shot(alice, path, draw, aim, now), now)
        });
        events.extend(ticks(&mut rig, ms + 40, ms + 160));
        events
    };
    // A blocked hit to 700.7 gives no buff, nor an execute; a plain one to 650.7 gives the buff.
    let blocked = shoot(SHOOTER, 1, 0);
    assert_eq!(
        (health(&blocked), told(&blocked, alice)),
        (vec![700.7], (vec![], vec![]))
    );
    let plain = shoot(PLAIN_SHOOTER, 2, 160);
    let (buff, _) = told(&plain, alice);
    let [(ref name, lucky)] = buff[..] else {
        panic!("{buff:?}")
    };
    assert!(health(&plain) == [650.7] && *name == prefab_key(LUCKY));
    // A snipe hit to 350.7, truncated to the 350 of 1000.7 × 0.35, executes once; one to 49.7 too.
    for (draw, ms, left) in [(3, 320, 350.7), (4, 480, 49.7)] {
        let sniped = shoot(SHOOTER, draw, ms);
        assert_eq!(health(&sniped), [left, left - 1.0], "{ms}");
        assert_eq!(told(&sniped, mob).0.len(), 1, "{ms}");
    }
    // A block from the bag removes nothing; the dodge removes the buff and the glide, a second
    // nothing.
    let mut other = |counter, path: &str, slot_type, ms| {
        let path = path.to_owned();
        let input = AbilityInput::Other {
            counter,
            path,
            slot_type,
        };
        rig.input(1, ms, input);
        told(&ticks(&mut rig, ms + 40, ms + 80), alice)
    };
    assert_eq!(
        other(5, "placeable/block/test/stone", None, 640),
        (vec![], vec![])
    );
    assert_eq!(
        other(6, "ability_dodge", Some(20), 760),
        (vec![], vec![lucky, glide])
    );
    assert_eq!(other(7, "ability_dodge", Some(20), 880), (vec![], vec![]));
}

/// A jump adds or refreshes the glide, a `Landed` trigger never fires, and a dodge ends it.
#[test]
fn a_jump_adds_or_refreshes_the_glide_and_a_dodge_ends_it() {
    const JUMP: &str = "abilities/test/jump_trigger";
    const LANDED: &str = "abilities/test/landed_trigger";
    const GLIDE: &str = "abilities/test/glide";
    const LANDING: &str = "abilities/test/landing";
    const ON_DODGE: &str = "abilities/test/on_dodge";
    const REMOVE: &str = "abilities/test/remove";
    let jump = |path, applies, phase| {
        let applies = by_holder(applies);
        let detail = EffectDetail::JumpTrigger {
            applies,
            phase,
            field_1: false,
        };
        effect(path, 0x388, -1.0, &[], detail)
    };
    let (_, on_dodge) = worn_trigger(ON_DODGE, REMOVE, |heard| heard.on_begin = 20);
    let remove = EffectDetail::Remove(Remove {
        paths: vec![prefab_key(GLIDE)],
        tags: Vec::new(),
    });
    let charm = AbilityUse {
        path: prefab_key(CHARM),
        components: vec![ITEM_EFFECTS_USE],
        kind: UseKind::ItemEffects(ItemEffects {
            effects: [JUMP, LANDED, ON_DODGE].map(prefab_key).to_vec(),
            casts: false,
        }),
        ..AbilityUse::default()
    };
    let prefabs = vec![
        jump(JUMP, GLIDE, 0),
        jump(LANDED, LANDING, 2),
        on_dodge,
        refreshable(effect(GLIDE, 0x1F8, 5.0, &[], EffectDetail::Other)),
        bare(LANDING, 5.0),
        effect(REMOVE, 0x2F6, -1.0, &[], remove),
    ];
    let mut rig = Rig::new(vec![charm], prefabs);
    let (alice, _bob) = (rig.join(1), rig.join(2));
    let worn = rig.registry.wear(
        SessionId(1),
        vec![(1, prefab_key(CHARM))],
        Vec::new(),
        rig.at(0),
    );
    // What Bob is told of effects on Alice: the prefab of each add, the id of each refresh and
    // each removal.
    let told = |events: &[Outgoing]| {
        let (mut added, mut refreshed, mut removed) = (Vec::new(), Vec::new(), Vec::new());
        for event in to(events, 2) {
            match event {
                WorldEvent::EffectAdded {
                    holder,
                    prefab,
                    effect,
                    ..
                } if *holder == alice => {
                    added.push((prefab.clone(), *effect));
                }
                WorldEvent::EffectRefreshed { holder, effect, .. } if *holder == alice => {
                    refreshed.push(*effect);
                }
                WorldEvent::EffectRemoved { holder, effect, .. } if *holder == alice => {
                    removed.push(*effect);
                }
                _ => {}
            }
        }
        (added, refreshed, removed)
    };
    let worn = told(&worn).0;
    assert!(
        worn.iter()
            .all(|(prefab, _)| *prefab == prefab_key(ON_DODGE)),
        "{worn:?}"
    );
    let jumped = told(&rig.input(1, 400, AbilityInput::Jumped));
    let [(ref prefab, glide)] = jumped.0[..] else {
        panic!("{jumped:?}")
    };
    assert!(*prefab == prefab_key(GLIDE) && jumped.1.is_empty() && jumped.2.is_empty());
    // A second jump 3 s on refreshes it in place; it ends at 8.4 s, within a tick.
    let mut later = told(&ticks(&mut rig, 440, 3_360));
    assert_eq!(later, (vec![], vec![], vec![]));
    assert_eq!(
        told(&rig.input(1, 3_400, AbilityInput::Jumped)),
        (vec![], vec![glide], vec![])
    );
    later = told(&ticks(&mut rig, 3_440, 8_360));
    assert_eq!(later, (vec![], vec![], vec![]));
    assert_eq!(
        told(&ticks(&mut rig, 8_400, 8_440)),
        (vec![], vec![], vec![glide])
    );
    // The next jump adds a fresh one, which the dodge ends.
    let again = told(&rig.input(1, 9_000, AbilityInput::Jumped)).0;
    let [(_, glide)] = again[..] else {
        panic!("{again:?}")
    };
    let dodge = AbilityInput::Other {
        counter: 1,
        path: "ability_dodge".to_owned(),
        slot_type: Some(20),
    };
    rig.input(1, 9_100, dodge);
    assert_eq!(
        told(&ticks(&mut rig, 9_120, 9_160)),
        (vec![], vec![], vec![glide])
    );
}

/// A jump or a placed block stops the player's energy regeneration for 1.5 s.
#[test]
fn a_jump_or_a_placed_block_stops_the_players_energy_regen_for_1_5_s() {
    use crate::{ContainerKind, ItemStack};
    const STOP: &str = "abilities/stop_energy_regen";
    let set_zero = Modifier {
        stat: ENERGY_REGEN as i64,
        op: 2,
        amount: 0.0,
        label: "stopenergyregen".to_owned(),
        ..cast_slow()
    };
    let stats = StatEffect {
        modifiers: vec![set_zero],
        holder_is_source: false,
    };
    let mut stop = refreshable(effect(STOP, 0x110, 1.5, &[], EffectDetail::Stats(stats)));
    stop.tags = vec!["transient".to_owned()];
    let mut rig = Rig::new(Vec::new(), vec![stop]);
    let data = &rig.registry.content().data;
    assert_eq!(data.player_jump_effects(), [STOP]);
    assert_eq!(data.player_place_effects(), [STOP]);
    let energetic = |mut seed: PlayerSeed| {
        seed.base_stats[MAX_ENERGY] = 100.0;
        seed.base_stats[ENERGY_REGEN] = 50.0;
        seed
    };
    let alice = rig.join_seeded(1, energetic);
    rig.join(2);
    // What `session` is told of `of`'s effects: mods put on and taken off, adds and refreshes.
    let told_of = |of: EntityId, events: &[Outgoing], session| {
        let mut seen = Vec::new();
        for event in to(events, session) {
            match event {
                WorldEvent::EffectStatsChanged { player, change, .. } if *player == of => {
                    seen.extend(change.added.iter().map(|(_, m)| format!("+{}", m.label)));
                    seen.extend(change.removed.iter().map(|_| "-".to_owned()));
                }
                WorldEvent::EffectAdded { holder, .. } if *holder == of => {
                    seen.push("added".to_owned());
                }
                WorldEvent::EffectRefreshed { holder, patch, .. } if *holder == of => {
                    seen.push(format!("refreshed, patch {patch}"));
                }
                _ => {}
            }
        }
        seen
    };
    let told = |events: &[Outgoing], session| told_of(alice, events, session);
    let energy = |rig: &Rig, ms| {
        let player = rig.view().player_state(SessionId(1)).unwrap();
        player.energy_at(rig.at(ms)).value()
    };
    rig.outside(0, |instance, now| {
        let player = instance.sim.players.get_mut(&SessionId(1)).unwrap();
        let stats = player.energy_stats();
        let _ = player.energy(now).set(20, stats);
    });
    ticks(&mut rig, 40, 360);
    let jumped = rig.input(1, 400, AbilityInput::Jumped);
    for session in [1, 2] {
        assert_eq!(told(&jumped, session), ["+stopenergyregen"]);
    }
    // Her energy stands still from the first tick after the jump.
    ticks(&mut rig, 440, 440);
    let still = energy(&rig, 440);
    assert!(still > 20.0, "{still}");
    let quiet = ticks(&mut rig, 480, 1_360);
    assert!(told(&quiet, 1).is_empty() && told(&quiet, 2).is_empty());
    assert!(near(energy(&rig, 1_400), still), "{}", energy(&rig, 1_400));
    let again = rig.input(1, 1_400, AbilityInput::Jumped);
    assert_eq!(told(&again, 1), ["refreshed, patch false"]);
    assert!(told(&again, 2).is_empty());
    // It comes off 1.5 s after the second jump, within a tick, and her energy grows again.
    let quiet = ticks(&mut rig, 1_440, 2_880);
    assert!(told(&quiet, 1).is_empty() && told(&quiet, 2).is_empty());
    let off = ticks(&mut rig, 2_920, 2_920);
    for session in [1, 2] {
        assert_eq!(told(&off, session), ["-"]);
    }
    ticks(&mut rig, 2_960, 4_000);
    assert!(energy(&rig, 4_000) > still + 4.0);
    // A block placed from the bag puts the same on its placer, told to everyone.
    let block = "placeable/block/textured/stone_01";
    let starter = vec![(ContainerKind::Build, 0, ItemStack::new(block, 5))];
    let carol = rig.join_seeded(3, |seed| energetic(seed).with_starter_items(starter));
    let at = BlockPos::new(6, 33, 6);
    let placed = rig
        .registry
        .place_held_block(SessionId(3), at, Block::Palette(STONE), block, None)
        .unwrap();
    assert!(placed.change.is_some());
    for session in [1, 3] {
        let told = told_of(carol, &placed.events, session);
        assert_eq!(told, ["+stopenergyregen"]);
    }
}

/// A trigger's f20 takes off what its begin put on at any end of that use.
#[test]
fn a_triggers_f20_takes_off_what_its_begin_put_on_at_any_end_of_that_use() {
    const TRIGGER: &str = "abilities/test/ice_trigger";
    const CONVERT: &str = "abilities/test/convert_ice";
    let flame = AbilityUse {
        slot_type: Some(18),
        ..shooter(30.0, 1.0)
    };
    let trigger = Trigger {
        on_begin: 18,
        removes_at_end: true,
        ..hearing(by_holder(CONVERT))
    };
    // The three cells ahead of her feet, (0, 31, 1) to (0, 31, 3), stone (kind 3).
    let convert = libretrv_content::tables::BlockTransformer {
        cells: Cells::Shape {
            shape: MeleeShape::Box {
                size: [0.5, 0.5, 2.5],
            },
            offset: [0.0, -0.5, 2.0],
            air: false,
        },
        kinds: [vec![3], Vec::new()],
        supported: false,
        refused_flags: 2,
        put: libretrv_content::tables::PutBlock::Placeable(
            "placeable/block/glass/black_01".to_owned(),
        ),
        spare_holder: false,
        flags: [1, 0],
        lasts: Some(20.0),
        cap: None,
        period: 0.1,
        refused: Vec::new(),
        allowed: Vec::new(),
    };
    let prefabs = vec![
        bullet(0.25, ""),
        effect(TRIGGER, 0x12C, -1.0, &[], EffectDetail::Trigger(trigger)),
        effect(CONVERT, 0x1F4, -1.0, &[], EffectDetail::Convert(convert)),
    ];
    let mut rig = Rig::new(vec![flame], prefabs);
    let (alice, _) = (rig.join(1), rig.join(2));
    let ahead = [1, 2, 3].map(|z| BlockPos::new(0, 31, z));
    let protected = ahead[1];
    rig.outside(0, |instance, now| {
        let mut cell = instance.cell_at(protected, true).expect("stone");
        assert_eq!(cell.kind, 3);
        cell.data |= 2 << 29;
        instance.transient.set(protected, cell);
        instance
            .sim
            .apply((alice, alice, None), TRIGGER, Via::Hit, now);
    });
    let begin = |counter| begin(77, counter, SHOOTER);
    let end = |counter| end(counter, SHOOTER);
    let convert = prefab_key(CONVERT);
    let added = |told: &[Outgoing]| -> Vec<EntityId> {
        let added = to(told, 2).into_iter().filter_map(|event| match event {
            WorldEvent::EffectAdded {
                holder,
                effect,
                prefab,
                ..
            } if *holder == alice && *prefab == convert => Some(*effect),
            _ => None,
        });
        added.collect()
    };
    let removed = |told: &[Outgoing]| -> Vec<EntityId> {
        let removed = to(told, 2).into_iter().filter_map(|event| match event {
            WorldEvent::EffectRemoved { holder, effect, .. } if *holder == alice => Some(*effect),
            _ => None,
        });
        removed.collect()
    };
    let changed = |told: &[Outgoing]| -> Vec<(BlockPos, Block)> {
        let changes = to(told, 1).into_iter().filter_map(|event| match event {
            WorldEvent::BlocksChanged(changes) => Some(changes.iter().map(|c| (c.pos, c.block))),
            _ => None,
        });
        changes.flatten().collect()
    };
    let glass = Block::Palette(BlockId(2));
    // Begin, then the tick: held and told, two cells of glass.
    rig.input(1, 10, begin(1));
    let told = rig.tick(40);
    let [ice] = added(&told)[..] else {
        panic!("{told:?}");
    };
    let put = changed(&told);
    assert_eq!(put, [(ahead[0], glass), (ahead[2], glass)]);
    // The End takes it off, told; nothing is put after, and the cells go back 20 s after.
    let ended = rig.input(1, 100, end(1));
    assert_eq!(removed(&ended), [ice]);
    let later: Vec<Outgoing> = [140, 1_000, 19_000]
        .into_iter()
        .flat_map(|ms| rig.tick(ms))
        .collect();
    assert!(changed(&later).is_empty(), "{later:?}");
    let back = changed(&rig.tick(20_080));
    assert_eq!(
        back.iter().map(|(pos, _)| *pos).collect::<Vec<_>>(),
        [ahead[0], ahead[2]]
    );
    assert!(
        back.iter()
            .all(|(_, block)| *block == Block::Palette(STONE))
    );
    // A begin and its end before a tick: nothing put on, no cell changed.
    let mut told = rig.input(1, 20_100, begin(2));
    told.extend(rig.input(1, 20_110, end(2)));
    told.extend(rig.tick(20_120));
    assert_eq!((added(&told), changed(&told)), (vec![], vec![]));
    // trvd's take-back of a third begin takes it off as an End.
    rig.input(1, 20_200, begin(3));
    let [again] = added(&rig.tick(20_240))[..] else {
        panic!("no converter");
    };
    let taken = rig.input(1, 20_260, AbilityInput::Cancel { counter: 3 });
    assert_eq!(removed(&taken), [again]);
    // Its item leaving the bar mid-use takes a fourth begin's off as an End.
    rig.input(1, 20_300, begin(4));
    let [last] = added(&rig.tick(20_340))[..] else {
        panic!("no converter");
    };
    let gone = rig.registry.cancel_gone(SessionId(1), &[], rig.at(20_360));
    assert_eq!(removed(&gone), [last]);
}

/// Water a converter's patch feeds goes back with that patch, even where another patch's revert
/// woke it: a 2 by 2 of one holder's water for 2 s inside a ring of another's for 4 s leaves no
/// pool behind (the Uplands' plasma mortars, side by side on a slab, left one that ran for good).
#[test]
fn water_a_patch_feeds_goes_back_with_it_whatever_woke_it() {
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |mut content| {
        let mut palette = palette();
        palette.entries.push(PaletteEntry {
            index: 4,
            path: "placeable/block/gameplay/water".to_owned(),
            block_type: None,
            flags: None,
            value: None,
            raw: [Some(38), Some(0), Some(0)],
        });
        content.blocks = BlockCatalog::from_palette(&palette).unwrap();
        content
    });
    let holders = [rig.join(1), rig.join(2)];
    rig.place(1, 0.5, 0.5);
    rig.place(2, 0.5, 2.5);
    let water = |lasts| libretrv_content::tables::BlockTransformer {
        cells: Cells::Shape {
            shape: MeleeShape::Sphere { radius: 0.1 },
            offset: [0.0; 3],
            air: true,
        },
        kinds: [Vec::new(), Vec::new()],
        supported: false,
        refused_flags: 0,
        put: libretrv_content::tables::PutBlock::Placeable(
            "placeable/block/gameplay/water".to_owned(),
        ),
        spare_holder: false,
        flags: [0, 0],
        lasts: Some(lasts),
        cap: None,
        period: 100.0,
        refused: Vec::new(),
        allowed: Vec::new(),
    };
    // On the stone, y 32: the hole x and z 10 to 11, the ring round it 9 to 12.
    let hole: Vec<BlockPos> = [(10, 10), (11, 10), (10, 11), (11, 11)]
        .map(|(x, z)| BlockPos::new(x, 32, z))
        .into();
    let ring: Vec<BlockPos> = (9..=12)
        .flat_map(|x| (9..=12).map(move |z| BlockPos::new(x, 32, z)))
        .filter(|pos| !hole.contains(pos))
        .collect();
    rig.outside(0, |instance, _| {
        for (cells, holder, lasts) in [(&hole, holders[0], 2.0), (&ring, holders[1], 4.0)] {
            for pos in cells {
                let at = [pos.x, pos.y, pos.z].map(|v| v as f32 + 0.5);
                instance.sim.converting.push(crate::converters::Conversion {
                    transformer: water(lasts),
                    holder,
                    at,
                    yaw: 0.0,
                });
            }
        }
    });
    let kind = |rig: &Rig, pos: BlockPos| rig.view().cell_at(pos, true).map(|cell| cell.kind);
    rig.tick(40);
    assert!(
        hole.iter()
            .chain(&ring)
            .all(|&pos| kind(&rig, pos) == Some(19))
    );
    // The hole's water gone at 2 s, the ring's still cells fill it again; at 4 s the ring goes,
    // and every cell its water fed goes with it.
    for ms in (80..=12_000).step_by(40) {
        rig.tick(ms);
    }
    assert_eq!(rig.view().flow_counts().layer, 0);
    assert!(
        hole.iter()
            .chain(&ring)
            .all(|&pos| kind(&rig, pos) == Some(0))
    );
}

/// A `Transformer` (the ice mounts') puts its kind, of value 0, in the cells under its holder,
/// each keeping its quarter turn, and spares the cells its holder's box meets.
#[test]
fn a_transformer_puts_its_kind_keeps_the_turn_and_spares_its_holder() {
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |mut content| {
        let mut palette = palette();
        palette.entries.push(PaletteEntry {
            index: 4,
            path: "placeable/block/gameplay/permafrost".to_owned(),
            block_type: None,
            flags: None,
            value: None,
            raw: [Some(204), Some(0), Some(0)],
        });
        content.blocks = BlockCatalog::from_palette(&palette).unwrap();
        content
    });
    let holder = rig.join(1);
    rig.place(1, 0.5, 0.5);
    let frost = libretrv_content::tables::BlockTransformer {
        cells: Cells::Shape {
            shape: MeleeShape::Box {
                size: [0.25, 1.2, 0.25],
            },
            offset: [0.0, -0.5, 0.0],
            air: false,
        },
        kinds: [vec![3], Vec::new()],
        supported: false,
        refused_flags: 0,
        put: libretrv_content::tables::PutBlock::Kind(102),
        spare_holder: true,
        flags: [2, 0],
        lasts: Some(2.0),
        cap: None,
        period: 100.0,
        refused: Vec::new(),
        allowed: Vec::new(),
    };
    // Under her feet, (0, 31, 0) and (0, 30, 0), stone; the stone put at her shins, (0, 32, 0),
    // her box meets.
    let [shins, under, deeper] = [32, 31, 30].map(|y| BlockPos::new(0, y, 0));
    rig.outside(0, |instance, _| {
        let stone = instance.cell_at(under, true).expect("stone");
        instance.transient.set(shins, stone);
        let turned = libretrv_content::kiwi::Cell {
            data: stone.data | 1 << 27,
            ..stone
        };
        instance.transient.set(under, turned);
        instance.sim.converting.push(crate::converters::Conversion {
            transformer: frost,
            holder,
            at: [0.5, 32.0, 0.5],
            yaw: 0.0,
        });
    });
    rig.tick(40);
    let cell = |pos| rig.view().cell_at(pos, true).expect("a cell");
    assert_eq!(cell(shins).kind, 3);
    let [under, deeper] = [cell(under), cell(deeper)];
    assert_eq!((under.kind, deeper.kind), (102, 102));
    assert_eq!(under.data, 2 << 29 | 1 << 27);
    assert_eq!(deeper.data, 2 << 29);
}

/// A converter of the chosen block (the Bovine Buildmaster's, the Seed Sower's) lays it from its
/// rider's build bag on the open cells over the ground across its way, 1.5 blocks behind it, while
/// it moves: the block's own value under the converter's turn, its rider told too. An item whose
/// placement rules keep it out of the world lays nothing.
#[test]
fn a_mount_lays_its_riders_chosen_block_behind_it_from_the_bag() {
    use crate::{ContainerKind, ItemStack};
    use libretrv_content::tables::{ItemCatalog, ItemDef};
    // Two colour blocks of value 0x1234 (kind 24), the second placed only in a club's world.
    const GREEN: &str = "placeable/block/color/green_01";
    const CLUB_ONLY: &str = "placeable/block/color/club_01";
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |content| {
        let mut palette = palette();
        for (index, path) in [(4, GREEN), (5, CLUB_ONLY)] {
            palette.entries.push(PaletteEntry {
                index,
                path: path.to_owned(),
                block_type: None,
                flags: None,
                value: None,
                raw: [Some(48), Some(0), Some(0x2468)],
            });
        }
        let item = |path, placement_rules| ItemDef {
            stackable: true,
            placement_rules,
            ..ItemDef::new(path)
        };
        let not_public = crate::placement_rules::NOT_PUBLIC;
        let items = vec![item(GREEN, 0), item(CLUB_ONLY, not_public)];
        WorldContent {
            blocks: BlockCatalog::from_palette(&palette).unwrap(),
            ..content
        }
        .with_items(ItemCatalog::from_items(items))
    });
    let starter = vec![
        (ContainerKind::Build, 0, ItemStack::new(GREEN, 5)),
        (ContainerKind::Build, 1, ItemStack::new(CLUB_ONLY, 5)),
    ];
    let rider = rig.join_seeded(1, |seed| seed.with_starter_items(starter));
    let session = SessionId(1);
    let paver = libretrv_content::tables::BlockTransformer {
        cells: Cells::GroundPath {
            depth: 1,
            width: 3,
            ground: vec![3],
        },
        kinds: [Vec::new(), Vec::new()],
        supported: false,
        refused_flags: 0,
        put: libretrv_content::tables::PutBlock::Chosen { kinds: vec![24] },
        spare_holder: true,
        flags: [0, 0],
        lasts: None,
        cap: None,
        period: 100.0,
        refused: Vec::new(),
        allowed: Vec::new(),
    };
    // Facing +x, the cells it puts take the quarter turn 1.
    let lay = |rig: &mut Rig, chosen, x: f32, velocity| {
        rig.registry.choose_block(session, Some(chosen));
        let at = Position::new(x, GROUND, 4.5);
        (rig.registry
            .move_player(session, at, Rotation::default(), velocity))
        .unwrap();
        rig.outside(0, |instance, _| {
            instance.sim.converting.push(crate::converters::Conversion {
                transformer: paver.clone(),
                holder: rider,
                at: at.to_array(),
                yaw: std::f32::consts::FRAC_PI_2,
            });
        });
        let told = rig.tick(40);
        let own = told.iter().filter(|out| out.to == session);
        let changes = own.filter(|out| matches!(out.event, WorldEvent::BlocksChanged(_)));
        let row = [-1, 0, 1].map(|step| BlockPos::new(x as i32 + step, 32, 3));
        let cells = row.map(|pos| (rig.view().block_at(pos), rig.view().cell_at(pos, true)));
        (changes.count(), cells)
    };
    let held = |rig: &Rig, item| rig.registry.held_count(session, item);
    let laid = (Block::Palette(BlockId(4)), 1 << 27 | 0x1234);
    let shown = |cells: [(Block, Option<libretrv_content::kiwi::Cell>); 3]| {
        cells.map(|(block, cell)| (block, cell.map(|cell| cell.data)))
    };
    let (told, cells) = lay(&mut rig, 0, 0.5, [0.0; 3]);
    assert_eq!((told, cells.map(|(block, _)| block)), (0, [Block::Air; 3]));
    let (told, cells) = lay(&mut rig, 0, 0.5, [0.0, 0.0, 4.0]);
    assert_eq!((told, shown(cells)), (3, [(laid.0, Some(laid.1)); 3]));
    assert_eq!(held(&rig, GREEN), 2);
    // The club's block, refused in the hub: nothing laid, nothing spent.
    let (told, cells) = lay(&mut rig, 1, 10.5, [0.0, 0.0, 4.0]);
    assert_eq!((told, cells.map(|(block, _)| block)), (0, [Block::Air; 3]));
    assert_eq!(held(&rig, CLUB_ONLY), 5);
    // Under her and ahead, nothing.
    assert_eq!(rig.view().block_at(BlockPos::new(0, 32, 4)), Block::Air);
}

// building blocks the server changes

/// A mimic placed from the build bag becomes the block of its neighbour's cell as it shows, a
/// converter's ice over air too, with that cell's word, one mimic spent and the others told (its
/// placer gets its placing's answer from trvd); a monorail switch pressed takes its ring's next
/// piece, everyone told.
#[test]
fn a_placed_mimic_copies_its_neighbours_cell_as_shown_and_a_pressed_switch_turns() {
    use crate::{ContainerKind, ItemStack};
    const MIMIC: &str = "placeable/block/building/mimic_01";
    const ICE: BlockId = BlockId(5);
    const RAIL: BlockId = BlockId(6);
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |content| {
        let mut palette = palette();
        let entries = [
            (4, MIMIC, [344, 0, 0]),
            (5, "placeable/block/gameplay/permafrost", [204, 0, 0]),
            (6, "placeable/block/monorail/intersection_01", [242, 0, 20]),
        ];
        for (index, path, [kind, flags, value]) in entries {
            palette.entries.push(PaletteEntry {
                index,
                path: path.to_owned(),
                block_type: None,
                flags: None,
                value: None,
                raw: [Some(kind), Some(flags), Some(value)],
            });
        }
        WorldContent {
            blocks: BlockCatalog::from_palette(&palette).unwrap(),
            ..content
        }
    });
    let starter = vec![(ContainerKind::Build, 0, ItemStack::new(MIMIC, 3))];
    rig.join_seeded(1, |seed| seed.with_starter_items(starter));
    rig.join(2);
    // Beside the mimic's cell, over air, a converter's ice turned a quarter.
    let (at, side) = (BlockPos::new(5, 32, 5), BlockPos::new(6, 32, 5));
    let ice = libretrv_content::kiwi::Cell {
        kind: 102,
        data: 1 << 27,
        light: crate::columns::SOLID_LIGHT,
    };
    rig.outside(0, |instance, _| instance.transient.set(side, ice));
    let placed = rig
        .registry
        .place_held_block(SessionId(1), at, Block::Palette(BlockId(4)), MIMIC, None)
        .unwrap();
    let change = placed.change.map(|change| (change.pos, change.block));
    assert_eq!(change, Some((at, Block::Palette(ICE))));
    assert_eq!(rig.view().cell_at(at, true), Some(ice));
    assert_eq!(rig.registry.held_count(SessionId(1), MIMIC), 2);
    let told = |events: &[Outgoing], session| {
        let to = events.iter().filter(|out| out.to == SessionId(session));
        to.filter(|out| matches!(out.event, WorldEvent::BlocksChanged(_)))
            .count()
    };
    assert_eq!((told(&placed.events, 1), told(&placed.events, 2)), (0, 1));
    // A monorail intersection (value 10) pressed swaps to the other (14).
    let rail = BlockPos::new(8, 32, 8);
    rig.blocks(&[[8, 32, 8]], RAIL);
    let pressed = rig.registry.press_block(SessionId(1), rail).unwrap();
    let cell = rig.view().cell_at(rail, true).unwrap();
    assert_eq!((cell.kind, cell.data), (121, 14));
    assert_eq!((told(&pressed, 1), told(&pressed, 2)), (1, 1));
}

// what is told of held splitters and drains

/// The prefabs of a server-only kind the goldens show told, under `abilities/` (OBSERVED, the 0x102
/// adds and spawns of the five goldens of 103-455 to 103-457, 63 prefabs).
const TOLD_IN_GOLDENS: &str = "
    adventurer/revamp/boomerang_effect_stun_spawner chloromancer/big_effect_spawn_default
    dragon/gemopal_yeet_periodic equipment/enemydeath_heal equipment/enemydeath_movementspeed
    equipment/enemydeath_shield equipment/proc_balefire_soulthief_spawner
    equipment/proc_cooldown_reduction_5 equipment/proc_dragon_spawner
    gems/basic_attack_dot_spawner gems/battle_frenzy_spawner gems/battle_frenzy_spawner_large
    gems/flower_power_spawner gems/nova_dot gems/nova_dot_spawner gems/nova_snare_spawner
    gems/nova_stun gems/nova_stun_spawner gems/npcdeath_damage_aura_spawner
    gems/npcdeath_explosion_spawner gems/vampiric_spawner
    gunslinger/revamp/slowfall_dodge_removal_effects_spawner lunarlancer/revamp/basic_melee_energy
    lunarlancer/revamp/energy_remove_ondeath_spawner lunarlancer/revamp/gem_passive_spawner
    lunarlancer/revamp/gem_passive_spawner_transformed
    lunarlancer/revamp/lunar_leap_stat_buff_spawner
    lunarlancer/revamp/transform_fuel_remove_effect
    mods_01/adventurer/apply_cyclone_attack_combo_trigger
    mods_01/knight/apply_over_charge_effect_spawner mods_01/knight/over_charge_effect_spawner
    mods_01/neonninja/clone_jutsu_bomb_spawn mods_01/piratelord/apply_raiders_tag
    mods_01/shadowhunter/apply_tactical_shot_effect_spawner
    mods_01/shadowhunter/tactical_shot_effect_spawner neonninja/shadow_flip_effect_spawn
    neonninja/shadow_flip_effect_stealth_spawn
    progression/gathering/mount_block_harvester_effect_tier_chooser
    shadowhunter/revamp/dodge_buff_speed_splitter shadowhunter/revamp/dodge_combat_effects_spawner
    shadowhunter/revamp/passive_whisper_fuel_removel solarion/divine_radiance_trigger
    solarion/divine_radiance_trigger_phlame solarion/divine_radiance_trigger_sun_burn
    solarion/solar_wings_dodge_removal_effects_spawner
    subclass/adventurer/adventurer_effect_tier_chooser subclass/bard/battle_spawner
    subclass/bard/jubiliant_spawner subclass/bard/peaceful_spawner subclass/bard/periodic_spawner
    subclass/candy_barbarian/candy_barbarian_effect_tier_chooser
    subclass/dracolyte/dracolyte_effect_tier_chooser
    subclass/gun_slinger/gun_slinger_effect_tier_chooser
    subclass/ice_mage/ice_mage_effect_tier_chooser subclass/knight/knight_effect_defense_tier2
    subclass/knight/knight_effect_defense_tier9 subclass/knight/knight_effect_tier_chooser
    subclass/lunar_lancer/lunar_lancer_effect_tier_chooser
    subclass/neon_ninja/neon_ninja_effect_tier_chooser
    subclass/solarion/solarion_effect_tier_chooser
    subclass/tomb_raiser/tomb_raiser_effect_tier_chooser tombraiser/ghost_form_effect_spawn
    trickster/dodge_slowfall_listener
";

/// The install's told prefabs still show, and a draining minion is born as before.
#[test]
fn the_installs_told_prefabs_still_show_and_a_draining_minion_is_born_as_before() {
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    let install = libretrv_content::Install::open(root).unwrap();
    let real = WorldContent::from_install(&install, "en").unwrap();
    let (uses, prefabs) = (&real.abilities, &real.prefabs);
    for name in TOLD_IN_GOLDENS.split_whitespace() {
        let found = prefabs.get(&format!("abilities/{name}")).expect(name);
        assert!(crate::effects::shows(found), "{name}");
    }
    // A fuel tier's stats child too.
    let held_lists = prefabs
        .iter()
        .filter_map(|prefab| match &prefab.effect.as_ref()?.detail {
            EffectDetail::Apply(list) if list.held => Some(list.effects.iter().collect()),
            EffectDetail::FuelTiers(tiers) => Some(tiers.tiers.iter().flat_map(|t| &t.1).collect()),
            _ => None,
        });
    let in_held: BTreeSet<&String> = held_lists.flat_map(|list: Vec<_>| list).collect();
    let moved = |found: &Prefab| -> Option<&str> {
        let kind = found.effect.as_ref()?.component;
        let silent = crate::effects::SERVER_ONLY.contains(&kind) || kind == PULSE_COMPONENT;
        let shape = crate::effects::TOLD_SHAPE
            .iter()
            .any(|kind| found.has(*kind));
        let shows = crate::effects::shows(found);
        match kind {
            libretrv_content::tables::DRAIN_COMPONENT => Some("drain"),
            0x110 if in_held.contains(&found.path) && !shows => Some("stats child"),
            _ if silent && shape && !shows => Some("transient tag alone"),
            _ => None,
        }
    };
    let brain_uses: BTreeSet<&str> = (prefabs.iter())
        .flat_map(|prefab| prefab.sequences.iter().flat_map(|s| &s.abilities))
        .map(String::as_str)
        .collect();
    let brain_ready = (brain_uses.into_iter()).filter(|path| {
        libretrv_content::tables::Readiness::of_brain_use(path, prefabs).chain_ready()
    });
    let ability_ready =
        (uses.iter().map(|held| held.path.as_str())).filter(|path| uses.engine_ready(path));
    let mut ready: BTreeMap<String, (&str, Vec<&str>)> = BTreeMap::new();
    for start in ability_ready.chain(brain_ready) {
        let reach = match uses.get(start) {
            Some(held) => prefabs.reach(held.reaches()).prefabs,
            None => prefabs.reach_mob([start]).prefabs,
        };
        for found in reach {
            if let Some(why) = moved(found) {
                let entry = ready.entry(found.path.clone()).or_insert((why, Vec::new()));
                entry.1.push(start);
            }
        }
    }
    eprintln!("ready prefabs whose told state moves (why, reached from): {ready:?}");
    // The gems' too (worn, `Registry::class_gems`): the kill aura's stats child, untold
    // as the goldens show it (OBSERVED: 0 adds against its blast's 9, four Boomeranger probes).
    let gems = (real.items.under("")).filter(|item| item.gem.is_some());
    let gem_reach = gems.filter_map(|item| Some(prefabs.reach(uses.get(&item.path)?.reaches())));
    let gem_moves: BTreeSet<&str> = (gem_reach.flat_map(|reach| reach.prefabs))
        .filter(|found| moved(found).is_some())
        .map(|found| found.path.as_str())
        .collect();
    assert!(
        gem_moves
            .iter()
            .copied()
            .eq(["abilities/gems/npcdeath_damage_aura_stats"]),
        "{gem_moves:?}"
    );
    let every = prefabs.iter().filter(|found| moved(found).is_some());
    eprintln!(
        "prefabs whose told state moves, ready or not: {}",
        every.count()
    );
    // The Dracolyte idol minion's drain, never in its spawn, Shadow Flip's speed, whose mods alone
    // the goldens show (OBSERVED 5 of 5 flips), the unlisted Solarion's energy drain, Grave
    // Goliath's absorb splitter and drain, the ghost form's drain and stats child, the rest of the
    // Tomb Raiser's splitters, branches and drains, never told (OBSERVED), the Solarion's
    // passive's intercepts and drain, Crystal Pop's drain, the Lunar Lancer's form's stats child
    // and drain and its clone's drain (unlisted), Force Flash's pulse of a transient tag alone
    // (unlisted), the Vanguardian's stance boost and the Solarion's five Prismatic Burst stats,
    // fuel tiers' stats children, the Dino Tamer's two mounts' stats children, the subclass
    // passives' stats children (the Bard's and the Knight's mount tiers), the all-class
    // Pyrodisc gems' aura stats, which trvd does not socket, the lucky allies' coin and
    // pinzoin pulses of a transient tag alone (unlisted), worn with their lists, and as those the
    // delve banners' snare, energy and random-shader pulses, worn while equipped.
    let idol = "abilities/dracolyte/idol_bomb2_effect_minion";
    let golem = "abilities/tombraiser/ultimate_minion_effect_minion";
    let (tomb, others): (Vec<String>, Vec<String>) =
        (ready.into_keys()).partition(|path| path.starts_with("abilities/tombraiser/"));
    let others_moving = [
        "abilities/bard/singing_crystal_effect_trigger".into(),
        "abilities/crimefighter/effect_boost_melee".into(),
        "abilities/crimefighter/super_buff_melee_spawn_effects".into(),
        "abilities/dinotamer/dinomount_effect_stats".into(),
        format!("{idol}_lifetime_short"),
        "abilities/equipment/banner_ondamage_snare".into(),
        "abilities/equipment/banner_ontakedamage_restoreenergy".into(),
        "abilities/equipment/proc_coin_aoe_splitter".into(),
        "abilities/equipment/proc_pinzoin_aoe_splitter".into(),
        "abilities/gems/increase_attack_speed".into(),
        "abilities/gems/npcdeath_damage_aura_stats".into(),
        "abilities/lunarlancer/revamp/madness_effect_stats".into(),
        "abilities/lunarlancer/revamp/madness_minion_effect_minion_lifetime".into(),
        "abilities/lunarlancer/revamp/transform_drain".into(),
        "abilities/neonninja/shadow_flip_effect_stats".into(),
        "abilities/solarion/familiar_rebirth_intercept".into(),
        "abilities/solarion/passive_start_empty_energy".into(),
        "abilities/solarion/prismatic_burst_effect_stats_01".into(),
        "abilities/solarion/prismatic_burst_effect_stats_02".into(),
        "abilities/solarion/prismatic_burst_effect_stats_03".into(),
        "abilities/solarion/prismatic_burst_effect_stats_04".into(),
        "abilities/solarion/prismatic_burst_effect_stats_05".into(),
        "abilities/solarion/prismatic_burst_energy_drain".into(),
        "abilities/solarion/solar_wings_intercept".into(),
    ];
    let bard = ["battle", "jubiliant"].map(|name| {
        (2..=9).map(move |tier| format!("abilities/subclass/bard/{name}_effect_tier_{tier}"))
    });
    let knight = (1..=7).map(|tier| format!("abilities/subclass/knight/knight_effect_tier{tier}"));
    let others_moving: Vec<String> = (others_moving.into_iter())
        .chain(bard.into_iter().flatten())
        .chain(knight)
        .chain(["effects/delve/track_npc_random_aoe".into()])
        .collect();
    assert!(others.iter().eq(others_moving.iter()), "{others:?}");
    let earlier = [
        "abilities/tombraiser/ghost_form_effect_energy_drain".to_owned(),
        "abilities/tombraiser/ghost_form_effect_stats".to_owned(),
        format!("{golem}_absorb_splitter"),
        format!("{golem}_healthdrain"),
    ];
    let later = [
        "heal_minion_effect_minion_healthdrain",
        "passive_soulbuff_splitter",
        "primary_frenzy_1",
        "primary_frenzy_2",
        "primary_frenzy_3",
        "primary_minionfuel_splitter_1",
        "primary_minionfuel_splitter_2",
        "primary_minionfuel_splitter_3",
        "primary_summon_1",
        "primary_summon_1_frenzy_1",
        "primary_summon_1_frenzy_2",
        "primary_summon_2",
        "primary_summon_2_frenzy_1",
        "primary_summon_3",
        "throw_minion_effect_minion_frenzy_splitter",
        "throw_minion_effect_minion_lifetime_short",
        "throw_minion_effect_minion_lifetime_short_frenzy",
    ];
    let later = later.map(|name| format!("abilities/tombraiser/{name}"));
    let mut want: Vec<String> = earlier.into_iter().chain(later).collect();
    want.sort();
    assert_eq!(tomb, want);
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 100.5, 0.5);
    let born = rig.spawn(
        EntitySpawn::new(idol, [100.5, GROUND + 1.0, 3.5], alice),
        10,
    );
    // A minion's spawn carries no effect (`MinionView`), and nothing is told of its drain.
    let id = sown(&born).first().expect("born").entity;
    let told = to(&born, 2);
    let told_effects = told.iter().filter(|event| {
        matches!(
            event,
            WorldEvent::EffectAdded { .. }
                | WorldEvent::EffectRefreshed { .. }
                | WorldEvent::EffectRemoved { .. }
        )
    });
    assert_eq!(told_effects.count(), 0, "{told:?}");
    let held: Vec<u64> = rig
        .view()
        .effects()
        .on(id)
        .map(|held| held.component)
        .collect();
    assert_eq!(held, [libretrv_content::tables::DRAIN_COMPONENT]);
}

// a weapon hide and a scatter

const METEOR_SPAWNER: &str = "abilities/test/meteor_spawner";
const METEOR_SCATTER: &str = "abilities/test/meteor_scatter";

/// A thrown bomb hides its owner's weapon till it goes, and a player's scatter spawns about her.
#[test]
fn a_thrown_bomb_hides_its_owners_weapon_till_it_goes_and_a_players_scatter_spawns_about_her() {
    use libretrv_content::tables::{HOLDER_HIDE_COMPONENT, HolderHide, RANDOM_IN_RADIUS, Scatter};
    let mut bomb = icicle();
    bomb.path = prefab_key(BOMB);
    bomb.components.push(HOLDER_HIDE_COMPONENT);
    bomb.holder_hide = Some(HolderHide {
        hide: SlotHide {
            slot: 0,
            reason: 1,
            hides: true,
        },
        owners: true,
    });
    let spawner = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(METEOR_SCATTER)],
        ..ApplyEffects::default()
    });
    let scatter = EffectDetail::Spawn(SpawnPrefabs {
        place: RANDOM_IN_RADIUS.into(),
        scatter: Some(Box::new(Scatter {
            radius: [1.0, 6.0],
            drops: false,
        })),
        prefabs: vec![prefab_key(IMPACT); 8],
        flags: [true, true, true, false, false, false],
        ..SpawnPrefabs::default()
    });
    let prefabs = vec![
        bomb,
        impact(1.0, None),
        effect(METEOR_SPAWNER, 0x5C, f32::MIN, &[], spawner),
        effect(METEOR_SCATTER, 0x11A, f32::MIN, &[], scatter),
    ];
    let uses = vec![thrower_of(10.0, -20.0), item_burst(METEOR_SPAWNER)];
    let mut rig = Rig::new(uses, prefabs);
    let alice = rig.join(1);
    rig.join(2);
    rig.place(1, 40.5, 40.5);
    let hidden = |events: &[Outgoing]| -> Vec<(i64, i64)> {
        let told = to(events, 2).into_iter();
        told.filter_map(|event| match *event {
            WorldEvent::SlotHidden { player, slot, mask } if player == alice => Some((slot, mask)),
            _ => None,
        })
        .collect()
    };
    let thrown = throw_whole(&mut rig, 0, 1);
    assert_eq!(hidden(&thrown), [(0, 1)], "{thrown:?}");
    let bullet = to(&thrown, 1).into_iter().find_map(|event| match event {
        WorldEvent::BulletFired { bullet, .. } => Some(*bullet),
        _ => None,
    });
    let bullet = bullet.expect("thrown");
    let went = (40..=2_000).step_by(40).any(|ms| {
        let ticked = rig.tick(ms);
        let gone = gone(&ticked).iter().any(|(id, _)| *id == bullet);
        assert_eq!(hidden(&ticked), if gone { vec![(0, 0)] } else { vec![] });
        gone
    });
    assert!(went, "the bomb went");
    // Eight impacts, each within its cell of the ring from 1 to 6 about her.
    let cast = burst(&mut rig, 1, 2_100);
    let meteors: Vec<[f32; 3]> = (born(&cast).into_iter())
        .filter(|view| view.prefab == prefab_key(IMPACT))
        .map(|view| view.position)
        .collect();
    assert_eq!(meteors.len(), 8, "{cast:?}");
    let cell = std::f32::consts::FRAC_1_SQRT_2;
    for at in &meteors {
        let off = (at[0] - 40.5).hypot(at[2] - 40.5);
        assert!((1.0 - cell..=6.0 + cell).contains(&off), "{at:?}");
    }
    assert!(meteors.iter().any(|at| *at != meteors[0]), "{meteors:?}");
}

// an aura's buff

/// An aura holds its buff on a friend while its pulse finds him.
#[test]
fn an_aura_holds_its_buff_on_a_friend_while_its_pulse_finds_him() {
    use libretrv_content::tables::Aura;
    let path = |name: &str| prefab_key(&format!("abilities/test/ll6_{name}"));
    let pulse = |name: &str| Prefab {
        finder: Some(Box::new(finder_of(10, 6.0, &[FRIENDLY], NONE))),
        ..effect(
            &path(name),
            0x108,
            2.0,
            &[],
            EffectDetail::Pulse(Pulse {
                applies: Applies {
                    effect: path("aura"),
                    by_holder: true,
                    ..Applies::default()
                },
                period: 0.0667,
                ..still_pulse()
            }),
        )
    };
    let aura = EffectDetail::Aura(Aura {
        list: ApplyEffects {
            effects: vec![path("buff")],
            held: true,
            ends_children: true,
            ..ApplyEffects::default()
        },
        one_per_caster: false,
        keeps_with_source: false,
    });
    let buff = EffectDetail::Stats(StatEffect {
        modifiers: vec![modifier(8, 1, 10.0, "ll6")],
        holder_is_source: false,
    });
    let at_spawn = AtSpawn {
        inline: Vec::new(),
        effects: vec![path("pulse"), path("twin")],
    };
    let prefabs = vec![
        impact(3.0, Some(at_spawn)),
        pulse("pulse"),
        pulse("twin"),
        effect(&path("aura"), 0x240, f32::MIN, &[], aura),
        effect(&path("buff"), 0x110, f32::MIN, &[], buff),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let (alice, bob) = (rig.join(1), rig.join(2));
    rig.place(1, 40.5, 40.5);
    rig.place(2, 2.5, 0.5);
    // How many buffs Bob holds by the mods he is told of; the aura is never told.
    let mut held = BTreeSet::new();
    let mut count = |events: &[Outgoing]| {
        for event in to(events, 2) {
            match event {
                WorldEvent::EffectStatsChanged {
                    player,
                    effect,
                    change,
                    ..
                } if *player == bob => {
                    if !change.added.is_empty() {
                        held.insert(*effect);
                    } else if !change.removed.is_empty() {
                        held.remove(effect);
                    }
                }
                WorldEvent::EffectAdded { prefab, .. } => assert_ne!(*prefab, path("aura")),
                _ => {}
            }
        }
        held.len()
    };
    let spawned = rig.spawn(EntitySpawn::new(IMPACT, [0.5, GROUND, 0.5], alice), 0);
    let mut counts = vec![(0, count(&spawned))];
    for ms in (40..=2_400).step_by(40) {
        match ms {
            640 => rig.place(2, 20.5, 0.5),
            1_040 => rig.place(2, 2.5, 0.5),
            _ => {}
        }
        let ticked = rig.tick(ms);
        counts.push((ms, count(&ticked)));
    }
    // A fire every 80 ms on the rig's 40 ms ticks: each change within 80 ms of its cause.
    let at = |range: std::ops::RangeInclusive<u64>| -> BTreeSet<usize> {
        let within = counts.iter().filter(|(ms, _)| range.contains(ms));
        within.map(|(_, count)| *count).collect()
    };
    assert_eq!(at(0..=600), [1].into(), "{counts:?}");
    assert_eq!(at(720..=1_000), [0].into(), "{counts:?}");
    assert_eq!(at(1_120..=2_000), [1].into(), "{counts:?}");
    assert_eq!(at(2_080..=2_400), [0].into(), "{counts:?}");
}

// a grapple

const GRAPPLE: &str = "abilities/test/grapple";
const GRAPPLE_ITEM: u64 = 9_050;
const HOOK: &str = "abilities/test/hook";
const ATTACH: &str = "abilities/test/attach";
const LANDING: &str = "abilities/test/landing";

/// A held grapple pulls its player and lands with its blast, and a jump cuts it short.
#[test]
fn a_held_grapple_pulls_its_player_and_lands_with_its_blast_and_a_jump_cuts_it_short() {
    use libretrv_content::tables::{GRAPPLE_USE, Grapple, GrappleAttach, SPAWNER_COMPONENT};
    let grapple = AbilityUse {
        path: prefab_key(GRAPPLE),
        components: vec![GRAPPLE_USE, SPAWNER_COMPONENT],
        slot_type: Some(19),
        kind: UseKind::Grapple(Grapple {
            speed: 80.0,
            life: 0.6,
            cost: -8,
            cooldown: 6.0,
            unheld: 1.0,
            pull_speed: 35.0,
            hook: prefab_key(HOOK),
            pays_always: true,
            miss_cut: Some(0.0),
            unread: false,
        }),
        spawner: Some(Spawner {
            prefab: prefab_key(LANDING),
            ..Spawner::default()
        }),
        ..AbilityUse::default()
    };
    let mut hook = projectile(HOOK, 0x40F, None, hit(0, ""), 0.0);
    hook.spawner = Some(Box::new(Spawner {
        prefab: prefab_key(ATTACH),
        ..Spawner::default()
    }));
    let holds = EffectDetail::GrappleAttach(GrappleAttach {
        slot_types: vec![19],
        takes_off: false,
    });
    let mut held = effect(ATTACH, 0x27E, -1.0, &[], holds);
    held.path = format!("{}#0", prefab_key(ATTACH));
    let inline = vec![InlineEffect {
        class: "grappleattachedeffect".into(),
        effects: Vec::new(),
        prefab: Some(Box::new(held)),
    }];
    let mut attach = impact(
        8.0,
        Some(AtSpawn {
            inline,
            effects: Vec::new(),
        }),
    );
    attach.path = prefab_key(ATTACH);
    let prefabs = vec![hook, attach, blast(LANDING, 3.5, 10)];
    let mut rig = Rig::new(vec![grapple], prefabs);
    assert!(rig.view().content().abilities.engine_ready(GRAPPLE));
    rig.join_seeded(1, |mut seed| {
        seed.base_stats[MAX_ENERGY] = 100.0;
        seed.base_stats[ENERGY_REGEN] = 0.0;
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        seed
    });
    rig.place(1, 0.5, 0.5);
    rig.wall(&[[20, 32, 0], [20, 33, 0], [20, 34, 0]]);
    rig.outside(0, |instance, now| {
        let player = instance.sim.players.get_mut(&SessionId(1)).unwrap();
        let stats = player.energy_stats();
        let _ = player.energy(now).set(0, stats);
    });
    let begin = |counter| begin(GRAPPLE_ITEM, counter, GRAPPLE);
    let shot = |counter| AbilityInput::Shot {
        counter,
        origin: [0.5, GROUND + 1.0, 0.5],
        direction: [1.0, 0.0, 0.0],
    };
    let end = |counter| end(counter, GRAPPLE);
    let feet = |rig: &Rig| {
        rig.registry
            .player(SessionId(1))
            .unwrap()
            .position
            .to_array()
    };
    // Each tick from `from` to `to` (ms): its events to Alice and where she stood after it.
    let run = |rig: &mut Rig, from: u64, to: u64| -> Vec<(u64, Vec<Outgoing>, [f32; 3])> {
        let ticks = (from..=to).step_by(40);
        ticks.map(|ms| (ms, rig.tick(ms), feet(rig))).collect()
    };
    let born = |ticks: &[(u64, Vec<Outgoing>, [f32; 3])], prefab: &str| {
        let views = ticks.iter().flat_map(|(ms, events, _)| {
            born(events)
                .into_iter()
                .map(move |view| (*ms, view.clone()))
        });
        (views.filter(|(_, view)| view.prefab == prefab_key(prefab))).collect::<Vec<_>>()
    };
    let told = |events: &[Outgoing], what: &dyn Fn(&WorldEvent) -> bool| {
        to(events, 1).into_iter().any(what)
    };
    let gone = |ticks: &[(u64, Vec<Outgoing>, [f32; 3])], id: EntityId| {
        let went = |e: &WorldEvent| matches!(e, WorldEvent::AbilityEntityGone { entity, .. } if *entity == id);
        (ticks.iter().find(|(_, events, _)| told(events, &went))).map(|(ms, ..)| *ms)
    };
    let energy = |events: &[Outgoing]| -> Vec<i32> {
        (to(events, 1).into_iter())
            .filter_map(|event| match event {
                WorldEvent::EnergySet { energy, .. } => Some(*energy),
                _ => None,
            })
            .collect()
    };
    let distance = |a: [f32; 3], b: [f32; 3]| -> f32 {
        (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()
    };
    rig.tick(0);
    rig.input(1, 20, begin(1));
    rig.input(1, 100, shot(1));
    rig.input(1, 100, end(1));
    // A jump while the hook flies cuts nothing (FACT `FUN_1406e3ad0`).
    rig.input(1, 110, AbilityInput::Jumped);
    let ticks = run(&mut rig, 120, 1_400);
    let [(held, ref attach)] = born(&ticks, ATTACH)[..] else {
        panic!("not one attach");
    };
    // Held where the hook rests, 0.001 short of the wall's face (FACT `FUN_140784670`).
    assert!(
        (attach.position[0] - (20.0 - REST_OFFSET)).abs() < 1e-5,
        "{attach:?}"
    );
    let [(landed, ref landing)] = born(&ticks, LANDING)[..] else {
        panic!("not one landing");
    };
    let due = held as f32 + distance([0.5, GROUND, 0.5], attach.position) / 35.0 * 1000.0;
    assert!((landed as f32 - due).abs() <= 40.0, "{landed} {due}");
    let short = distance(landing.position, attach.position);
    assert!(short > 0.0 && short < 1.4, "{short}");
    let (_, events, at) = ticks.iter().find(|(ms, ..)| *ms == landed).unwrap();
    assert_eq!((energy(events), *at), (vec![8], landing.position));
    let moved = |e: &WorldEvent| matches!(e, WorldEvent::PlayerMoved { .. });
    assert!(!ticks.iter().any(|(_, events, _)| told(events, &moved)));
    assert_eq!(gone(&ticks, attach.entity), Some(landed + 40));
    assert_eq!(gone(&ticks, landing.entity), Some(landed + 80));
    // The second from the start, cut short by a jump 0.2 s after its hold: 16, no blast, no
    // more pull, and its cooldown done at the next tick.
    rig.place(1, 0.5, 0.5);
    rig.input(1, 6_500, begin(2));
    rig.input(1, 6_520, shot(2));
    rig.input(1, 6_520, end(2));
    let ticks = run(&mut rig, 6_520, 6_880);
    let [(held, _)] = born(&ticks, ATTACH)[..] else {
        panic!("not one attach");
    };
    let jumped = rig.input(1, held + 200, AbilityInput::Jumped);
    assert_eq!(energy(&jumped), [16]);
    let stood = feet(&rig);
    let ticks = run(&mut rig, held + 240, held + 1_000);
    assert!(born(&ticks, LANDING).is_empty() && ticks.iter().all(|(.., at)| *at == stood));
    let done = |e: &WorldEvent| {
        matches!(e, WorldEvent::CooldownCompleted { completion, .. }
            if completion.path == prefab_key(GRAPPLE))
    };
    let completed = ticks.iter().filter(|(_, events, _)| told(events, &done));
    assert_eq!(
        completed.map(|(ms, ..)| *ms).collect::<Vec<_>>(),
        [held + 240]
    );
}

// minion chains' readers

/// A meat's dino reads ready with bare health, a draw flag, an empty table and a parent's taunt.
#[test]
fn a_meats_dino_reads_ready_with_bare_health_a_draw_flag_an_empty_table_and_a_parents_taunt() {
    use libretrv_content::tables::Taunt;
    let path = |name: &str| prefab_key(&format!("abilities/test/dt1_{name}"));
    let mut spawn = spawner(&path("spawn"), &path("dino"), &[]);
    if let Some(Component {
        detail: EffectDetail::Spawn(spawn),
        ..
    }) = &mut spawn.effect
    {
        spawn.field_14 = vec![path("health")];
    }
    let health = EffectDetail::Stats(StatEffect {
        modifiers: Vec::new(),
        holder_is_source: false,
    });
    let taunt = EffectDetail::Taunt(Taunt { taunter: 0 });
    let bite = DamageInfo {
        factor: 1.75,
        ..DamageInfo::DEFAULT
    };
    let mut swing = brain_swing(&path("bite"), bite, MeleeShape::Sphere { radius: 1.0 }, 0.0);
    swing.brain_use = Some("AreaPhysics".into());
    swing.hits[0].2.on_hit = path("taunt");
    let base = vec![
        Prefab {
            path: path("meat"),
            components: vec![0x140, 0x142],
            at_spawn: Some(AtSpawn {
                inline: Vec::new(),
                effects: vec![path("spawn")],
            }),
            lifetime: Some(0.5),
            ..Prefab::default()
        },
        spawn,
        Prefab {
            path: path("dino"),
            behaviour: Some(Behaviour {
                class: "minionMelee".into(),
                reach: 2.0,
                give_up: 1.0,
                ..Behaviour::DEFAULT
            }),
            sequences: vec![brain_sequence(&[&path("bite")], 1)],
            ..chicken()
        },
        swing,
        effect(&path("taunt"), 0x296, 1.0, &[], taunt),
        effect(&path("health"), 0x110, f32::MIN, &[], health),
        bare(&path("draw"), 1.0),
    ];
    let ready = |change: &dyn Fn(&mut [Prefab])| {
        let mut prefabs = base.clone();
        change(&mut prefabs);
        Readiness::of_chain(&path("meat"), &Prefabs::from_prefabs(prefabs)).chain_ready()
    };
    let taunter = |prefabs: &mut [Prefab], by: i64| {
        prefabs[4].effect.as_mut().unwrap().detail = EffectDetail::Taunt(Taunt { taunter: by });
    };
    let meat_health = |prefabs: &mut [Prefab]| {
        prefabs[0].components.push(0x02);
        prefabs[0].health = Some(-1.0);
    };
    let draw = |prefabs: &mut [Prefab]| {
        if let Some(EffectDetail::Spawn(spawn)) = prefabs[1].effect.as_mut().map(|e| &mut e.detail)
        {
            spawn.field_14.push(path("draw"));
        }
    };
    let table = |prefabs: &mut [Prefab]| prefabs[2].components.push(0x4E);
    let empty = |prefabs: &mut [Prefab]| {
        table(prefabs);
        prefabs[2].empty_table = true;
    };
    let parent = |prefabs: &mut [Prefab]| taunter(prefabs, Taunt::PARENT);
    assert!(ready(&|_| {}), "the chain without the four");
    type Form<'a> = &'a dyn Fn(&mut [Prefab]);
    let forms: [Form<'_>; 4] = [&meat_health, &draw, &empty, &parent];
    for (n, form) in forms.iter().enumerate() {
        assert!(ready(form), "form {n}");
    }
    let all = |prefabs: &mut [Prefab]| forms.iter().for_each(|form| form(prefabs));
    assert!(ready(&all));
    let sheet = |prefabs: &mut [Prefab]| {
        meat_health(prefabs);
        prefabs[0].components.push(0x0E);
        prefabs[0].stats = Some(vec![0.0, 0.0, 10.0]);
    };
    assert!(!ready(&sheet), "a sheet and no death trigger");
    assert!(!ready(&table), "a table naming an item, spawned dropping");
    // Nor an empty table on a minion that does not walk, as the Bobble Pod's piñatas, whose spawn
    // takes no f14.
    let still = |prefabs: &mut [Prefab]| {
        let brain = prefabs[2].behaviour.as_mut().unwrap();
        brain.class = "turret".into();
        prefabs[2].sequences.clear();
        if let Some(EffectDetail::Spawn(spawn)) = prefabs[1].effect.as_mut().map(|e| &mut e.detail)
        {
            spawn.field_14.clear();
        }
    };
    assert!(ready(&still) && !ready(&|prefabs| (still(prefabs), empty(prefabs)).1));
    assert!(!ready(&|prefabs| taunter(prefabs, 2)), "its source's taunt");
}

/// The install's minion readers turn the Dino Tamer's Dino Buddies ready, and the Tomb Raiser's
/// passive, whose pets their summons' mods and taunt share.
#[test]
fn the_minion_readers_turn_the_dino_tamers_dino_buddies_and_the_tomb_raisers_passive_ready() {
    use libretrv_content::tables::Taunt;
    let Some(real) = installed() else {
        return;
    };
    let prefabs = &real.prefabs;
    fn detail(p: &Prefab) -> Option<&EffectDetail> {
        p.effect.as_ref().map(|effect| &effect.detail)
    }
    let parents = |p: &Prefab| matches!(detail(p), Some(EffectDetail::Taunt(t)) if t.taunter == Taunt::PARENT);
    let taunts: Vec<&str> = (prefabs.iter().filter(|p| parents(p)))
        .map(|p| p.path.as_str())
        .collect();
    assert_eq!(taunts, ["abilities/npc/summon/effect_taunt"]);
    let reaching = |p: &&Prefab| p.reaches().iter().any(|r| prefab_key(r) == taunts[0]);
    let swings: Vec<&Prefab> = prefabs.iter().filter(reaching).collect();
    assert!(!swings.is_empty());
    let mut users = Vec::new();
    for swing in &swings {
        let used = swing.brain_use.as_deref();
        assert!(
            used == Some("AreaPhysics") && swing.melee.is_some(),
            "{}",
            swing.path
        );
        let uses = |p: &&Prefab| {
            p.brain_abilities()
                .iter()
                .any(|a| prefab_key(a) == swing.path)
        };
        users.extend(prefabs.iter().filter(uses).map(|p| p.path.as_str()));
    }
    // The tank's and the Tomb Raiser's pets 4 and 5: a new user, a mob's above all, fails here.
    let pets = [
        "dinosaur_summon_tank",
        "tomb_raiser_subclass_pet4",
        "tomb_raiser_subclass_pet5",
    ];
    assert_eq!(users, pets.map(|pet| format!("npc/summon/{pet}")));
    let bare_health = |p: &Prefab| {
        let entity = p.effect.is_none() && p.kind != 0x58 && !p.is_minion() && !p.is_body();
        entity && p.health.is_some() && p.stats.is_none()
    };
    fn spawn(p: &Prefab) -> Option<&SpawnPrefabs> {
        match detail(p) {
            Some(EffectDetail::Spawn(spawn)) => Some(spawn),
            _ => None,
        }
    }
    let bare =
        |path: &String| matches!(prefabs.get(path).and_then(detail), Some(EffectDetail::Bare));
    let draws = |p: &Prefab| spawn(p).is_some_and(|spawn| spawn.field_14.iter().any(bare));
    let empty = |path: &String| {
        prefabs
            .get(path)
            .is_some_and(|p| p.is_minion() && p.empty_table)
    };
    let drops_empty = |p: &Prefab| {
        spawn(p).is_some_and(|spawn| spawn.flags[1] && spawn.prefabs.iter().any(empty))
    };
    let read = |p: &Prefab| bare_health(p) || draws(p) || drops_empty(p) || parents(p);
    let holders: Vec<&Prefab> = prefabs.iter().filter(|p| read(p)).collect();
    for holder in &holders {
        let ready = Readiness::of_chain(&holder.path, prefabs);
        let unread = (!ready.chain_ready()).then_some(&ready.unread);
        eprintln!("read by DT1: {} {unread:?}", holder.path);
    }
    let marker = "abilities/mods_01/dinotamer/deep_wounds_pet_effects_spawner";
    eprintln!(
        "{marker} ready: {}",
        Readiness::of_chain(marker, prefabs).chain_ready()
    );
    let turned = turned_ready(&real, |reach| reach.iter().any(|p| read(p)));
    let buddy =
        ["meat_summon", "ultimate/meat_summon"].map(|item| format!("abilities/dinotamer/{item}"));
    let tomb = "abilities/subclass/tomb_raiser/tomb_raiser".to_owned();
    assert_eq!(turned.uses, [&buddy[..], &[tomb]].concat());
    assert_eq!(
        turned.brain,
        ["abilities/NPC/summon/basic_attack_melee_taunt"]
    );
    let bite = prefab_key(turned.brain[0]);
    assert!(swings.iter().any(|swing| swing.path == bite));
    // Of the served mobs' own effects only the mana beeniebot's birth reads them (its prefab's
    // first at-spawn entry): a mob served since the gem worlds (the Skylands' mana mobs).
    assert_eq!(turned.own, ["npc/beeniebot_mana#0"]);
    // Nor does a mob trvd serves reach what they read: the roster's, the Titans' and what they
    // bear, their brains' uses and the keys these fire; but the mana mobs' mana spawns (the gem
    // worlds' mana mobs) and the giantlands blastflower's spawns, whose draws they read too (a
    // turret's moves, the spawner's to run).
    let tower = crate::tower::TowerData::builtin();
    let titans = tower.floors.iter().map(|floor| floor.titan.as_str());
    let borne = prefabs.reach_mob(titans.clone()).borne;
    let kinds = real.mob_kinds.values().map(|kind| &*kind.prefab);
    let titans = titans.filter_map(|titan| prefabs.get(titan));
    let mut roots: Vec<&str> = Vec::new();
    for creature in kinds.chain(titans).chain(borne) {
        roots.push(&creature.path);
        for used in creature.brain_abilities() {
            roots.push(used);
            for state in prefabs.get(used).into_iter().flat_map(Prefab::use_states) {
                roots.extend(real.keys.fired(creature, state));
            }
        }
    }
    let reached = prefabs.reach_mob(roots).prefabs;
    let served: Vec<&str> = (reached.iter().filter(|p| read(p)))
        .map(|p| p.path.as_str())
        .collect();
    let mana = ["water", "opal", "air", "fire"]
        .map(|kind| format!("effects/mysticism/system/spawn_{kind}"));
    let blastflower = ["caterpillar_spawn_biggest", "beetle_spawn", "hellbug_spawn"]
        .map(|spawn| format!("abilities/npc/giantlands/blastflower_{spawn}"));
    assert_eq!(served, [&mana[..], &blastflower[..]].concat(), "{served:?}");
    for dino in ["tank", "dps", "stun"] {
        let dino = format!("npc/summon/dinosaur_summon_{dino}");
        let creature = prefabs.get(&dino).expect("a dino");
        for bite in creature.brain_abilities() {
            let swing = real.swings.get(&dino, bite).expect("a rig's swing");
            let hits: Vec<f32> = swing.hits().collect();
            let windows = swing.hit_windows();
            eprintln!("{dino} {bite}: hit windows {windows:?}, hits {hits:?}");
            assert!(!(windows.is_empty() && hits.is_empty()), "{dino} {bite}");
        }
    }
}

// the death-tag gate and a netted kill's drop

/// A death-tag gate hears a netted mob's death alone, and its meat drops while the mob lies there.
#[test]
fn a_death_tag_gate_hears_a_netted_mobs_death_alone_and_its_meat_drops_while_the_mob_lies_there() {
    let path = |name: &str| prefab_key(&format!("abilities/test/dt2_{name}"));
    // A trigger heard on f9 alone, of `gate`, its effect on its holder or on the dead.
    let heard = |name: &str, applies: &str, gate: &str, on_holder| {
        let mut heard = full_trigger(&path(name), &path(applies));
        if let Some(EffectDetail::Trigger(trigger)) = heard.effect.as_mut().map(|e| &mut e.detail) {
            (trigger.on_healed, trigger.on_near_death) = (false, true);
            (trigger.dead_tag, trigger.on_holder) = (gate.into(), on_holder);
        }
        heard
    };
    let drop = PickupDrop {
        count: 1,
        item: path("meat"),
        reach: 45.0,
        personal: true,
        ..PickupDrop::default()
    };
    let drop = effect(
        &path("drop"),
        0x1D4,
        f32::MIN,
        &[],
        EffectDetail::Drop(drop),
    );
    let net = vec!["net".to_owned()];
    let prefabs = vec![
        heard("g", "k", "net", true),
        heard("u", "k2", "", true),
        heard("t", "drop", "net", false),
        drop,
        Prefab {
            path: path("meat"),
            components: vec![0x1D8],
            pickup_effects: vec![path("f")],
            ..Prefab::default()
        },
        Prefab {
            tags: net.clone(),
            ..bare(&path("n"), 10.0)
        },
        // Of 1 s, a tick every 0.5 s of 1,000.
        Prefab {
            path: path("burn"),
            tags: net,
            ..burn(0.5, hit(1_000, ""))
        },
        bare(&path("k"), 10.0),
        bare(&path("k2"), 10.0),
        bare(&path("f"), 10.0),
        blast(BLAST, 1.0, 1),
    ];
    let mut rig = Rig::new(Vec::new(), prefabs);
    let (alice, bob) = (rig.join(1), rig.join(2));
    let weak = || MobSeed {
        ai: standing_mob().ai,
        search: 0.0,
        ..MobSeed::new("testmob", Data::builtin(), 30.0)
    };
    let [m1, m2, m3] =
        [(4.5, 0.5), (4.5, 10.5), (-6.5, 0.5)].map(|(x, z)| rig.mob_at(weak(), x, z));
    rig.place(1, 0.5, 0.5);
    rig.place(2, 0.5, 3.5);
    let put = |rig: &mut Rig, holder, name: &str, ms| {
        rig.outside(ms, |instance, now| {
            let sim = &mut instance.sim;
            sim.apply((holder, alice, None), &path(name), Via::Applier, now)
        })
    };
    for name in ["g", "u", "t"] {
        put(&mut rig, alice, name, 0);
    }
    put(&mut rig, m1, "n", 0);
    put(&mut rig, m3, "burn", 300);
    let (mut adds, mut cubes, mut died) = (Vec::new(), Vec::new(), BTreeMap::new());
    let mut m1_gone = None;
    for ms in (40..=1_600).step_by(40) {
        if let Some(&(at, mob)) = [(0, m1), (200, m2)].iter().find(|blow| blow.0 + 40 == ms) {
            let place = rig.view().sim.at(mob, rig.at(at)).expect("placed");
            rig.spawn(EntitySpawn::new(BLAST, place, bob), at);
        }
        let events = rig.tick(ms);
        for event in to(&events, 1) {
            match event {
                WorldEvent::EffectAdded { holder, prefab, .. } => {
                    let marks = ["k", "k2", "f"];
                    if let Some(&name) = marks.iter().find(|name| *prefab == path(name)) {
                        adds.push((ms, *holder, name));
                    }
                }
                WorldEvent::LootSpawned(cube) => {
                    cubes.push((ms, cube.owner, [cube.at.x, cube.at.z]));
                }
                WorldEvent::MobHit {
                    mob, died: true, ..
                } => _ = died.insert(*mob, ms),
                WorldEvent::MobRemoved { mob, .. } if *mob == m1 => m1_gone = Some(ms),
                _ => {}
            }
        }
        let told = |event: &&WorldEvent| matches!(event, WorldEvent::LootSpawned(_));
        let theirs = to(&events, 2).into_iter().filter(told).count();
        assert_eq!(theirs, to(&events, 1).into_iter().filter(told).count());
    }
    let [d1, d2, d3] = [m1, m2, m3].map(|mob| died[&mob]);
    assert_eq!([d1, d2], [40, 240]);
    let heard = |name| -> Vec<u64> {
        let of = adds
            .iter()
            .filter(|(_, who, of)| *of == name && *who == alice);
        of.map(|(ms, ..)| *ms).collect()
    };
    // At the tick after each death, M2's heard by the ungated trigger alone.
    assert_eq!(heard("k"), [d1 + 40, d3 + 40], "{adds:?}");
    assert_eq!(heard("k2"), [d1 + 40, d2 + 40, d3 + 40]);
    // M1's meat at its block while it still lies there, and M3's; each picked for F on her.
    let at_m1 = (d1 + 40, alice, [4.5, 0.5]);
    assert_eq!(cubes, [at_m1, (d3 + 40, alice, [-6.5, 0.5])]);
    assert!(m1_gone.is_some_and(|gone| gone > d1 + 40), "{m1_gone:?}");
    let fed: Vec<_> = (adds.iter().filter(|(_, _, name)| *name == "f"))
        .map(|(ms, holder, _)| (*ms, *holder))
        .collect();
    assert_eq!(fed.len(), cubes.len(), "{fed:?}");
    for (&(ms, holder), &(dropped, ..)) in fed.iter().zip(&cubes) {
        let picked = dropped + 527..dropped + 527 + 40;
        assert!(holder == alice && picked.contains(&ms), "{fed:?} {cubes:?}");
    }
}

/// EV20, OT11: the bee's `nova_stinger`, a 0x246 ring of five stingers, spawns them once at its
/// state's `interruptible` (its `instant_spin` holds no `hit_begin`, FACT the install), each 1
/// block out from the bee's feet, 0.5 up, 72° apart from its facing on, flying straight out at
/// 10 blocks/s (FACT `FUN_1407966b0`, `FUN_14086c630`), and its use ends there.
#[test]
fn the_bees_nova_spawns_five_stingers() {
    use libretrv_content::tables::{PatternShape, SpawnPattern};
    const BEE: &str = "npc/test_bee";
    const NOVA: &str = "abilities/test/nova_stinger";
    let nova = Prefab {
        path: prefab_key(NOVA),
        pattern: Some(Box::new(SpawnPattern {
            state: "instant_spin".into(),
            spawns: vec![prefab_key(BULLET); 5],
            cooldown: 8.0,
            shape: PatternShape::Ring {
                radius: 1.0,
                velocity: [0.0, 0.0, 10.0],
                offset: [0.0, 0.5, 0.0],
            },
        })),
        ..Prefab::default()
    };
    let bee = Prefab {
        path: prefab_key(BEE),
        sequences: ["abilities/test/basic".to_owned(), NOVA.to_owned()]
            .map(|ability| Sequence {
                abilities: vec![ability],
                weight: 1,
                condition: None,
            })
            .into(),
        ..Prefab::default()
    };
    let spin = Clip {
        duration: 1.333,
        keys: vec![(0.933, "interruptible".to_owned())],
        ..Clip::default()
    };
    let prefabs = vec![nova, bee.clone(), bullet(0.2, "")];
    let mut rig = Rig::with_content(Vec::new(), prefabs, |mut content| {
        let state = (
            (prefab_key(BEE), "instant_spin".to_owned()),
            KeyTimes { clips: vec![spin] },
        );
        content.keys = [state].into_iter().collect();
        content
    });
    let (_, _) = (rig.join(1), rig.join(2));
    let seed = MobSeed {
        prefab: Some(Arc::new(bee)),
        ..standing_mob()
    };
    let mob = rig.mob_at(seed, 10.5, 0.5);
    let (feet, yaw) = {
        let view = rig.view();
        (
            view.sim.at(mob, rig.t0).unwrap(),
            view.sim.yaw(mob).unwrap(),
        )
    };
    let mut told = rig.outside(0, |instance, now| {
        let prefabs = Arc::clone(&instance.sim.content);
        let mind = instance.sim.ents.brain.get_mut(&mob).unwrap();
        mind.begin_use(1, now, &prefabs.prefabs);
        Vec::new()
    });
    let mut stingers = Vec::new();
    for ms in (40..=2_000).step_by(40) {
        let events = rig.tick(ms);
        for event in to(&events, 1) {
            if let WorldEvent::BulletFired {
                owner,
                prefab,
                origin,
                velocity,
                ..
            } = event
                && *owner == mob
                && *prefab == prefab_key(BULLET)
            {
                stingers.push((ms, *origin, *velocity));
            }
        }
        told.extend(events);
    }
    assert_eq!(stingers.len(), 5, "{told:?}");
    for (k, (ms, origin, velocity)) in stingers.iter().enumerate() {
        // At the first tick past its `interruptible`.
        assert_eq!(*ms, 960);
        let angle = yaw + k as f32 * std::f32::consts::TAU / 5.0;
        let out = [angle.sin(), 0.0, angle.cos()];
        let want = [feet[0] + out[0], feet[1] + 0.5, feet[2] + out[2]];
        assert!(
            (0..3).all(|i| (origin[i] - want[i]).abs() < 1e-3),
            "{origin:?} {want:?}"
        );
        assert!(
            (0..3).all(|i| (velocity[i] - 10.0 * out[i]).abs() < 1e-3),
            "{velocity:?}"
        );
    }
    assert!(!rig.view().sim.ents.brain[&mob].uses.busy());
}

/// The Tomb Raiser's tier 1 passive, its power rank asked of no one, raises its pets at its kills
/// by its chooser's weights, 11, 3, 3, 3 and 1 of 21 (the chance, the 30 s cooldown and the pick
/// all on the instance's dice): over 1,500 kills 9 s apart, pet1 is about half of them and every
/// pet comes.
#[test]
fn the_installs_tomb_raiser_raises_its_pets_by_its_choosers_weights() {
    let Some(real) = installed() else { return };
    let tier = "abilities/subclass/tomb_raiser/tomb_raiser_effect_tier1";
    let prefabs: Vec<Prefab> = real
        .prefabs
        .iter()
        .map(|prefab| {
            let mut prefab = prefab.clone();
            if prefab.path == tier {
                prefab.requirements = None;
            }
            prefab
        })
        .collect();
    let real = real.with_prefabs(Prefabs::from_prefabs(prefabs));
    let mut rig = Rig::with_content(Vec::new(), Vec::new(), |_| real);
    // Her cooldowns run one second a second.
    let alice = rig.join_seeded(1, |mut seed: PlayerSeed| {
        seed.base_stats[crate::stats::COOLDOWN_SPEED] = 100.0;
        most(1e9)(seed)
    });
    let now = rig.at(0);
    let worn = (rig.instance().sim).apply((alice, alice, None), tier, Via::Applier, now);
    assert!(matches!(worn.outcome(), Some(Outcome::Added(_))));
    let mut blow = libretrv_content::tables::DamageInfo::DEFAULT;
    blow.flat = 1_000_000;
    let mut raised: BTreeMap<String, u32> = BTreeMap::new();
    for kill in 0..1_500 {
        let ms = 1_000 + kill * 9_000;
        rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 1.0), 1);
        let struck = rig.registry.strike(
            SessionId(1),
            Strike::Ability,
            Some(&blow),
            rig.at(ms),
            &|_| true,
        );
        assert!(struck.unwrap().hits == 1);
        for tick in 1..=10 {
            for event in to(&rig.tick(ms + 40 * tick), 1) {
                if let WorldEvent::MinionSpawned(view) = event {
                    *raised.entry(view.prefab.clone()).or_default() += 1;
                }
            }
        }
    }
    let pet = |n: u32| {
        raised
            .get(&format!("npc/summon/tomb_raiser_subclass_pet{n}"))
            .copied()
    };
    let all: u32 = raised.values().sum();
    let first = f64::from(pet(1).unwrap_or(0)) / f64::from(all);
    assert!(
        raised.len() == 5 && (1..=5).all(|n| pet(n).is_some()),
        "{raised:?}"
    );
    assert!((0.45..0.62).contains(&first) && all > 150, "{raised:?}");
}

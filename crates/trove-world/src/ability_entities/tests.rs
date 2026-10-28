//! The ability entities and the finder on made-up prefabs built through trove-content's structs
//! (module docs), in a hub of the registry with made-up players and mobs. The hub's ground, stone
//! without a plaza, tops out at y 32, its spawn at (0.5, 32, 0.5), and the mobs of a spawn stand
//! at (3.5, 32, 0.5), (3.5, 32, 2.5), (3.5, 32, −1.5), (5.5, 32, 1.5) and (5.5, 32, −0.5) beside
//! the player at the spawn; a newborn mob does nothing for its first 250 ms
//! (tuning.yaml's `ai.wake_ms`), within which the tests that need mobs run, but for those that need
//! it awake or gone.

use crate::data::Data;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use trove_content::tables::{
    AbilityUse, AbilityUses, AtSpawn, BlockPalette, ClassGear, ClassInfo, DamageInfo,
    DamageOverTime, DamageParameters, Effect as Component, EffectBase, EffectDetail, EffectPrefab,
    Effects, Explosion, Finder, InlineEffect, MeleeShape, PaletteEntry, Projectile, SELF_CAST_USE,
    SelfCast, Shield, Shooter, SpawnPrefabs, Spawner, StatEffect, UseKind, prefab_key,
};
use trove_store::{Actor, Store, WorldId};

use super::finder::{self, CHUNK, FRIENDLY, HOSTILE, HURTABLE, NONE, RANDOM, SET_ALL};
use super::*;
use crate::abilities::{AbilityInput, Prediction};
use crate::combat::{DOUBLE_HIT_CHANCE, Dice, PHYSICAL_DAMAGE, SPELL_DAMAGE};
use crate::effects::{EffectMap, Outcome, PLAYER_TEAM, Refusal};
use crate::mobs::{MobSeed, TICK};
use crate::progress::Progress;
use crate::registry::Registry;
use crate::{
    Block, BlockCatalog, BlockId, BlockPos, ClassCatalog, EntityIds, FlatWorlds, PlayerSeed,
    Position, RegistryOptions, Rotation,
};

// ----- made-up prefabs -----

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

/// The tag of [`IMPACT`]'s prefab in the birth-effects test, which [`SHUNNED`] is immune to.
const IMPACT_TAG: &str = "test_impact_tag";

/// The top of the hub's ground: a player and a mob stand at this y.
const GROUND: f32 = 32.0;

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
            keep_shooting: true,
            field_17: false,
            field_18: false,
            cooldown: 0.0,
            bone: String::new(),
            field_28: 1,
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
) -> EffectPrefab {
    EffectPrefab {
        path: prefab_key(path),
        components: vec![0x2E, 0xAE],
        projectile: Some(Projectile {
            life: 9.0,
            hit,
            impact_vfx: String::new(),
            impact_sound: String::new(),
            mask,
            shape,
            field_19: -1,
        }),
        gravity: Some(gravity),
        ..EffectPrefab::default()
    }
}

/// [`BULLET`]: a straight projectile with a hit sphere of `radius`, 100 damage, its effect
/// `on_hit`.
fn bullet(radius: f32, on_hit: &str) -> EffectPrefab {
    projectile(
        BULLET,
        0x40F,
        Some(MeleeShape::Sphere { radius }),
        hit(100, on_hit),
        0.0,
    )
}

/// [`ICICLE`]: a projectile of no shape and no damage that falls at 24 blocks/s² and spawns
/// [`IMPACT`] with two of its caster's stats where it lands.
fn icicle() -> EffectPrefab {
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
    icicle.spawner = Some(Spawner {
        prefab: prefab_key(IMPACT),
        spawn_type: 0,
        rank: 0,
        stats: vec![1, 7],
        field_9: Vec::new(),
    });
    icicle
}

/// [`IMPACT`]: it goes after `lifetime` seconds and applies `at_spawn` at its birth.
fn impact(lifetime: f64, at_spawn: Option<AtSpawn>) -> EffectPrefab {
    EffectPrefab {
        path: prefab_key(IMPACT),
        components: vec![0x2E, 0x142, 0x140],
        lifetime: Some(lifetime),
        at_spawn,
        ..EffectPrefab::default()
    }
}

/// An explosion of a sphere of `radius`, 50 damage, at most `most` targets.
fn blast(path: &str, radius: f32, most: i64) -> EffectPrefab {
    blast_with(path, radius, most, "")
}

/// [`blast`] with the hit's effect `on_hit` (none for "").
fn blast_with(path: &str, radius: f32, most: i64, on_hit: &str) -> EffectPrefab {
    EffectPrefab {
        path: prefab_key(path),
        components: vec![0x2E, 0xB2],
        explosion: Some(Explosion {
            hit: hit(50, on_hit),
            shape: Some(MeleeShape::Sphere { radius }),
            max_targets: most,
        }),
        ..EffectPrefab::default()
    }
}

/// [`WARD`]: an entity that neither flies nor explodes and has no timed removal.
fn ward() -> EffectPrefab {
    EffectPrefab {
        path: prefab_key(WARD),
        components: vec![0x2E],
        ..EffectPrefab::default()
    }
}

/// An effect of `duration` seconds and `immunity` tags of the kind `component`.
fn effect(
    path: &str,
    component: u64,
    duration: f32,
    immunity: &[&str],
    detail: EffectDetail,
) -> EffectPrefab {
    EffectPrefab {
        path: prefab_key(path),
        components: vec![component],
        effect: Some(Component {
            component,
            base: EffectBase {
                world_check: true,
                duration,
                player_factor: 1.0,
                unique: false,
                immunity: immunity.iter().map(|tag| (*tag).to_owned()).collect(),
                factor: 1.0,
            },
            detail,
        }),
        ..EffectPrefab::default()
    }
}

/// A bare effect (0x1D2) of `duration`.
fn bare(path: &str, duration: f32) -> EffectPrefab {
    effect(path, 0x1D2, duration, &[], EffectDetail::Bare)
}

/// A spawn-prefabs effect (0x11A) that spawns `spawns` at its holder, owner, team and stats
/// handed on, refused on a holder with one of `immunity`.
fn spawner(path: &str, spawns: &str, immunity: &[&str]) -> EffectPrefab {
    effect(
        path,
        0x11A,
        f32::MIN,
        immunity,
        EffectDetail::Spawn(SpawnPrefabs {
            spawn_type: 0,
            rank: 0,
            place: "Basic".to_owned(),
            prefabs: vec![prefab_key(spawns)],
            stats: vec![1],
            field_14: Vec::new(),
            field_18: Vec::new(),
            flags: [true, true, true, false, false, false],
        }),
    )
}

/// A finder within a sphere of `radius`, filtered by `filter` (a set's classes, or one plain
/// class), sorted by `sort`, keeping `count`.
fn finder_of(count: i64, radius: f32, filter: &[&str], sort: &str) -> Finder {
    let set = filter.len() > 1;
    Finder {
        count,
        source: CHUNK.to_owned(),
        shape: Some(MeleeShape::Sphere { radius }),
        filter: if set {
            SET_ALL.to_owned()
        } else {
            filter.first().copied().unwrap_or_default().to_owned()
        },
        filter_set: if set {
            filter.iter().map(|class| (*class).to_owned()).collect()
        } else {
            Vec::new()
        },
        sort: sort.to_owned(),
    }
}

// ----- the rig -----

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
    fn new(uses: Vec<AbilityUse>, prefabs: Vec<EffectPrefab>) -> Self {
        Self::preferring(uses, prefabs, None)
    }

    /// [`Rig::new`] with its one class's gear table preferring the damage type `preferred` (f18;
    /// none for no table at all).
    fn preferring(
        uses: Vec<AbilityUse>,
        prefabs: Vec<EffectPrefab>,
        preferred: Option<i64>,
    ) -> Self {
        let mut store = Store::open_in_memory().unwrap();
        // The integration tests' palette: stone (index 3) is what bodies collide with.
        let paths = [
            "placeable/block/color/blue_01",
            "placeable/block/color/red_01",
            "placeable/block/glass/black_01",
            "placeable/block/textured/stone_01",
        ];
        let palette = BlockPalette {
            entries: (0u32..)
                .zip(paths)
                .map(|(index, path)| PaletteEntry {
                    index,
                    path: path.to_owned(),
                    block_type: None,
                    flags: None,
                    value: None,
                    raw: [Some(u64::from(index) * 2), Some(0), Some(u64::from(index))],
                })
                .collect(),
        };
        let blocks = BlockCatalog::from_palette(&palette).unwrap();
        let knight = ClassInfo {
            id: "knight".into(),
            display_key: None,
            display_name: None,
            is_variant: false,
        };
        let effects = Effects::from_prefabs(prefabs);
        let gear = preferred.map(|preferred| {
            (
                "knight".to_owned(),
                ClassGear {
                    preferred_damage_type: Some(preferred),
                    ..ClassGear::default()
                },
            )
        });
        let content = Arc::new(
            WorldContent::new(blocks, ClassCatalog::from_classes(&[knight]).unwrap())
                .with_abilities(AbilityUses::from_uses(uses).with_readiness(&effects))
                .with_effects(effects)
                .with_class_gear(gear.into_iter().collect::<BTreeMap<_, _>>()),
        );
        let mut factory = FlatWorlds::new(&content.blocks).unwrap();
        factory.hub.terrain.centre = [0, 0];
        factory.hub.terrain.surface_y = crate::provisional::FLAT_SURFACE_Y;
        // Stone to the top everywhere, no plaza block that bodies fall through, and walls may
        // stand anywhere.
        factory.hub.terrain.plaza_radius = None;
        factory.hub.initial_protection = Vec::new();
        let mut registry = Registry::new(
            content,
            Box::new(factory),
            RegistryOptions::default(),
            EntityIds::new(1),
        );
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
        let admin = Actor::Admin { uid: 1000, pid: 1 };
        let account = self
            .store
            .accounts()
            .allow(admin, &format!("test-glyph-{session:04}"), Some("Tester"))
            .unwrap()
            .id;
        let mut seed = PlayerSeed::new(account);
        seed.base_stats[PROJECTILE_SPEED] = 1.0;
        self.registry
            .join_hub(&mut self.store, SessionId(session), change(seed))
            .unwrap();
        self.registry.player(SessionId(session)).unwrap().entity
    }

    /// The world's PvP switch on.
    fn pvp(&mut self) {
        let admin = Actor::Admin { uid: 1000, pid: 1 };
        let world = self.world;
        self.registry
            .set_pvp(&mut self.store, admin, world, true, None)
            .unwrap();
    }

    /// The player of `session` moves to stand at `x`, `z`.
    fn place(&mut self, session: u64, x: f32, z: f32) {
        self.registry
            .move_player(
                SessionId(session),
                Position::new(x, GROUND, z),
                Rotation::default(),
            )
            .unwrap();
    }

    /// `count` mobs of `seed` beside `session`'s player, born at the rig's start.
    fn mobs(&mut self, session: u64, seed: MobSeed, count: usize) -> Vec<EntityId> {
        self.registry
            .spawn_mobs(SessionId(session), seed, count, self.t0)
            .unwrap()
            .mobs
            .iter()
            .map(|mob| mob.entity)
            .collect()
    }

    fn mob(&mut self, session: u64) -> EntityId {
        self.mobs(session, MobSeed::new("testmob", Data::builtin(), 1000.0), 1)[0]
    }

    /// A stone block in each of `cells`.
    fn wall(&mut self, cells: &[[i32; 3]]) {
        for &[x, y, z] in cells {
            self.registry
                .edit_block(
                    SessionId(1),
                    BlockPos::new(x, y, z),
                    Block::Palette(BlockId(3)),
                )
                .unwrap();
        }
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

    fn entities(&self) -> &AbilityEntities {
        self.view().ability_entities()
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
        self.outside(ms, |instance, now| instance.spawn_entity(spawn, now))
    }

    /// The entities `finder` picks about `caster` at `ms`.
    fn find(&mut self, caster: EntityId, finder: &Finder, ms: u64) -> Vec<EntityId> {
        self.outside(ms, |instance, now| {
            finder::find(instance, caster, finder, now)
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
        path: prefab_key(path),
        draw,
        origin,
        direction,
        arrived,
    }
}

/// The events of `events` to `session`.
fn to(events: &[Outgoing], session: u64) -> Vec<&WorldEvent> {
    events
        .iter()
        .filter(|out| out.to == SessionId(session))
        .map(|out| &out.event)
        .collect()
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
    to(events, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::MobHit { mob, .. } => Some(*mob),
            _ => None,
        })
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

// ----- bullets -----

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
    // The open bullet's sphere (0.25) meets the mob's body (0.5) at x 2.75, 0.075 s on: in the
    // step from 2/30 s, which begins before the tick after the one at 40 ms, so that one sweeps
    // it. The walled bullet is gone at it, where it stopped, its mob behind the wall unhit.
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
    assert!(near(at[0], 2.0) && near(at[2], 2.5), "{at:?}");
    // The hit bullet is gone a tick after its hit, where it stopped.
    let second = rig.tick(80);
    let [(entity, at)] = gone(&second)[..] else {
        panic!("{second:?}");
    };
    assert_eq!(entity, open);
    assert!(near(at[0], 2.75), "{at:?}");
    assert!(mobs_hit(&second).is_empty());
    assert!(rig.entities().is_empty());
}

#[test]
fn a_fast_bullet_stops_at_a_wall_and_spares_the_mob_behind_it_in_the_same_step() {
    let mut rig = Rig::new(vec![shooter(170.0, 1.0)], vec![bullet(0.25, "")]);
    let alice = rig.join(1);
    rig.mob(1);
    rig.wall(&[[2, 33, 0]]);
    // At 170 blocks/s a step is 5.7 blocks: the wall's face at x 2 and the mob's body, met from
    // x 2.75, lie in its first step, which its birth sweeps.
    let shot = rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0);
    let bullet = fired(&shot);
    let next = rig.tick(40);
    assert!(mobs_hit(&next).is_empty());
    let [(entity, at)] = gone(&next)[..] else {
        panic!("{next:?}");
    };
    assert_eq!(entity, bullet);
    assert!(
        near(at[0], 2.0) && near(at[1], 33.2) && near(at[2], 0.5),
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
    // At 60 blocks/s it meets the mob's body at x 2.75 0.0375 s on, in its second step, which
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
    assert!(rig.entities().is_empty());
}

#[test]
fn a_player_fires_one_bullet_per_tenth_of_a_second_at_most() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let (alice, bob) = (rig.join(1), rig.join(2));
    let from = [0.5, 33.2, 0.5];
    fired(&rig.fire(alice, from, [0.0, 0.0, 1.0], 1, 0));
    assert!(rig.fire(alice, from, [0.0, 0.0, 1.0], 2, 50).is_empty());
    assert_eq!(rig.entities().len(), 1);
    // Another player's cap is its own; the first's ends 0.1 s after its bullet.
    fired(&rig.fire(bob, from, [0.0, 0.0, 1.0], 3, 50));
    fired(&rig.fire(alice, from, [0.0, 0.0, 1.0], 4, 100));
    assert_eq!(rig.entities().len(), 3);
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

#[test]
fn in_a_pvp_world_a_bullet_hits_another_player_and_passes_its_owner() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let (alice, bob) = (rig.join(1), rig.join(2));
    rig.pvp();
    rig.place(2, 3.5, 0.5);
    // It leaves inside its owner's body, which it passes.
    fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
    let hit = rig.tick(40);
    assert!(matches!(
        to(&hit, 1)[..],
        [WorldEvent::PlayerHurt { victim, attacker, kind: HitKind::Shot, amount, .. }, ..]
            if *victim == bob && *attacker == alice && *amount == 100.0
    ));
}

#[test]
fn a_bullets_kill_near_the_next_level_takes_the_class_up() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, "")]);
    let class = rig.registry.content().classes.iter().next().unwrap().id;
    // Alice's class is 2 short of level 4 (120 takes level 3 to 4), and the mob dies of a hit.
    let alice = rig.join_seeded(1, |seed| {
        seed.with_progress([(class, Progress::at(3, 118))].into_iter().collect())
    });
    rig.registry
        .switch_class(&mut rig.store, SessionId(1), class)
        .unwrap();
    let before = rig.registry.power_rank(SessionId(1)).unwrap();
    rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 50.0), 1);
    fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
    let kill = rig.tick(40);
    let told = to(&kill, 1);
    let gained = told
        .iter()
        .position(|event| {
            **event
                == WorldEvent::ExperienceGained {
                    player: alice,
                    class,
                    amount: Data::builtin().tuning().xp.kill,
                    progress: Progress::at(4, Data::builtin().tuning().xp.kill - 2),
                    levels: 1,
                }
        })
        .expect("no level up");
    // Its class records restatted after it, its power rank with them.
    assert!(told[gained..].iter().any(|event| matches!(
        event,
        WorldEvent::StatsChanged { player, .. } if *player == alice
    )));
    let after = rig.registry.power_rank(SessionId(1)).unwrap();
    assert!(after > before, "{before} then {after}");
    assert_eq!(
        told.last(),
        Some(&&WorldEvent::PowerRankChanged {
            player: alice,
            power_rank: after
        })
    );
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
    assert!(rig.entities().is_empty());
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

// ----- falling projectiles -----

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
    #[allow(clippy::cast_precision_loss)]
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
    assert!(near(at[1], GROUND));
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
    // Straight down through the mob's column at (3.5, 0.5), from 5 blocks above its feet at 30
    // blocks/s: the ground at 1/6 s.
    let drop = |mask: Option<i64>| EntitySpawn {
        velocity: [0.0, -30.0, 0.0],
        mask,
        ..EntitySpawn::new(SHARD, [3.5, GROUND + 5.0, 0.5], alice)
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
    assert!(near(at[1], GROUND) && near(at[0], 3.5), "{at:?}");
    // Its own mask meets the mob on the same way.
    assert_eq!(mobs_hit(&rig.spawn(drop(None), 200)), [mob]);
}

// ----- explosions -----

/// Whether `events` tell session 1 of a player hurt.
fn players_hurt(events: &[Outgoing]) -> Vec<EntityId> {
    to(events, 1)
        .into_iter()
        .filter_map(|event| match event {
            WorldEvent::PlayerHurt { victim, .. } => Some(*victim),
            _ => None,
        })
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
    assert!(rig.entities().is_empty());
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

#[test]
fn in_a_pvp_world_an_explosion_hurts_the_other_player_in_range_and_not_its_caster() {
    let mut rig = Rig::new(vec![], vec![blast(BLAST, 3.2, 100)]);
    let (alice, bob) = (rig.join(1), rig.join(2));
    rig.pvp();
    rig.place(2, 2.5, 0.5);
    // Both stand 1 block from it.
    rig.spawn(EntitySpawn::new(BLAST, [1.5, GROUND, 0.5], alice), 0);
    assert_eq!(players_hurt(&rig.tick(40)), [bob]);
}

// ----- spawns and birth effects -----

#[test]
fn an_entitys_birth_effects_are_held_while_it_lives_and_dropped_silently_at_its_removal() {
    let at_spawn = AtSpawn {
        inline: vec![
            InlineEffect {
                class: "spawneffectseffect".to_owned(),
                effects: vec![prefab_key(MARK)],
            },
            InlineEffect {
                class: "testunknownclass".to_owned(),
                effects: vec![prefab_key(OTHER)],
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
    assert!(!rig.view().effects().is_holder(id));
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
    let pinata = rig.mobs(
        1,
        MobSeed::new("testpinata", Data::builtin(), 1000.0).with_tags(["pinata_abuse_prevention"]),
        1,
    )[0];
    let now = rig.at(0);
    let refused = crate::effects::apply(
        rig.instance(),
        pinata,
        alice,
        None,
        BLAST_SPAWNER,
        Via::Hit,
        now,
    );
    assert_eq!(
        refused.outcome(),
        Some(&Outcome::Refused(Refusal::Immune(
            "pinata_abuse_prevention".into()
        )))
    );
    assert!(refused.spawns.is_empty());
    assert!(rig.entities().is_empty());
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
    let asked = crate::effects::apply(
        rig.instance(),
        mob,
        alice,
        None,
        BLAST_SPAWNER,
        Via::Hit,
        now,
    );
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
    // The mob dies of a bullet at the tick at 40 ms and goes 80 ms later.
    fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
    let mut removed = None;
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
    }
    assert!(removed.is_some(), "the mob stayed");
    // What runs out its time stays until then; what a player cast stays with the player.
    assert!(rig.entities().get(timed).is_some() && rig.entities().get(players).is_some());
    assert!(rig.entities().get(mobs).is_none());
}

// ----- the finder -----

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

#[test]
fn in_a_pvp_world_a_finder_about_an_ability_entity_never_takes_its_caster() {
    let mut rig = Rig::new(vec![], vec![impact(1.0, None)]);
    let (alice, bob) = (rig.join(1), rig.join(2));
    rig.pvp();
    rig.place(2, 2.5, 0.5);
    let birth = rig.spawn(EntitySpawn::new(IMPACT, [1.5, GROUND, 0.5], alice), 0);
    let entity = born(&birth)[0].entity;
    let hostile = finder_of(-1, 6.0, &[HOSTILE, HURTABLE], NONE);
    assert_eq!(rig.find(entity, &hostile, 0), [bob]);
    let friendly = finder_of(-1, 6.0, &[FRIENDLY], NONE);
    assert!(rig.find(entity, &friendly, 0).is_empty());
}

// ----- the interactions' hand-off and the target's side (instance/hits.rs) -----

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
fn shield() -> EffectPrefab {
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
fn burn(interval: f64, tick: DamageParameters) -> EffectPrefab {
    effect(
        BURN,
        0x138,
        1.0,
        &[],
        EffectDetail::Damage(Box::new(DamageOverTime {
            start: hit(0, ""),
            end: hit(0, ""),
            tick,
            interval,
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
    let begin = AbilityInput::Begin {
        item: 77,
        counter: 1,
        path: SHOOTER.into(),
    };
    assert!(rig.input(1, 0, begin).is_empty(), "no other player");
    let shot = AbilityInput::Shot {
        counter: 1,
        origin: [0.5, 33.2, 0.5],
        direction: [1.0, 0.0, 0.0],
    };
    let fire = rig.input(1, 10, shot);
    // The shot the interaction let through is handed off at once: the bullet, with the draw its
    // Shot took, and nothing kept for a later step.
    let draw = Prediction::new(alice.0).next_u64();
    let bullet = fired(&fire);
    assert!(matches!(
        to(&fire, 1)[..],
        [WorldEvent::BulletFired { owner, draw: d, .. }] if *owner == alice && *d == draw
    ));
    assert!(rig.instance().use_outcomes().as_slice().is_empty());
    assert_eq!(rig.entities().get(bullet).and_then(|e| e.draw), Some(draw));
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
        assert!(
            matches!(
                told_of(&hit, 1, |event| matches!(event, WorldEvent::MobHit { .. }))[..],
                [WorldEvent::MobHit { mob: m, amount, .. }]
                    if *m == mob && *amount == f64::from(taken)
            ),
            "{preferred}: {hit:?}"
        );
    }
}

#[test]
fn in_a_pvp_world_a_shield_on_the_player_takes_a_bullet_and_only_its_shooter_is_told() {
    let mut rig = Rig::new(vec![shooter(30.0, 1.0)], vec![bullet(0.25, ""), shield()]);
    let (alice, bob) = (rig.join(1), rig.join(2));
    rig.pvp();
    rig.place(2, 3.5, 0.5);
    rig.outside(0, |instance, now| {
        instance.apply_effect((bob, bob, None), SHIELD, Via::Applier, now)
    });
    fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
    let hit = rig.tick(40);
    let hurt = |event: &WorldEvent| matches!(event, WorldEvent::PlayerHurt { .. });
    assert!(told_of(&hit, 1, hurt).is_empty() && told_of(&hit, 2, hurt).is_empty());
    let nothing = |event: &WorldEvent| matches!(event, WorldEvent::NothingDealt { .. });
    assert_eq!(
        told_of(&hit, 1, nothing),
        [&WorldEvent::NothingDealt {
            attacker: alice,
            target: bob
        }]
    );
    assert!(told_of(&hit, 2, nothing).is_empty());
    // Used up, the shield goes with its removal.
    for session in [1, 2] {
        assert!(
            to(&hit, session).iter().any(
                |event| matches!(event, WorldEvent::EffectRemoved { holder, .. } if *holder == bob)
            ),
            "{session}"
        );
    }
    assert!(rig.view().effects().on(bob).next().is_none());
}

/// An explosion of a sphere of 3.2 with the hit `hit`, all targets.
fn explosion(path: &str, hit: DamageParameters) -> EffectPrefab {
    EffectPrefab {
        path: prefab_key(path),
        components: vec![0x2E, 0xB2],
        explosion: Some(Explosion {
            hit,
            shape: Some(MeleeShape::Sphere { radius: 3.2 }),
            max_targets: 100,
        }),
        ..EffectPrefab::default()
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
    assert_eq!(rig.entities().len(), 1);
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
        fired(&rig.fire(alice, [0.5, 33.2, 0.5], [1.0, 0.0, 0.0], 1, 0));
        let hit = rig.tick(40);
        let told = to(&hit, 1);
        assert!(
            told.iter().any(|event| matches!(
                event,
                WorldEvent::PlayerHurt { victim, kind: HitKind::Shot, killed, .. }
                    if *victim == bob && *killed == deaths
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

// ----- the merge's review -----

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
            field_11: false,
            weapon_check: false,
            field_16: false,
            field_17: false,
            field_19: f64::MIN,
            field_20: false,
            charges: 1,
        }),
        ..AbilityUse::default()
    }
}

/// `session`'s begin of [`BURST`] at `ms`, through the registry.
fn burst(rig: &mut Rig, session: u64, ms: u64) -> Vec<Outgoing> {
    let begin = AbilityInput::Begin {
        item: BURST_ITEM,
        counter: 1,
        path: BURST.into(),
    };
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
        hit: DamageInfo {
            flat: 50,
            ..DamageInfo::DEFAULT
        },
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
    let target = |rig: &Rig| {
        let view = rig.view().entity_view();
        let found = view.mobs.iter().find(|found| found.view.entity == mob);
        found.and_then(|found| found.brain.target())
    };
    assert_eq!(target(&rig), None);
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
    assert_eq!(target(&rig), None);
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
        let view = rig.view().entity_view();
        let found = view.mobs.iter().find(|found| found.view.entity == mob);
        assert_eq!(found.and_then(|found| found.brain.target()), None, "{by}");
    }
}

#[test]
fn a_bullets_kill_at_its_birth_through_the_registry_restats_its_shooter_after_the_inputs_events() {
    let mut rig = Rig::new(vec![shooter(60.0, 1.0)], vec![bullet(0.25, "")]);
    let class = rig.registry.content().classes.iter().next().unwrap().id;
    // Alice's class is 2 short of level 4, and the mob dies of a hit.
    let alice = rig.join_seeded(1, |seed| {
        seed.with_progress([(class, Progress::at(3, 118))].into_iter().collect())
    });
    rig.registry
        .switch_class(&mut rig.store, SessionId(1), class)
        .unwrap();
    rig.mobs(1, MobSeed::new("testmob", Data::builtin(), 50.0), 1);
    let begin = AbilityInput::Begin {
        item: 77,
        counter: 1,
        path: SHOOTER.into(),
    };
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
                amount: Data::builtin().tuning().xp.kill,
                progress: Progress::at(4, Data::builtin().tuning().xp.kill - 2),
                levels: 1,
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
    assert!(
        matches!(
            told_of(&hit, 1, |event| matches!(event, WorldEvent::MobHit { .. }))[..],
            [WorldEvent::MobHit { mob: m, amount, .. }] if *m == mob && *amount == f64::from(SPELL)
        ),
        "{hit:?}"
    );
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
    assert!(rig.entities().is_empty());
}

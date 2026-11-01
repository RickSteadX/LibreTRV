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
    AbilityUse, AbilityUses, Applies, ApplyEffects, AreaCap, AtSpawn, Behaviour, BlockPalette,
    BodyCapsule, ClassGear, ClassInfo, Clip, Condition, DamageInfo, DamageOverTime,
    DamageParameters, Effect as Component, EffectBase, EffectDetail, Explosion, FINDER_COMPONENT,
    Finder, GRAPH_MODE, GrowthScale, HealingParameters, InlineEffect, KeyTimes, LAUNCHER_USE,
    Launcher, MeleeShape, PaletteEntry, Periodic, PlayAnimation, Prefab, Prefabs, Projectile,
    Pulse, RigidBody, SELF_CAST_USE, SLOT_SWAP_COMPONENT, SUMMON_USE, SWAP_COMPONENT, SelfCast,
    Sequence, Shield, Shooter, ShotEvent, ShotTimes, SpawnPrefabs, Spawner, StatEffect, Summon,
    Swap, THROWER_USE, TextKey, ThrowPoint, Thrower, Trigger, UseKind, prefab_key,
};
use trove_store::{Actor, Store, WorldId};

use super::finder::{self, CHUNK, FRIENDLY, HOSTILE, HURTABLE, NONE, RANDOM, SET_ALL};
use super::*;
use crate::abilities::{AbilityInput, Aim, Prediction};
use crate::combat::{DOUBLE_HIT_CHANCE, Dice, HitKind, PHYSICAL_DAMAGE, SPELL_DAMAGE, Strike};
use crate::content::WorldContent;
use crate::effects::{EffectMap, Outcome, PLAYER_TEAM, Refusal};
use crate::mobs::{MobSeed, TICK};
use crate::progress::Progress;
use crate::registry::Registry;
use crate::stats::{ENERGY_REGEN, MAX_ENERGY, Source, StatChange};
use crate::wear::BlockTool;
use crate::{
    Block, BlockCatalog, BlockId, BlockPos, ClassCatalog, EntityIds, FlatWorlds, Instance,
    PlayerSeed, Position, RegistryOptions, Rotation,
};
use contact::REST_OFFSET;
use sweep::{Body, Capsule};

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
            pierces_bodies: false,
            pierces_terrain: false,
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
) -> Prefab {
    Prefab {
        path: prefab_key(path),
        components: vec![0x2E, 0xAE],
        projectile: Some(Projectile {
            life: 9.0,
            hit,
            mask,
            shape,
            ..Projectile::default()
        }),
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
    icicle.spawner = Some(Spawner {
        prefab: prefab_key(IMPACT),
        spawn_type: 0,
        rank: 0,
        stats: vec![1, 7],
        field_9: Vec::new(),
    });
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
        explosion: Some(Explosion {
            hit: hit(50, on_hit),
            shape: Some(MeleeShape::Sphere { radius }),
            offset: [0.0; 3],
            max_targets: most,
        }),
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
    Prefab {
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
        ..Prefab::default()
    }
}

/// A bare effect (0x1D2) of `duration`.
fn bare(path: &str, duration: f32) -> Prefab {
    effect(path, 0x1D2, duration, &[], EffectDetail::Bare)
}

/// A spawn-prefabs effect (0x11A) that spawns `spawns` at its holder, owner, team and stats
/// handed on, refused on a holder with one of `immunity`.
fn spawner(path: &str, spawns: &str, immunity: &[&str]) -> Prefab {
    effect(
        path,
        0x11A,
        f32::MIN,
        immunity,
        EffectDetail::Spawn(SpawnPrefabs {
            spawn_type: 0,
            rank: 0,
            place: "Basic".to_owned(),
            random: None,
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
        // A grass tuft (kind 8) beside them, a plant bullets pass.
        let mut palette = palette;
        palette.entries.push(PaletteEntry {
            index: 4,
            path: "placeable/block/test/plant_01".to_owned(),
            block_type: None,
            flags: None,
            value: None,
            raw: [Some(16), Some(0), Some(0)],
        });
        let blocks = BlockCatalog::from_palette(&palette).unwrap();
        let knight = ClassInfo {
            id: "knight".into(),
            display_key: None,
            display_name: None,
            is_variant: false,
        };
        let effects = Prefabs::from_prefabs(prefabs);
        let content = Arc::new(change(
            WorldContent::new(blocks, ClassCatalog::from_classes(&[knight]).unwrap())
                .with_abilities(AbilityUses::from_uses(uses).with_readiness(&effects))
                .with_prefabs(effects),
        ));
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
                [0.0; 3],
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

// ----- a summon's release (Ice Crash) -----

const CRASH: &str = "abilities/test/crash";

/// [`CRASH`]: a summon of one [`ICICLE`] at the client's target (f17) within 5 blocks and 4.5
/// above it, of its caster's scale (f19), released at its end and costing nothing; its spawner
/// lists two stats.
fn crash() -> AbilityUse {
    AbilityUse {
        path: prefab_key(CRASH),
        components: vec![SUMMON_USE, 0x146],
        kind: UseKind::Summon(Summon {
            count: 1,
            range: 5.0,
            width: 0.0,
            cost: 0.0,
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
    falling.spawner = Some(Spawner {
        prefab: prefab_key(BLAST),
        ..Spawner::default()
    });
    let chill = blast_with(BLAST, 3.2, 100, CHILL);
    Rig::new(vec![crash()], vec![falling, chill, bare(CHILL, 2.0)])
}

/// Player 1's Ice Crash at `ms`, aimed at `aim` unless `None`: what its end tells.
fn ice_crash(rig: &mut Rig, ms: u64, aim: Option<Aim>) -> Vec<Outgoing> {
    let path = CRASH.to_owned();
    let begin = AbilityInput::Begin {
        item: 88,
        counter: 1,
        path: path.clone(),
        hit: ShotHit::Full,
    };
    rig.input(1, ms, begin);
    if let Some(Aim { direction, target }) = aim {
        let aim = AbilityInput::Aim {
            counter: 1,
            direction,
            target,
        };
        rig.input(1, ms, aim);
    }
    rig.input(1, ms, AbilityInput::End { counter: 1, path })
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
    let gap = Body::PLAYER.capsule.gap([2.5, GROUND, 0.5], rest);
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
        end: hit(0, ""),
        tick: hit(0, ""),
        interval: 0.5,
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
    let begin = AbilityInput::Begin {
        item: 77,
        counter: 1,
        path: BIG_CHILL.into(),
        hit: ShotHit::Full,
    };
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
    // hold them, under the hostile filter or the friendly one (the owner, 2026-10-30).
    let all = finder_of(-1, 6.0, &[HOSTILE, HURTABLE], NONE);
    let candidates = rig.find(alice, &all, 0);
    assert!(!candidates.contains(&ally) && !candidates.contains(&far));
    let friendly = finder_of(-1, 6.0, &[FRIENDLY], NONE);
    assert!(!rig.find(alice, &friendly, 0).contains(&ally));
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
        hit: ShotHit::Full,
    };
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
fn explosion(path: &str, hit: DamageParameters) -> Prefab {
    Prefab {
        path: prefab_key(path),
        components: vec![0x2E, 0xB2],
        explosion: Some(Explosion {
            hit,
            shape: Some(MeleeShape::Sphere { radius: 3.2 }),
            offset: [0.0; 3],
            max_targets: 100,
        }),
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
        hit: ShotHit::Full,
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
        hit: ShotHit::Full,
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
}

// ----- bullets as the client flies them (docs/abilities-plan.md step 6b) -----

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
        capsule: Capsule::of_prefab(1.25, height),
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
    chill.components.push(SLOT_SWAP_COMPONENT);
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

// ----- throws (strike step B2) -----

const THROWER: &str = "item/test/Bomb";
const BOMB: &str = "abilities/test/bomb_projectile";
const BOMB_BLAST: &str = "abilities/test/bomb_explosion";

/// A rig of a thrower of f1 `speed` and f2 `gravity`, its class's throw points `points` (none
/// for the default): its projectile falls at 0 of its own and spawns a blast of power 500 and 300
/// a block in a sphere of 2 where it lands.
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

/// A fuse bomb lands, goes at its period and blows a capsule of cells (strike step B4).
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
        applies: applies(LIT, true),
        on_dealt: false,
        on_death: true,
        dealt_tag: String::new(),
        on_healed: false,
        health_share: 0.0,
        on_begin: -1,
        chance: 1.0,
        cooldown: 0.0,
        on_holder: true,
        unread: Vec::new(),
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
        prefabs: vec![prefab_key(CAPSULE)],
        stats: Vec::new(),
        field_14: Vec::new(),
        field_18: Vec::new(),
        flags: [true, true, true, false, false, false],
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

/// A forward capsule and its offset turn with the explosion (strike step B4).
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

/// An explosion meets its targets about its position plus its offset, turned with it (strike step
/// B4).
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
    // block's face, where from the feet + 1.0 it passed over (the owner's playtest, 2026-10-31).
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
    // The rig's throws 1 and 4 (2026-10-31), from the client's own feet: standing in the open,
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

// ----- heals (the chloromancer's step C1) -----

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
    let admin = Actor::Admin { uid: 1000, pid: 1 };
    let world = rig.world;
    rig.registry
        .set_pvp(&mut rig.store, admin, world, false, None)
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

// ----- minions (the chloromancer's step C4) -----

const SEEDLING: &str = "item/test/seedling";
const SEED: &str = "abilities/test/seed";
const SEEDLING_PLANT: &str = "abilities/test/plant";
const PLANT_TIMER: &str = "abilities/test/plant_timer";
const PLANT_SPLIT: &str = "abilities/test/plant_split";
const PLANT_HEAL: &str = "abilities/test/plant_heal";
const PLANT_GROWTH: &str = "abilities/test/plant_growth";

/// A rig whose thrower throws a seed that spawns [`SEEDLING_PLANT`] where it lands: a turret at 1 of 100,
/// drawn at 0.15 in a box of 0.5 and a capsule of radius 1 and height 1, that heals itself 20 % of
/// its most every 0.33 s through a 0x5C, grows from 1 to 3 times with its health, goes after 45 s
/// and stands at most 3 of an owner's within 10; its brain's ability shoots bullets of 100 damage
/// at 25 blocks/s for 0.7 s. Beside its thrower, [`shooter`] fires [`mending_bullet`].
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
            capsule: Some(BodyCapsule {
                radius: 1.0,
                height: 1.0,
            }),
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
        }),
        ..Prefab::default()
    };
    let more = change(&mut plant);
    let timer = EffectDetail::Periodic(Periodic {
        applies: Applies {
            effect: prefab_key(PLANT_SPLIT),
            by_holder: true,
            ..Applies::default()
        },
        period: 0.33,
        always: true,
        at_once: false,
    });
    let split = EffectDetail::Apply(ApplyEffects {
        effects: vec![prefab_key(PLANT_HEAL)],
        field_7: Vec::new(),
        held: false,
        ends_children: false,
        icon: String::new(),
    });
    let heal = EffectDetail::Heal(HealingParameters {
        health_share: 0.2,
        ..HealingParameters::default()
    });
    let growth = EffectDetail::Scale(GrowthScale {
        scale: [1.0, 3.0],
        share: [0.0, 1.0],
        factor: 1.0,
    });
    let shoot = Prefab {
        path: prefab_key(PLANT_SHOOT),
        components: vec![0xBA],
        shooter: Some(Shooter {
            speed: 25.0,
            life: 0.7,
            bullets: vec![prefab_key(PLANT_BULLET)],
            ..Shooter::default()
        }),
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
    assert_eq!(
        plant.item.map(|(_, path)| path).unwrap(),
        "abilities/test/plant_shoot"
    );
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
    use trove_content::tables::{Intercept, InterceptEntry};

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
                field_3: false,
                field_6: false,
                entries: vec![InterceptEntry {
                    into: prefab_key(BOOST),
                    intercepts: vec![prefab_key(MARK)],
                }],
                field_9: true,
                field_10: false,
            });
            let boost = EffectDetail::Heal(HealingParameters {
                health_share: 0.22,
                ..HealingParameters::default()
            });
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
    let begin = |counter| AbilityInput::Begin {
        item: ITEM,
        counter,
        path: SEEDLING.into(),
        hit: ShotHit::Full,
    };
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

// ----- the turret (the chloromancer's step C6) -----

const PLANT_SHOOT: &str = "abilities/test/plant_shoot";
const PLANT_BULLET: &str = "abilities/test/plant_bullet";
const PLANT_FULL: &str = "abilities/test/plant_full";
const PLANT_FULL_SPAWNER: &str = "abilities/test/plant_full_spawner";
const PLANT_LIFE: &str = "abilities/test/plant_life";
const FULL_TAG: &str = "test_fullheal";
const PLANT_TAG: &str = "test_plant";

/// [`plant_rig`]'s plant made a turret tagged [`PLANT_TAG`]: full, it holds [`FULL_TAG`], which
/// its shot needs, and goes 5.5 s later; it takes a foe within 12, anew every 2 s, and its action
/// time is 6 s. A use lasts 1.5 s and fires a volley at 0.6 s and at 1 s from 1 up and 2 ahead of
/// its model, bullets of 100 damage at 25 blocks/s for 0.7 s.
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
        shots: vec![volley(0.6), volley(1.0)],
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
        applies: Applies {
            effect: prefab_key(spawner),
            by_holder: true,
            ..Applies::default()
        },
        on_dealt: false,
        on_death: false,
        dealt_tag: String::new(),
        on_healed: true,
        health_share: 1.0,
        on_begin: -1,
        chance: 1.0,
        cooldown: 0.0,
        on_holder: true,
        unread: Vec::new(),
    };
    effect(path, 0x12C, -1.0, &[], EffectDetail::Trigger(trigger))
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

// ----- the lasher's spin (the chloromancer's step C7) -----

const BULB_FULL: &str = "abilities/test/bulb_full";
const BULB_FULL_SPAWNER: &str = "abilities/test/bulb_full_spawner";
const BULB_SPIN: &str = "abilities/test/bulb_spin";
const BULB_LIFE: &str = "abilities/test/bulb_life";
const BULB_AURA: &str = "abilities/test/bulb_aura";
const BULB_LASH: &str = "abilities/test/bulb_lash";
const BULB_SNARE: &str = "abilities/test/bulb_snare";

/// [`plant_rig`]'s plant made a lasher: full, it plays its `spin`, 0.3 s, then its `cycle`, 0.3 s
/// looping, whose `lash` at 0.05 s puts its 2 s aura on it, and it goes 5 s later. The aura lashes
/// every foe within 5 every 0.8 s from its start, cast by the plant's owner, for 100 and a 0.5 s
/// snare.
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
        at_holder: false,
        delay: 0.0,
    };
    let aura = Prefab {
        finder: Some(Finder {
            count: 16,
            source: "Chunk".into(),
            shape: Some(MeleeShape::Sphere { radius: 5.0 }),
            filter: "Hostile".into(),
            filter_set: Vec::new(),
            sort: "None".into(),
        }),
        ..effect(BULB_AURA, 0x108, 2.0, &[], EffectDetail::Pulse(pulse))
    };
    let none = DamageParameters {
        hit: DamageInfo::DEFAULT,
        ..hit(0, "")
    };
    let lash = EffectDetail::Damage(Box::new(DamageOverTime {
        start: hit(100, BULB_SNARE),
        end: none.clone(),
        tick: none,
        interval: 1.0,
    }));
    let snare = EffectDetail::Stats(StatEffect {
        modifiers: Vec::new(),
        holder_is_source: false,
    });
    let clip = |duration, keys: &[f32]| Clip {
        duration,
        keys: keys.iter().map(|&at| (at, "lash".to_owned())).collect(),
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

// ----- Empowered Growth and the big plants (the chloromancer's step C9) -----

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
                applies: Applies {
                    effect: prefab_key(PLANT_HEAL),
                    by_holder: true,
                    ..Applies::default()
                },
                period: 0.1,
                always: true,
                at_once: false,
            });
            let empower = EffectDetail::Apply(ApplyEffects {
                effects: vec![prefab_key(BIG_SWAP)],
                field_7: Vec::new(),
                held: true,
                ends_children: true,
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

// ----- Mini Bloom (the chloromancer's step C10) -----

const BLOOM: &str = "abilities/test/bloom";
const BLOOM_SEED: &str = "abilities/test/bloom_seed";
const FLOWER: &str = "abilities/test/flower";
const FLOWER_BLAST: &str = "abilities/test/flower_blast";

/// [`turret_garden`] with Mini Bloom's made-up chain beside, as the install's: a worn item whose
/// trigger, on each hit tagged [`BASIC_TAG`] its wearer deals, at most once a second, throws
/// [`BLOOM_SEED`] from 2 above its wearer at (0, 2.75, 1.75) turned by 0 to 360° and times 1 to
/// 1.5. The seed grows [`FLOWER`] where it lands, at 1 of 100, whose intercept makes a healing
/// bullet's mark a whole heal. Once full it bursts: [`FLOWER_BLAST`] (a sphere of 5) and one heal
/// of friends within 5, whole for one tagged [`PLANT_TAG`] and an eighth for any other, then a
/// hit of its whole health cast by no one.
fn bloom_rig() -> Rig {
    use trove_content::tables::{
        Intercept, InterceptEntry, ItemEffects, RandomVelocity, Requirements,
    };
    let path = |name: &str| prefab_key(&format!("abilities/test/{name}"));
    // The victim of a hit tagged BASIC_TAG its wearer deals gets the seeding, at most once a
    // second.
    let throws = EffectDetail::Trigger(Trigger {
        applies: Applies {
            effect: path("bloom_seeding"),
            by_holder: true,
            ..Applies::default()
        },
        on_dealt: true,
        on_death: false,
        dealt_tag: BASIC_TAG.into(),
        on_healed: false,
        health_share: 0.0,
        on_begin: -1,
        chance: 1.0,
        cooldown: 1.0,
        on_holder: false,
        unread: Vec::new(),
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
    let heal = |share| {
        EffectDetail::Heal(HealingParameters {
            health_share: share,
            ..HealingParameters::default()
        })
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
        prefabs: vec![prefab_key(BLOOM_SEED)],
        stats: Vec::new(),
        field_14: Vec::new(),
        field_18: Vec::new(),
        flags: [true, false, true, false, false, false],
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
            capsule: Some(BodyCapsule {
                radius: 0.5,
                height: 0.5,
            }),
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
        field_3: false,
        field_6: false,
        entries: vec![InterceptEntry {
            into: path("flower_boost"),
            intercepts: vec![prefab_key(MARK)],
        }],
        field_9: true,
        field_10: false,
    });
    let pulse = EffectDetail::Pulse(Pulse {
        applies: Applies {
            effect: path("flower_heals"),
            by_holder: true,
            ..Applies::default()
        },
        period: 1.0,
        at_holder: false,
        delay: 0.0,
    });
    let aura = Prefab {
        finder: Some(finder_of(16, 5.0, &[FRIENDLY], NONE)),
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
        interval: 1.0,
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
fn a_basic_hit_throws_a_seed_from_its_wearer_that_grows_a_flower_where_it_lands_and_a_plants_hit_throws_none()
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
    let mut ticks = vec![(0, rig.registry.wear(SessionId(1), worn, rig.at(0)))];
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
    // A seed at the tick after the first hit, none for the second within the cooldown nor for the
    // plant's after it, and one for the third.
    assert_eq!(hits.len(), 3, "{hits:?}");
    let times: Vec<u64> = seeds.iter().map(|(ms, _)| *ms).collect();
    assert_eq!(times, [hits[0] + 40, hits[2] + 40]);
    assert!(
        plants
            .iter()
            .any(|&ms| ms > times[0] + 1_000 && ms < hits[2]),
        "{plants:?}"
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
    let blow = DamageInfo {
        flat: 300,
        ..DamageInfo::DEFAULT
    };
    let now = rig.at(0);
    rig.registry
        .strike(SessionId(1), Strike::Ability, Some(&blow), now, &|_| true)
        .unwrap();
    let (admin, world) = (Actor::Admin { uid: 1000, pid: 1 }, rig.world);
    rig.registry
        .set_pvp(&mut rig.store, admin, world, false, None)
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

// ----- launchers (strike step B3) -----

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
    let end = AbilityInput::End { counter, path };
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
    // A later shot's origin 12 blocks over her stand-in, past the reach and troved's allowance,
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

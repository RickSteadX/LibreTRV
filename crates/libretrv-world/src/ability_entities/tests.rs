//! The ability entities and the finder on made-up prefabs built through libretrv-content's structs,
//! in a hub of the registry with made-up players and mobs.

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
use crate::registry::{Act, Registry};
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

const SHARD: &str = "abilities/test/shard";
const WARD: &str = "abilities/test/ward";
const PIERCER: &str = "abilities/test/piercer";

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

/// [`ICICLE`]: a projectile of no shape and no damage that falls at 24 blocks/s^2 and spawns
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
            WorldEvent::AbilityEntitySpawned(view) => Some(&**view),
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

// explosions

/// Whether `events` tell session 1 of a player hurt.
fn players_hurt(events: &[Outgoing]) -> Vec<EntityId> {
    hurts(&to(events, 1))
        .into_iter()
        .map(|(victim, _)| victim)
        .collect()
}

// the interactions' hand-off and the target's side (instance/hits.rs)

const SHIELD: &str = "abilities/test/shield";
const BURN: &str = "abilities/test/burn";

/// The made-up players' damage stats in the type-4 test.
const PHYSICAL: f32 = 100.0;

/// A hit of the damage type 4 alone, 1.0 * the stat of the attacker's class's type, no flat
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

// tick order, shields and item casts

const DART: &str = "abilities/test/dart";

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

// bullets as the client flies them

/// A mob of 1,000 health of the default body.
fn testmob() -> MobSeed {
    MobSeed::new("testmob", Data::builtin(), 1000.0)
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

/// A throw of [`BOMB`] with `charges` of a cooldown of 20 s, from no stack.
fn stock(charges: i64) -> AbilityUse {
    let mut use_ = thrower_of(10.0, -20.0);
    if let UseKind::Thrower(throw) = &mut use_.kind {
        (throw.consumes, throw.cooldown, throw.charges) = (false, 20.0, charges);
        throw.masks[0] = vec![1];
    }
    use_
}

/// `session` 1's whole throw of [`THROWER`] at `ms`, 36.87 degrees down along +x: begin, throw and end.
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

// minions

const SEEDLING: &str = "item/test/seedling";
const SEED: &str = "abilities/test/seed";
const SEEDLING_PLANT: &str = "abilities/test/plant";
const PLANT_TIMER: &str = "abilities/test/plant_timer";
const PLANT_SPLIT: &str = "abilities/test/plant_split";
const PLANT_HEAL: &str = "abilities/test/plant_heal";
const PLANT_GROWTH: &str = "abilities/test/plant_growth";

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
            WorldEvent::MinionSpawned(view) => Some(&**view),
            _ => None,
        })
        .collect()
}

// the turret

const PLANT_SHOOT: &str = "abilities/test/plant_shoot";
const PLANT_BULLET: &str = "abilities/test/plant_bullet";
const PLANT_FULL: &str = "abilities/test/plant_full";
const PLANT_FULL_SPAWNER: &str = "abilities/test/plant_full_spawner";
const PLANT_LIFE: &str = "abilities/test/plant_life";
const FULL_TAG: &str = "test_fullheal";
const PLANT_TAG: &str = "test_plant";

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

/// The ticks from `from` ms, every 40 ms, up to `until`, their events in one list.
fn ticks(rig: &mut Rig, from: u64, until: u64) -> Vec<Outgoing> {
    let mut events = Vec::new();
    for ms in (from..=until).step_by(40) {
        events.extend(rig.tick(ms));
    }
    events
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

/// The charm [`worn_key`] wears.
const CHARM: &str = "abilities/test/charm";

/// A slow of * 0.8 on stat 8, as the Boomeranger's weapons hold it.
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

const STUN: &str = "abilities/test/stun";

const CURE: &str = "abilities/test/cure";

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

// a walking minion

use super::turret::NO_AGGRO;
use crate::data::Ai;
use crate::mobs::MobState;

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

// a walker's channel and its drain

use libretrv_content::tables::{BrainShape, ChannelUse, Drain};

const FLAME: &str = "abilities/test/minion_flame";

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

// the urn's pick

const URN_BLAST: &str = "abilities/test/urn_blast";
const URN_PICK: &str = "abilities/test/urn_pick";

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

// pickups

const PICKUP_ITEM: &str = "abilities/test/powerup";

/// A rig whose urn's pick brings a drop of `count` * [`PICKUP_ITEM`] within 45 blocks, the item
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

/// Each event to session 1 in the ticks of `span`, with its time, onto `seen`.
fn run(rig: &mut Rig, span: std::ops::Range<u64>, seen: &mut Vec<(u64, WorldEvent)>) {
    for ms in span.step_by(40) {
        let told = rig.tick(ms);
        seen.extend(to(&told, 1).into_iter().map(|event| (ms, event.clone())));
    }
}

/// An event of a test's: when, what, whom it names, where and how much.
type Logged = (u64, String, EntityId, [f32; 3], f64);

/// What `seen` holds past `from`, timed from it. That is a mob's use, and an entity's birth or a
/// bullet's (by its prefab) and going. Then an effect's add (by its prefab) and removal on its
/// holder. Also a player's hurt and death, and a mob's birth (by its kind, with its most), move,
/// hit or death, and removal.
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

const DECOY: &str = "abilities/test/decoy";

/// [`DECOY`], an immobile minion of health -1 and 1 s that lures.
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

const DASH_SPAWN: &str = "abilities/test/dash_spawn";
const DASH_SNARE: &str = "abilities/test/dash_snare";
const DASH_GUARD: &str = "abilities/test/dash_guard";

/// The mobs hit among `events` to session 1, with how much.
fn hurt(events: &[Outgoing]) -> Vec<(EntityId, i64)> {
    let hit = |event: &&WorldEvent| match event {
        WorldEvent::MobHit { mob, amount, .. } => Some((*mob, *amount as i64)),
        _ => None,
    };
    to(events, 1).iter().filter_map(hit).collect()
}

const BIG: &str = "abilities/test/big";

const LANDING: &str = "abilities/test/landing";

mod animated_uses;
mod auras_and_grapples;
mod block_effects;
mod boomerangs;
mod bullets;
mod dashes_and_leaps;
mod daughter;
mod death_saves;
mod death_triggers;
mod dreadnought;
mod explosions;
mod final_fairy;
mod finders;
mod hit_rules;
mod hits;
mod holds_and_slows;
mod hydrakken;
mod ice_crash;
mod lasher_and_bloom;
mod launchers;
mod leeches;
mod lunarform;
mod minion_follow;
mod minion_readers;
mod minion_stats;
mod minions;
mod pickups;
mod pirate_lord;
mod player_minions;
mod returners;
mod rings_and_beams;
mod seeds;
mod seekers;
mod slot_cooldowns;
mod taunts_and_pulls;
mod throws;
mod told_prefabs;
mod triggers;
mod turrets;
mod urns;
mod walkers;

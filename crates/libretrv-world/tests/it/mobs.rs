//! Spawned mobs: births beside a player with ids from the registry's counter, their activations,
//! what a player who comes later is shown of them, their removal and the bound per world.

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_world::mobs::{TICK, distance, mob_place};
use libretrv_world::tower::Difficulty;
use libretrv_world::{
    EntityId, MobSeed, MobState, MobView, PlayerSeed, Position, Rotation, SessionId, Strike,
    WorldContent, WorldError, WorldEvent,
};

use crate::common::{
    FixedTierWorld, Harness, MOB_WAKE, firefly_attack, flat_hit, mob, recipients, to, tuning,
};

/// A mob's health at birth in these tests, the hub fae's (as in the first capture's births).
const HEALTH: f64 = 1100.0;

fn fae() -> MobSeed {
    mob("fae", HEALTH)
}

/// The kinds of `events`, for a player's view of a newcomer's mobs.
fn kinds(events: &[WorldEvent]) -> Vec<&'static str> {
    events
        .iter()
        .map(|event| match event {
            WorldEvent::MobSpawned(_) => "spawned",
            WorldEvent::MobActivated { .. } => "activated",
            WorldEvent::MobMoved { .. } => "moved",
            WorldEvent::MobState { .. } => "state",
            WorldEvent::MobHealth { .. } => "health",
            _ => "other",
        })
        .collect()
}

// the install's Shadow Titans, matched to the 103-463 capture (needs `TRV_INSTALL`)

/// The install, or `None` (the test skips) without `TRV_INSTALL`.
fn installed() -> Option<libretrv_content::Install> {
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return None;
    };
    Some(libretrv_content::Install::open(root).expect("the install opens"))
}

/// A harness of flat worlds on `content`.
fn stage(content: &Arc<WorldContent>) -> Harness {
    let factory = crate::common::flat_worlds(&content.blocks);
    let store = libretrv_store::Store::open_in_memory().unwrap();
    Harness::with_factory(store, Arc::clone(content), Box::new(factory))
}

/// The install's content and a [`stage`] on it, or `None` without `TRV_INSTALL`.
fn titan_stage() -> Option<(Arc<WorldContent>, Harness)> {
    let content = Arc::new(WorldContent::from_install(&installed()?, "en").unwrap());
    let t = stage(&content);
    Some((content, t))
}

/// `names` joined at sessions 1, 2, ... to `world`, else the hub, at `health` most if given: their
/// entities.
fn players<const N: usize>(
    t: &mut Harness,
    world: Option<libretrv_store::WorldId>,
    names: [&str; N],
    health: Option<f64>,
) -> [EntityId; N] {
    let mut session = 0;
    names.map(|name| {
        session += 1;
        let mut seed = PlayerSeed::new(t.account(name));
        if let Some(health) = health {
            seed = seed.with_max_health(health);
        }
        let joined = match world {
            Some(world) => t
                .registry
                .join(&mut t.store, world, SessionId(session), seed),
            None => t.registry.join_hub(&mut t.store, SessionId(session), seed),
        };
        crate::common::joined_entity(&joined.unwrap(), session)
    })
}

/// `seed` with each `(stat, value)` of `stats` set.
fn with_stats(seed: &mut MobSeed, stats: &[(usize, f32)]) {
    let mut values: [f32; libretrv_world::stats::STAT_COUNT] =
        std::array::from_fn(|stat| seed.stats.stat(stat));
    for &(stat, value) in stats {
        values[stat] = value;
    }
    seed.stats = libretrv_world::combat::CombatStats::from_values(values);
}

/// `seed` drawing its sequence `only` alone, or nothing.
fn draw_only(seed: &mut MobSeed, only: Option<usize>) {
    let mut plan = (**seed.plan.as_ref().unwrap()).clone();
    for (index, sequence) in plan.sequences.iter_mut().enumerate() {
        sequence.weight *= u32::from(Some(index) == only);
    }
    seed.plan = Some(Arc::new(plan));
}

/// Floor `floor`'s Titan at `difficulty`.
fn titan_seed(content: &WorldContent, floor: usize, difficulty: Difficulty) -> MobSeed {
    content.titan_seed(floor, difficulty).unwrap().1
}

/// One mob of `seed` born beside session 1 at `now`.
fn spawn_one(t: &mut Harness, seed: MobSeed, now: Instant) -> MobView {
    (t.registry.spawn_mobs(SessionId(1), seed, 1, now).unwrap()).mobs[0].clone()
}

/// Session `session` moved to `at`, running at `way`.
fn put(t: &mut Harness, session: u64, [x, y, z]: [f32; 3], way: [f32; 3]) {
    let at = Position::new(x, y, z);
    (t.registry
        .move_player(SessionId(session), at, Rotation::default(), way))
    .unwrap();
}

/// Alice `away` from `centre` at the bearing `angle`, running round it at `speed`.
/// How far off the way straight from its target a back-off sets out at most: the half turn its
/// spots lie on (`FUN_14080a4e0`), plus a cell middle's snap 4 or more blocks out.
const HALF_TURN_AWAY: f32 = std::f32::consts::FRAC_PI_2 + 0.2;

fn round(t: &mut Harness, [x, y, z]: [f32; 3], away: f32, angle: f32, speed: f32) {
    let at = [x + away * angle.sin(), y, z + away * angle.cos()];
    put(t, 1, at, [speed * angle.cos(), 0.0, -speed * angle.sin()]);
}

// who a brain may take

/// A fight of a fae of `content` born beside Alice at her height `up`: its cell, the blocks Alice
/// lays and clears round it, and its ticks.
struct Ml4 {
    t: Harness,
    fae: EntityId,
    cell: [i32; 3],
    start: Instant,
    tick: u32,
}

impl Ml4 {
    fn new(content: std::sync::Arc<libretrv_world::WorldContent>, up: i32) -> Self {
        let kind = content.data.by_prefab("npc/fae_shadow_mwarrior").unwrap();
        let seed = content.mob_seed(kind, 1, libretrv_world::mobs::MobRole::Normal);
        Self::born(content, up, seed)
    }

    /// A fight of a mob of `kind` of `content`, as [`Ml4::new`].
    fn born(content: std::sync::Arc<libretrv_world::WorldContent>, up: i32, kind: MobSeed) -> Self {
        let factory = crate::common::flat_worlds(&content.blocks);
        let store = libretrv_store::Store::open_in_memory().unwrap();
        let mut t = Harness::with_factory(store, content, Box::new(factory));
        let zone = libretrv_world::worlds::ZoneLevel::new(1).unwrap();
        let world = t.registry.fixed_tier_world(&mut t.store, zone).unwrap();
        let seed = PlayerSeed::new(t.account("Alice")).with_max_health(1e9);
        let joined = t.registry.join(&mut t.store, world, SessionId(1), seed);
        joined.unwrap();
        let (cell, start) = ([0, crate::common::SURFACE + 1, 0], Instant::now());
        let (fae, tick) = (EntityId(0), 0);
        let mut run = Self {
            t,
            fae,
            cell,
            start,
            tick,
        };
        run.alice_at(0, up);
        let born = run.t.registry.spawn_mobs(SessionId(1), kind, 1, start);
        let born = &born.unwrap().mobs[0];
        let [x, _, z] = born.position.map(|v| v.floor() as i32);
        (run.fae, run.cell[0], run.cell[2]) = (born.entity, x, z);
        run
    }

    /// Alice stands `dx` along +x of the fae's cell's centre, `up` over the ground.
    fn alice_at(&mut self, dx: i32, up: i32) {
        let [x, y, z] = self.cell;
        let at = Position::new((x + dx) as f32 + 0.5, (y + up) as f32, z as f32 + 0.5);
        let moved = (self.t.registry).move_player(SessionId(1), at, Rotation::default(), [0.0; 3]);
        moved.unwrap();
    }

    /// `block` at each of `cells`, offsets from the fae's cell.
    fn lay(&mut self, cells: &[[i32; 3]], block: libretrv_world::Block) {
        for [dx, dy, dz] in cells {
            let [x, y, z] = self.cell;
            let pos = libretrv_world::BlockPos::new(x + dx, y + dy, z + dz);
            let laid = self.t.registry.edit_block(SessionId(1), pos, block);
            laid.unwrap();
        }
    }

    /// The ticks of the next `ms`: the ms from its birth of its first chase among them.
    fn chases_within(&mut self, ms: u32) -> Option<u32> {
        let told = self.told_within(ms).into_iter();
        told.filter(|(_, what)| *what == "chase")
            .map(|(at, _)| at)
            .next()
    }

    /// The ticks of the next `ms`: its chases, give-ups, swings, shots and hits on Alice she was
    /// told, at the ms from its birth.
    fn told_within(&mut self, ms: u32) -> Vec<(u32, &'static str)> {
        let mut told = Vec::new();
        for _ in 0..ms / 40 {
            self.tick += 1;
            for event in to(&self.t.registry.tick(self.start + TICK * self.tick), 1) {
                let (of, what) = match event {
                    WorldEvent::MobState { mob, state } => match state {
                        MobState::Chase { .. } => (mob, "chase"),
                        MobState::GiveUp => (mob, "give up"),
                        _ => continue,
                    },
                    WorldEvent::MobAttack { mob, .. } => (mob, "swing"),
                    WorldEvent::BulletFired { owner, .. } => (owner, "shot"),
                    WorldEvent::PlayerHurt { attacker, .. } => (attacker, "hit"),
                    _ => continue,
                };
                if of == self.fae {
                    told.push((40 * self.tick, what));
                }
            }
        }
        told
    }
}

mod boss_mods;
mod brains;
mod mob_hits;
mod spawns;
mod titan_eyes;
mod titan_parts;
mod titan_sequences;
mod titan_shapes;

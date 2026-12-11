//! The path phase: a tier's start and its objectives (D3a; plan D3a).
//!
//! - **Tier start** ([`start_tier`], [`begin`]): D2's [`plan::start_tier`] (f20, f0's rows, f17,
//!   f9, T.f0, T.f9), then f3 `setall` [X, crowd] ([`plan::requirement`]), f16 true, f15 false,
//!   f10 0, f11 the monoliths left, and past the first tier f13 = W + 3600, f14 = W + 450 and
//!   f4 = W + P (P the path's rating target, [`RatingData::target_at`]) with its players' records
//!   copied without f2 (gap-1-10 §4). Then its path: each room's mobs on its homes but a monolith
//!   room's ([`super::rooms`]), the checkpoint on the start's tag-14 cell
//!   ([`super::checkpoint`]), a monolith on a tag-16 slot of each monolith room
//!   ([`super::monolith`]); then `on_tier_start`.
//! - **Objectives** ([`objective_met`]): npckills Σ f3 of the tier's path rows at the target;
//!   checkpoints f10 ≥ f0; monoliths f11 at 0; killMiniBoss the mini boss's row f3 > 0. The crowd
//!   ([`super::crowd`]) is sampled on the heartbeat ([`heartbeat`]), after the presence stamps
//!   ([`super::presence`]). D3b's postpath asks [`path_met`] on its heartbeat.
//! - The world crate has no clock of its own: W0's instant is the first tier start's `now`, from
//!   which a delve's world age (0x3ac f13, f14, f4) and Unix ms (T.f0, pd.f2) count.
//!
//! Delayed steps ([`PathStep`]) run on the world's `later`: the monolith's reply and its pack's
//! next frame, the checkpoint's activation, its restore after a woken send, and its use's
//! teleport.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use serde::Deserialize;
use tracing::debug;

use super::DelveData;
use super::births::{self, Birth};
use super::devices::{DelveDevice, DeviceKind, DeviceState};
use super::ground::GroundIndex;
use super::later::What;
use super::plan::{self, Objective, RoomBox, TierPlan};
use super::rating::{self, RatingData};
use super::service::PlayerData;
use super::types::SpawnForm;
use crate::ColumnTerrain;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::Instance;

/// The path's components and net events on the wire, each encoded by trvd's
/// `protocol::delves::path`.
#[derive(Debug, Clone, PartialEq)]
pub enum PathPart {
    /// 0x3BC s1: the checkpoint's f0 (activated) and f1 (its first tick seen), each when given.
    Checkpoint {
        /// f0.
        active: Option<bool>,
        /// f1.
        ticked: Option<bool>,
    },
    /// 0xCE: f0 the title when given, f1 the text, each a one-key format string.
    Sign {
        /// f0.
        title: Option<String>,
        /// f1.
        text: String,
    },
    /// 0x3C0 s1: the monolith's f0 (activated), and with `keys` its f1 creature, f2 mod and an
    /// empty f3.
    Monolith {
        /// f0.
        done: bool,
        /// f1 and f2.
        keys: Option<(String, String)>,
    },
    /// 0x2C f0: the beam's particle, empty for none.
    Beam(String),
    /// 0x52 s0 f2: the awake re-sends' value (gap-2-9 §5.3).
    Animation(i64),
    /// `TeleportTo` of the recipient's own entity: [(7, `at`), (5, `yaw` radians)].
    TeleportTo {
        /// Where.
        at: [f32; 3],
        /// Facing.
        yaw: f32,
    },
}

/// A delayed step of the path (`later`).
#[derive(Debug, Clone, PartialEq)]
pub enum PathStep {
    /// The monolith `monolith`'s reply to `session`'s use: its pack's frame.
    Wake {
        /// The monolith.
        monolith: EntityId,
        /// Who used it.
        session: SessionId,
    },
    /// A woken pack's next frame: each of `mobs` takes `target`.
    Aggro {
        /// The pack.
        mobs: Vec<EntityId>,
        /// The player entity that woke it.
        target: EntityId,
    },
    /// The checkpoint `checkpoint` activates (its tier's first clear).
    Activate {
        /// The checkpoint.
        checkpoint: EntityId,
    },
    /// The checkpoint `checkpoint`'s f1 and text back for `session` after a woken send.
    Restore {
        /// The checkpoint.
        checkpoint: EntityId,
        /// The client.
        session: SessionId,
    },
    /// `session`'s use of the checkpoint of tier `tier`: its teleport.
    Teleport {
        /// The user.
        session: SessionId,
        /// The tier.
        tier: u32,
    },
}

/// What a delve keeps of its path phase (the `path` field of [`super::Delve`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PathState {
    /// W0's instant: the first tier start's `now`.
    pub(crate) origin: Option<Instant>,
    /// The next heartbeat.
    pub(crate) next_beat: Option<Instant>,
    /// Each started tier's path.
    pub(crate) tiers: BTreeMap<u32, TierPath>,
    /// Each living mob of a room, by id.
    pub(crate) mobs: BTreeMap<EntityId, super::rooms::Member>,
    /// Each player's presence tracker.
    pub(crate) presence: BTreeMap<SessionId, super::presence::Tracker>,
    /// Each tier's loot objective tally, T.f7's counts ([`super::collect`]).
    pub(crate) collected: BTreeMap<u32, super::collect::Tally>,
}

/// One tier's path.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TierPath {
    /// Its 12 path rooms, k 0 to 11.
    pub(crate) rooms: Vec<super::rooms::RoomPath>,
    /// Its checkpoint.
    pub(crate) checkpoint: Option<EntityId>,
    /// P, the lair controller's point.
    pub(crate) lair: [f32; 3],
    /// Its crowd.
    pub(crate) crowd: super::crowd::Crowd,
}

/// Tier `n` begins at `now` over the delve's ground ([`begin`] with its plan and the ground's
/// index of region n; D4 calls it for n > 0, the world's creation for n = 0). Nothing without a
/// delve's ground.
pub fn start_tier(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    let Some(plan) = plan::plan_of(instance, n) else {
        return Vec::new();
    };
    let ground = (instance.column_terrain())
        .and_then(ColumnTerrain::set)
        .and_then(|set| set.beyond().delve());
    let Some(index) = ground.and_then(|ground| ground.index(n).cloned()) else {
        debug!(world = %instance.world().id, n, "a delve tier without its ground starts empty");
        return Vec::new();
    };
    begin(instance, &plan, &index, now)
}

/// Tier `plan.n` begins at `now` on the ground `index` (module docs), `plan` the delve's plan
/// from now on.
pub fn begin(
    instance: &mut Instance,
    plan: &TierPlan,
    index: &GroundIndex,
    now: Instant,
) -> Vec<Outgoing> {
    let data = DelveData::builtin();
    let n = plan.n;
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    delve.plans.set(&data.plan, plan.clone());
    delve.path.origin.get_or_insert(now);
    delve.path.next_beat.get_or_insert(now + beat_period());
    let now_ms = unix_ms(delve, now);
    let boxes: Vec<RoomBox> = (index.blocks.iter())
        .map(|block| block.bounds)
        .chain(std::iter::once(index.lair.block.bounds))
        .map(|(min, max)| RoomBox { min, max })
        .collect();
    let mut events = plan::start_tier(instance, n, &boxes, now_ms);
    let Some(delve) = instance.delve.as_mut() else {
        return events;
    };
    let world = world_s(delve, now);
    let monoliths = matches!(plan.objective, Objective::Monoliths);
    let monolith_rooms = &data.plan.objectives.monoliths.rooms;
    let state = delve.service_mut().state_mut();
    state.requirement = Some(plan::requirement(&data.plan, plan));
    let scalars = &mut state.scalars;
    (scalars.path_phase, scalars.boss_phase) = (true, false);
    scalars.rooms_cleared = 0;
    scalars.monoliths_left = if monoliths {
        monolith_rooms.len() as i64
    } else {
        0
    };
    if n > 0 {
        let timers = &data.world.timers;
        let (earlier, record) = state.tiers.split_at_mut(n as usize);
        let players = (earlier.last()).map_or(&[][..], |last| &last.players[..]);
        let rating = mean(players.iter().map(|pd| pd.f3));
        let target = RatingData::builtin().target_at(rating::Part::Path, plan.depth, rating);
        let scalars = &mut state.scalars;
        scalars.shutdown = world + timers.shutdown_s;
        scalars.deadline = world + timers.path_s;
        scalars.timer = world + f64::from(target);
        if let Some(record) = record.first_mut() {
            for pd in players {
                let copied = PlayerData {
                    presence_ms: 0,
                    entered_ms: 0,
                    ..pd.clone()
                };
                if !record.players.iter().any(|had| had.player == pd.player) {
                    record.players.push(copied);
                }
            }
        }
    }
    let lair = index.lair.p.map(|v| v as f32);
    let rooms = (index.blocks.iter())
        .map(|block| super::rooms::RoomPath::at(block.room_point))
        .collect();
    let tier = TierPath {
        rooms,
        checkpoint: None,
        lair,
        crowd: super::crowd::Crowd::default(),
    };
    delve.path.tiers.insert(n, tier);
    let seed = delve.plans.run().seed;
    for (k, block) in index.blocks.iter().enumerate() {
        let Some(kind) = plan.type_of(k) else {
            continue;
        };
        let count = kind.count as usize;
        let homes = block.draw_homes(count, draw(seed, &[u64::from(n), k as u64, 1]));
        if monoliths && monolith_rooms.contains(&k) {
            let slot = (!block.slots.is_empty()).then(|| {
                let at = draw(seed, &[u64::from(n), k as u64, 2]) % block.slots.len() as u64;
                block.slots[at as usize]
            });
            let at = slot.unwrap_or(block.room_point);
            super::monolith::stand(instance, n, k, at, homes);
            continue;
        }
        let Some(birth) = Birth::path(&data.plan, plan, k) else {
            continue;
        };
        let form = SpawnForm::Full {
            kind: data.path.rooms.mob_kind,
        };
        let mut born = Vec::new();
        for (i, home) in homes.into_iter().enumerate() {
            let yaw = yaw_of(draw(seed, &[u64::from(n), k as u64, 3, i as u64]));
            let at = home.map(|v| v as f32);
            let (mob, told) = births::spawn(instance, &birth, at, yaw, form, now);
            events.extend(told);
            super::rooms::join(instance, mob, n, k, &birth.prefab);
            born.push(mob);
        }
        events.extend(born.into_iter().flat_map(|mob| activated(instance, mob)));
    }
    if let Some(cell) = index.start.checkpoint {
        super::checkpoint::stand(instance, n, cell);
    }
    events.extend(super::hooks::on_tier_start(instance, n, now));
    events
}

/// Whether tier `n`'s objective X is met now (module docs); `false` outside a delve or before
/// the tier began.
#[must_use]
pub fn objective_met(instance: &Instance, n: u32) -> bool {
    let Some(delve) = instance.delve() else {
        return false;
    };
    let plans = &delve.plans;
    let Some(plan) = plans.made(n) else {
        return false;
    };
    let state = delve.service().state();
    let tier = i64::from(n);
    let rows = || (state.spawns.iter()).filter(|row| row.tier == tier && !row.boss);
    match &plan.objective {
        Objective::NpcKills { target, .. } => rows().map(|row| row.killed).sum::<i64>() >= *target,
        Objective::Checkpoints(rooms) => state.scalars.rooms_cleared >= *rooms,
        Objective::Monoliths => state.scalars.monoliths_left <= 0,
        Objective::KillMiniBoss { prefab, .. } => {
            rows().any(|row| &row.prefab == prefab && row.killed > 0)
        }
        Objective::Loot { .. } => (delve.path.collected.get(&n)).is_some_and(|tally| tally.done),
    }
}

/// Whether tier `n`'s path is done at `now`: X met ([`objective_met`]) and the crowd too
/// ([`super::crowd::met`]). D3b's postpath asks it on its heartbeat, after [`heartbeat`] sampled
/// the crowd.
#[must_use]
pub fn path_met(instance: &Instance, n: u32, now: Instant) -> bool {
    objective_met(instance, n) && super::crowd::met(instance, n, now)
}

/// The path's part of the world's heartbeat at `now`, every `timers.heartbeat_s` from the first
/// tier start: the presence stamps due (`presence::stamp_due`), then the crowd's sample
/// of the current tier while its path runs (`crowd::sample`). Whether a beat fell now.
pub fn heartbeat(instance: &mut Instance, now: Instant) -> bool {
    let Some(delve) = instance.delve.as_mut() else {
        return false;
    };
    let Some(next) = delve.path.next_beat.filter(|&next| next <= now) else {
        return false;
    };
    let period = beat_period();
    let mut next = next;
    while next <= now {
        next += period;
    }
    delve.path.next_beat = Some(next);
    super::presence::stamp_due(instance, now);
    let scalars = instance
        .delve()
        .map(|delve| &delve.service().state().scalars);
    if let Some(n) = scalars
        .filter(|scalars| scalars.path_phase)
        .map(|s| s.index)
    {
        let n = u32::try_from(n).unwrap_or(0);
        super::crowd::sample(instance, n, now);
        super::collect::refresh(instance, n, now);
    }
    true
}

/// One of the path's delayed steps at `now`.
pub(crate) fn step(instance: &mut Instance, step: PathStep, now: Instant) -> Vec<Outgoing> {
    match step {
        PathStep::Wake { monolith, session } => {
            super::monolith::wake(instance, monolith, session, now)
        }
        PathStep::Aggro { mobs, target } => super::monolith::aggro(instance, &mobs, target, now),
        PathStep::Activate { checkpoint } => super::checkpoint::activate(instance, checkpoint),
        PathStep::Restore {
            checkpoint,
            session,
        } => super::checkpoint::restore(instance, checkpoint, session),
        PathStep::Teleport { session, tier } => {
            super::checkpoint::teleport(instance, session, tier)
        }
    }
}

/// `what` waits until `at` on the delve's `later`.
pub(crate) fn later(instance: &mut Instance, at: Instant, what: PathStep) {
    if let Some(delve) = instance.delve.as_mut() {
        delve.later_mut().push(at, What::Path(what));
    }
}

/// The mob `mob`'s activation to those shown it (`MobActivated`, its sheet following it).
pub(crate) fn activated(instance: &mut Instance, mob: EntityId) -> Vec<Outgoing> {
    let mut event = WorldEvent::MobActivated {
        mob,
        fighting: false,
    };
    let Some(mind) = instance.sim.ents.brain.get_mut(&mob) else {
        return Vec::new();
    };
    mind.sheet.follow(&mut event);
    instance.sim.to_all(&event)
}

/// The heartbeat's period (world.yaml `timers.heartbeat_s`).
fn beat_period() -> Duration {
    Duration::from_secs_f64(DelveData::builtin().world.timers.heartbeat_s)
}

/// The Unix ms of `now` in `delve`'s run: W0's plus the time since its first tier start.
pub(crate) fn unix_ms(delve: &super::Delve, now: Instant) -> i64 {
    let since = (delve.path.origin).map_or(Duration::ZERO, |origin| {
        now.saturating_duration_since(origin)
    });
    delve.started_ms() + i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

/// The world age of `now` in `delve`'s run, in seconds: W0 plus the time since its first tier
/// start.
pub(crate) fn world_s(delve: &super::Delve, now: Instant) -> f64 {
    let since = (delve.path.origin).map_or(Duration::ZERO, |origin| {
        now.saturating_duration_since(origin)
    });
    delve.started_at() + since.as_secs_f64()
}

/// The mean of `ratings`, the records' default 1500 for none.
fn mean(ratings: impl Iterator<Item = f32>) -> f32 {
    let (sum, count) = ratings.fold((0.0_f64, 0_u32), |(sum, count), rating| {
        (sum + f64::from(rating), count + 1)
    });
    if count == 0 {
        PlayerData::default().f3
    } else {
        (sum / f64::from(count)) as f32
    }
}

/// A draw of `seed` and `parts` (splitmix64): the path's own draws, so a world's are its seed's.
pub(crate) fn draw(seed: i64, parts: &[u64]) -> u64 {
    let mix = |mut x: u64| {
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^ (x >> 31)
    };
    (parts.iter()).fold(mix(seed.cast_unsigned()), |x, &part| mix(x ^ part))
}

/// A delay drawn from `draw` within `range` ms, both ends in.
pub(crate) fn delay(draw: u64, [low, high]: [u64; 2]) -> Duration {
    let span = high.saturating_sub(low) + 1;
    Duration::from_millis(low + draw % span)
}

/// A yaw in radians, −π to π, from `draw` (ours: the official ones spread over the circle).
pub(crate) fn yaw_of(draw: u64) -> f32 {
    let unit = (draw >> 11) as f64 / (1_u64 << 53) as f64;
    ((unit * 2.0 - 1.0) * std::f64::consts::PI) as f32
}

impl crate::Registry {
    /// Tier `n` of the delve `world` begins at `now` ([`start_tier`]): trvd's world host calls
    /// it for tier 0 once the world's first tier began (`delve_started`). Nothing for a world
    /// that is not a loaded delve's.
    pub fn delve_tier_start(
        &mut self,
        world: libretrv_store::WorldId,
        n: u32,
        now: Instant,
    ) -> Vec<Outgoing> {
        match self.instance_mut(world) {
            Some(instance) if instance.delve.is_some() => start_tier(instance, n, now),
            _ => Vec::new(),
        }
    }
}

// the data

/// data/delves/path.yaml (D3a). Its file holds each value's source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct PathData {
    pub src: String,
    pub crowd: CrowdData,
    pub rooms: RoomsData,
    pub monolith: MonolithData,
    pub checkpoint: CheckpointData,
    pub presence: PresenceData,
}

/// path.yaml `crowd`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct CrowdData {
    pub min: u32,
    pub max: u32,
    pub rule: CrowdRule,
    pub slack: f32,
    pub lift: f32,
}

/// Which reach counts a player in the crowd (path.yaml `crowd.rule`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrowdRule {
    /// Its feet within the radius + `slack` of P.
    FeetSlack,
    /// Its feet within the radius of P lifted by `lift`.
    LiftedCentre,
}

/// path.yaml `rooms`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct RoomsData {
    pub mob_kind: u8,
}

/// path.yaml `monolith`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct MonolithData {
    pub prefab: String,
    pub beam: String,
    pub offset: [f32; 3],
    pub reply_ms: [u64; 2],
    pub animation_awake: i64,
}

/// path.yaml `checkpoint`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct CheckpointData {
    pub prefab: String,
    pub offset: [f32; 3],
    pub yaw: f32,
    pub title: String,
    pub text: String,
    pub inactive: String,
    pub active: String,
    pub arrive: [f32; 3],
    pub arrive_yaw: f32,
    pub activate_ms: [u64; 2],
    pub restore_ms: [u64; 2],
    pub animation_awake: i64,
}

/// path.yaml `presence`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct PresenceData {
    pub move_block: f32,
    pub postpath_ms: i64,
}

/// The device `id`'s kind and tier, if it is one.
pub(crate) fn device_of(instance: &Instance, id: EntityId) -> Option<(DeviceKind, u32)> {
    let device = instance.sim.ents.device.get(&id)?;
    Some((device.kind, device.tier))
}

/// A path device of `kind` made: `device` with `state`, at `at`, under a fresh id.
pub(crate) fn place(
    instance: &mut Instance,
    mut device: DelveDevice,
    state: DeviceState,
    at: [f32; 3],
) -> EntityId {
    device.state = state;
    let id = instance.sim.ids.next();
    instance.spawn_device(id, device, at, None);
    id
}

/// The sessions shown the entity `id`, in order.
pub(crate) fn seers(instance: &Instance, id: EntityId) -> Vec<SessionId> {
    let sessions = instance.sim.players.keys().copied();
    let seers: BTreeSet<SessionId> = sessions
        .filter(|&session| instance.sim.sights.sees(session, id))
        .collect();
    seers.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use libretrv_store::{Store, WorldId, WorldKind};

    use super::*;
    use crate::delves::events::{DelveEvent, Part};
    use crate::delves::ground::templates::{Class, Orient};
    use crate::delves::ground::{BlockIndex, LairIndex, Marker, StartIndex};
    use crate::delves::plan::PathType;
    use crate::delves::service::{Requirement, ServiceChange};
    use crate::delves::{DelveOrder, hooks};
    use crate::mobs::MobState;
    use crate::test_rig::{account, class, flat_hub, palette, registry, to};
    use crate::{
        BlockCatalog, ClassCatalog, PlayerSeed, Position, Registry, WorldContent, WorldFactory,
        WorldSpec,
    };

    const ALICE: SessionId = SessionId(1);
    const BOB: SessionId = SessionId(2);
    const CAROL: SessionId = SessionId(3);
    /// The path's floor in the flat world (`FLAT_SURFACE_Y` + 1).
    const Y: i32 = 32;

    /// A depth-23 delve's world on flat ground, alice, bob and carol in it, its service named and
    /// told.
    fn world() -> (Store, Registry, WorldId) {
        let mut store = Store::open_in_memory().unwrap();
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let classes = ClassCatalog::from_classes(&[class("knight")]).unwrap();
        let content = Arc::new(WorldContent::new(blocks, classes));
        let flat = flat_hub(&content.blocks);
        let factory = move |spec: &WorldSpec<'_>| {
            flat.setup(&WorldSpec {
                kind: WorldKind::Hub,
                ..*spec
            })
        };
        let mut registry = registry(content, factory);
        let members: Vec<_> = (1..=3).map(|n| account(&mut store, n)).collect();
        let mut order = DelveOrder::private(&DelveData::builtin().world, 23, members.clone());
        order.forced.clear();
        let world = (registry.open_delve(&mut store, &order, 7, (0.0, 1_000))).unwrap();
        for (n, member) in members.into_iter().enumerate() {
            let session = SessionId(n as u64 + 1);
            (registry.join(&mut store, world, session, PlayerSeed::new(member))).unwrap();
        }
        let instance = registry.instance_mut(world).unwrap();
        let service = instance.delve.as_mut().unwrap().service_mut();
        service.set_entity(EntityId(41));
        let _ = service.take_deltas();
        (store, registry, world)
    }

    /// Tier n's ground by hand: twelve rooms 6 blocks apart along x from x0 + 20, each with 4
    /// homes, 2 prop slots and its room point; the start's checkpoint cell at x0 + (46, 0, 20);
    /// the lair's P at x0 + (50, 0, 80).
    fn ground(n: u32) -> GroundIndex {
        let x0 = 832 * n as i32;
        let block = |k: i32| BlockIndex {
            room: u32::try_from(k).ok().map(|k| (23 + n) * 256 + k),
            cell: [k, 0, 0],
            family: String::new(),
            class: Class::Other,
            orient: Orient::ALL[0],
            inward: None,
            out: None,
            value: 0,
            bounds: ([x0 + 64 * k, 0, 0], [x0 + 64 * k + 63, 63, 63]),
            room_point: [x0 + 20 + 6 * k, Y, 30],
            slots: vec![[x0 + 22 + 6 * k, Y, 36], [x0 + 22 + 6 * k, Y, 38]],
            anchors: Vec::new(),
            homes: (0..4)
                .map(|i| ([x0 + 20 + 6 * k + i % 2, Y, 32 + i / 2], 4))
                .collect(),
        };
        let lair = block(12);
        GroundIndex {
            region: n,
            depth: 23 + n,
            marker: Marker::default(),
            start: StartIndex {
                block: block(-1),
                checkpoint: Some([x0 + 46, Y, 20]),
                slots: Vec::new(),
                creature_signs: Vec::new(),
                other_signs: Vec::new(),
            },
            blocks: (0..12).map(block).collect(),
            lair: LairIndex {
                block: lair,
                p: [x0 + 50, Y, 80],
                floating: None,
                respawn: [x0 + 50, Y, 70],
                deltaliths: Vec::new(),
                trophy: None,
                centre: [0.0; 3],
            },
        }
    }

    fn kind(name: &str, count: u32) -> PathType {
        PathType {
            name: name.to_owned(),
            creature: "CrabBlue".to_owned(),
            mods: Vec::new(),
            count,
            mini_boss: false,
        }
    }

    /// Tier n's plan by hand: four types of two, rooms 0-3 three times over.
    fn plan(n: u32, objective: Objective, types: Vec<PathType>) -> TierPlan {
        TierPlan {
            n,
            depth: 23 + n,
            level: 1,
            vault: false,
            biome: "Graveyard".to_owned(),
            types,
            rooms: [0, 1, 2, 3].repeat(3),
            objective,
            boss: String::new(),
            boss_prefab: "fae_wildfae_queen".to_owned(),
            boss_mods: Vec::new(),
            lair_mod: None,
            path_mod: None,
            mutator: None,
            forced: Vec::new(),
            expired: Vec::new(),
        }
    }

    fn types() -> Vec<PathType> {
        ["crab_blue", "bat_brown", "trog_ape", "iguana_green"]
            .map(|name| kind(name, 2))
            .to_vec()
    }

    fn put(registry: &mut Registry, world: WorldId, session: SessionId, at: [f32; 3]) {
        let instance = registry.instance_mut(world).unwrap();
        let player = instance.sim.players.get_mut(&session).unwrap();
        player.position = Position::new(at[0], at[1], at[2]);
    }

    /// The world ticked every 40 ms for `ms` from `now`.
    fn run(registry: &mut Registry, now: &mut Instant, ms: u64) -> Vec<Outgoing> {
        let end = *now + Duration::from_millis(ms);
        let mut events = Vec::new();
        while *now < end {
            *now += Duration::from_millis(40);
            events.extend(registry.tick(*now));
        }
        events
    }

    /// Alice kills `mob` at `now`: the kill, then the tick that settles it.
    fn kill(registry: &mut Registry, world: WorldId, mob: EntityId, now: Instant) -> Vec<Outgoing> {
        let instance = registry.instance_mut(world).unwrap();
        let mut events = instance.sim.admin_kill(mob, ALICE, now);
        events.extend(registry.tick(now));
        events
    }

    fn delve(registry: &Registry, world: WorldId) -> &crate::delves::Delve {
        registry.delve(world).unwrap()
    }

    fn living(registry: &Registry, world: WorldId, n: u32, k: usize) -> Vec<EntityId> {
        let rooms = &delve(registry, world).path.tiers[&n].rooms;
        rooms[k].living.iter().copied().collect()
    }

    fn met(registry: &mut Registry, world: WorldId, n: u32) -> bool {
        objective_met(registry.instance_mut(world).unwrap(), n)
    }

    fn changes(told: &[&WorldEvent]) -> Vec<ServiceChange> {
        let deltas = told.iter().filter_map(|event| match event {
            WorldEvent::Delve(DelveEvent::Service(delta)) => Some(delta.changes.clone()),
            _ => None,
        });
        deltas.flatten().collect()
    }

    fn position(told: &[&WorldEvent], test: impl Fn(&WorldEvent) -> bool) -> usize {
        let found = told.iter().position(|&event| test(event));
        found.unwrap_or_else(|| panic!("not told: {told:#?}"))
    }

    fn strike_at(event: &WorldEvent, at: [i32; 3]) -> bool {
        matches!(event, WorldEvent::BlocksChanged(changes)
            if changes.iter().any(|change| [change.pos.x, change.pos.y, change.pos.z] == at))
    }

    /// Each objective of the capture on a synthetic tier of its own (plan D3a test 1):
    /// - checkpoints: f3 `setall` [checkpoints, crowd]; a room's last death clears it in its
    ///   tick, after the kill (MobHit), the god strike at its room point, then the 0x3ac delta
    ///   with f10 and f17; done at f0;
    /// - npckills: credit by prefab to the first open row of the tier, `nokillcredit` none, done
    ///   at the target;
    /// - monoliths: f11 4; a use's reply 85-129 ms on, one frame of the pack's asset births, their
    ///   activations and the monolith's 0x3C0 f0 + empty beam; the next frame each takes the
    ///   user; the pack's last death strikes the monolith's cell; f11 4 → 0;
    /// - killMiniBoss: its row credited and room 0 cleared;
    /// - the crowd: a player 33.4 from P counts on the heartbeat, one 33.6 does not; the dead
    ///   stay counted.
    #[test]
    fn each_path_objective_counts_shows_and_finishes_as_observed() {
        let (_store, mut registry, world) = world();
        let mut now = Instant::now();
        let crowd = Requirement::crowd(0.25, 30.0);

        // Checkpoints, tier 0.
        let first = plan(0, Objective::Checkpoints(2), types());
        let instance = registry.instance_mut(world).unwrap();
        let _ = begin(instance, &first, &ground(0), now);
        for session in [ALICE, BOB, CAROL] {
            put(&mut registry, world, session, [50.0, 32.0, 30.0]);
        }
        let _ = run(&mut registry, &mut now, 1_200);
        let state = delve(&registry, world).service().state().clone();
        let want = Requirement::set_all(vec![Requirement::checkpoints(2), crowd.clone()]);
        assert_eq!(state.requirement.as_ref(), Some(&want));
        let scalars = &state.scalars;
        assert!(scalars.path_phase && !scalars.boss_phase);
        assert_eq!((scalars.rooms_cleared, scalars.monoliths_left), (0, 0));
        assert_eq!(delve(&registry, world).path.mobs.len(), 24);
        let room0 = living(&registry, world, 0, 0);
        assert_eq!(room0.len(), 2);
        let told = kill(&mut registry, world, room0[0], now);
        let told = to(&told, 1);
        assert!(
            !told
                .iter()
                .any(|event| matches!(event, WorldEvent::BlocksChanged(_)))
        );
        assert!(changes(&told).iter().any(|change| matches!(change,
            ServiceChange::SpawnsChanged { rows, .. } if rows.len() == 1 && rows[0].0 == 0)));
        let told = kill(&mut registry, world, room0[1], now);
        let told = to(&told, 1);
        let hit = position(
            &told,
            |event| matches!(event, WorldEvent::MobHit { mob, died: true, .. } if *mob == room0[1]),
        );
        let strike = position(&told, |event| strike_at(event, [20, Y, 30]));
        let service = position(&told, |event| {
            matches!(event, WorldEvent::Delve(DelveEvent::Service(delta))
                if delta.changes.iter().any(|change| matches!(change, ServiceChange::Rooms(rooms)
                    if rooms.rooms[0].cleared && !rooms.rooms[1].cleared)))
        });
        assert!(hit < strike && strike < service, "{told:#?}");
        let state = delve(&registry, world).service().state();
        assert_eq!(state.scalars.rooms_cleared, 1);
        assert!(!met(&mut registry, world, 0));
        // A member gone without a death (an admin's despawn) leaves its room all the same.
        let room1 = living(&registry, world, 0, 1);
        let instance = registry.instance_mut(world).unwrap();
        let _ = instance.sim.take_away(vec![room1[0]], now);
        let _ = registry.tick(now);
        assert_eq!(living(&registry, world, 0, 1), room1[1..]);
        for &mob in &room1[1..] {
            let _ = kill(&mut registry, world, mob, now);
        }
        let state = delve(&registry, world).service().state();
        assert_eq!(state.scalars.rooms_cleared, 2);
        assert!(met(&mut registry, world, 0));

        // Npckills, tier 1: three of the tier's crabs at a target of 3.
        let second = plan(1, Objective::NpcKills { f1: 0.5, target: 3 }, types());
        let instance = registry.instance_mut(world).unwrap();
        let _ = begin(instance, &second, &ground(1), now);
        let _ = run(&mut registry, &mut now, 80);
        let rows = |registry: &Registry| {
            let state = delve(registry, world).service().state();
            let killed = state.spawns[13..26].iter().map(|row| row.killed);
            killed.collect::<Vec<_>>()
        };
        let room0 = living(&registry, world, 1, 0);
        let room4 = living(&registry, world, 1, 4);
        // A clone of room 4's crab, `nokillcredit`, credits nothing and holds no room.
        let instance = registry.instance_mut(world).unwrap();
        let birth = Birth::path(&DelveData::builtin().plan, &second, 4).unwrap();
        let (clone, _) = births::spawn(
            instance,
            &birth,
            [852.0, 32.0, 40.0],
            0.0,
            SpawnForm::Asset,
            now,
        );
        let mind = instance.sim.ents.brain.get_mut(&clone).unwrap();
        mind.view
            .tags
            .push(super::super::rooms::NO_KILL_CREDIT.to_owned());
        super::super::rooms::join(instance, clone, 1, 4, &birth.prefab);
        assert_eq!(living(&registry, world, 1, 4), room4);
        for mob in [room4[0], clone] {
            let _ = kill(&mut registry, world, mob, now);
        }
        assert_eq!(rows(&registry)[..5], [1, 0, 0, 0, 0]);
        assert!(!met(&mut registry, world, 1));
        for mob in room0 {
            let _ = kill(&mut registry, world, mob, now);
        }
        assert_eq!(rows(&registry)[..5], [2, 0, 0, 0, 1]);
        assert!(met(&mut registry, world, 1));
        let rooms = &delve(&registry, world).path.tiers[&1].rooms;
        assert!(rooms[0].cleared && !rooms[4].cleared);

        // Monoliths, tier 2.
        let third = plan(2, Objective::Monoliths, types());
        let instance = registry.instance_mut(world).unwrap();
        let _ = begin(instance, &third, &ground(2), now);
        let want = Requirement::set_all(vec![Requirement::monoliths(), crowd.clone()]);
        let state = delve(&registry, world).service().state();
        assert_eq!(state.requirement.as_ref(), Some(&want));
        assert_eq!(state.scalars.monoliths_left, 4);
        // Alice alone near the rooms, whom each pack takes.
        let x0 = 2.0 * 832.0;
        put(&mut registry, world, ALICE, [x0 + 50.0, 32.0, 30.0]);
        put(&mut registry, world, BOB, [x0 + 50.0, 32.0, 600.0]);
        put(&mut registry, world, CAROL, [x0 + 50.0, 32.0, 600.0]);
        let _ = run(&mut registry, &mut now, 1_200);
        let tier = &delve(&registry, world).path.tiers[&2];
        let monoliths: Vec<(usize, EntityId)> = (tier.rooms.iter().enumerate())
            .filter_map(|(k, room)| Some((k, room.monolith?)))
            .collect();
        assert_eq!(
            monoliths.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
            [2, 5, 8, 11]
        );
        assert!(
            monoliths
                .iter()
                .all(|&(k, _)| tier.rooms[k].living.is_empty())
        );
        for (left, &(k, monolith)) in (0..4).rev().zip(&monoliths) {
            let instance = registry.instance_mut(world).unwrap();
            let used = hooks::interacted(instance, ALICE, monolith, 3, now).unwrap();
            assert!(used.is_empty());
            // Tick by tick to the reply's frame, 85-129 ms on.
            let used_at = now;
            let spawned = |told: &[Outgoing]| {
                to(told, 1)
                    .iter()
                    .any(|event| matches!(event, WorldEvent::MobSpawned(_)))
            };
            let mut woke = run(&mut registry, &mut now, 40);
            while !spawned(&woke) {
                assert!(now < used_at + Duration::from_millis(170));
                woke = run(&mut registry, &mut now, 40);
            }
            assert!(now >= used_at + Duration::from_millis(85));
            let told = to(&woke, 1);
            let pack = living(&registry, world, 2, k);
            assert_eq!(pack.len(), 2);
            let frame: Vec<&WorldEvent> = (told.iter().copied())
                .filter(|event| match event {
                    WorldEvent::MobSpawned(view) => pack.contains(&view.entity),
                    WorldEvent::MobActivated { mob, .. } => pack.contains(mob),
                    WorldEvent::Delve(DelveEvent::DeviceUpdate { entity, .. }) => {
                        *entity == monolith
                    }
                    _ => false,
                })
                .collect();
            let beam = vec![
                Part::Path(PathPart::Monolith {
                    done: true,
                    keys: None,
                }),
                Part::Path(PathPart::Beam(String::new())),
            ];
            assert!(
                matches!(frame.as_slice(), [
                    WorldEvent::MobSpawned(a),
                    WorldEvent::MobSpawned(b),
                    WorldEvent::MobActivated { mob: c, fighting: false },
                    WorldEvent::MobActivated { mob: d, fighting: false },
                    WorldEvent::Delve(DelveEvent::DeviceUpdate { parts, .. }),
                ] if [a.entity, b.entity] == [*c, *d] && *parts == beam),
                "{frame:#?}"
            );
            let next = run(&mut registry, &mut now, 40);
            let alice = registry.instance(world).unwrap().sim.players[&ALICE].entity;
            for &mob in &pack {
                assert!(to(&next, 1).iter().any(|event| matches!(event,
                    WorldEvent::MobState { mob: m, state: MobState::Chase { target } }
                        if *m == mob && *target == alice)));
            }
            let place = registry
                .instance(world)
                .unwrap()
                .sim
                .ents
                .place
                .get(&monolith);
            let at = place.unwrap().at;
            let mut told = Vec::new();
            for mob in pack {
                told.extend(kill(&mut registry, world, mob, now));
            }
            let cell = crate::delves::ground::chevrons::strike_cell(at);
            assert!(to(&told, 1).iter().any(|event| strike_at(event, cell)));
            let state = delve(&registry, world).service().state();
            assert_eq!(state.scalars.monoliths_left, left);
            assert_eq!(met(&mut registry, world, 2), left == 0);
        }

        // KillMiniBoss, tier 3: room 0 holds the mini boss alone.
        let mut types = types();
        types[0] = PathType {
            mini_boss: true,
            ..kind("trog_ape", 1)
        };
        let label = "$DelvePathCreature_TrogApe".to_owned();
        let objective = Objective::KillMiniBoss {
            prefab: types[0].prefab(),
            label,
        };
        let fourth = plan(3, objective, types);
        let instance = registry.instance_mut(world).unwrap();
        let _ = begin(instance, &fourth, &ground(3), now);
        let boss = living(&registry, world, 3, 0);
        assert_eq!(boss.len(), 1);
        assert!(!met(&mut registry, world, 3));
        let _ = kill(&mut registry, world, boss[0], now);
        let state = delve(&registry, world).service().state();
        assert_eq!(
            (state.spawns[39].killed, state.scalars.rooms_cleared),
            (1, 1)
        );
        assert!(met(&mut registry, world, 3));

        // The crowd of tier 3, P at x0 + (50, 32, 80): bob 33.4 out, carol 33.6 out, alice dead
        // in reach after.
        let p = [3.0 * 832.0 + 50.0, 32.0, 80.0];
        put(&mut registry, world, ALICE, [p[0], p[1], p[2] - 200.0]);
        put(&mut registry, world, BOB, [p[0] + 33.4, p[1], p[2]]);
        put(&mut registry, world, CAROL, [p[0], p[1] + 33.6, p[2]]);
        let instance = registry.instance_mut(world).unwrap();
        assert!(!crate::delves::crowd::met(instance, 3, now));
        let beat = instance.delve().unwrap().path.next_beat.unwrap();
        assert!(heartbeat(instance, beat));
        let counted = |instance: &Instance| {
            let crowd = &instance.delve().unwrap().path.tiers[&3].crowd;
            crowd.counted.iter().copied().collect::<Vec<_>>()
        };
        assert_eq!(counted(instance), [BOB]);
        assert!(crate::delves::crowd::met(instance, 3, beat));
        assert!(path_met(instance, 3, beat));
        // Bob dies out of reach; he stays counted.
        let bob = instance.sim.players.get_mut(&BOB).unwrap();
        bob.position = Position::new(p[0] + 300.0, p[1], p[2]);
        bob.death = Some(crate::instance::Death::at(beat));
        let next = beat + Duration::from_secs(2);
        assert!(heartbeat(instance, next));
        assert_eq!(counted(instance), [BOB]);
        assert!(crate::delves::crowd::within([p[0], p[1], p[2] + 33.4], p));
        assert!(!crate::delves::crowd::within([p[0], p[1], p[2] + 33.6], p));
    }

    /// The checkpoint and presence (plan D3a test 2):
    /// - the checkpoint's woken first send: 0x3BC {f0 false, f1 false} and the Text key, then its
    ///   restore to that client, {f1 true} and `_Inactive`;
    /// - a use before any clear: `$DelveCheckpoint_NotSet` as a system LOC to the user alone;
    /// - the tier's first clear activates it 0.24-1.25 s on: {f0 true} and `_Active`;
    /// - a use after clears: the next frame `TeleportTo` the highest cleared room's tag-15 cell +
    ///   (0.5, 0, 0.5) facing π/2, the player moved there;
    /// - presence: no stamp for half a block, a stamp on the heartbeat after a block's move; a
    ///   teleport within the tier keeps it; a death adds its time to f1, the heartbeat after the
    ///   next FinishTeleport stamps anew; postpath stamps T.f1 + 16; bossphase does not.
    #[test]
    fn the_checkpoint_takes_players_back_and_presence_stamps_on_heartbeats() {
        let (_store, mut registry, world) = world();
        let mut now = Instant::now();
        // Everyone away until the tier's columns sleep.
        for session in [ALICE, BOB, CAROL] {
            put(&mut registry, world, session, [400.0, 32.0, 600.0]);
        }
        let _ = run(&mut registry, &mut now, 6_000);
        let first = plan(0, Objective::Checkpoints(5), types());
        let instance = registry.instance_mut(world).unwrap();
        let _ = begin(instance, &first, &ground(0), now);
        put(&mut registry, world, ALICE, [40.0, 32.0, 24.0]);
        let checkpoint = delve(&registry, world).path.tiers[&0].checkpoint.unwrap();
        let place = registry
            .instance(world)
            .unwrap()
            .sim
            .ents
            .place
            .get(&checkpoint);
        assert_eq!(place.unwrap().at, [46.5, 32.0, 20.5]);
        let data = &DelveData::builtin().path.checkpoint;
        let sign = |title: bool, text: &str| {
            Part::Path(PathPart::Sign {
                title: title.then(|| data.title.clone()),
                text: text.to_owned(),
            })
        };
        let state = |active, ticked| Part::Path(PathPart::Checkpoint { active, ticked });

        // Alice's teleport in: its awake send as her arrival column's, woken, then its restore.
        let instance = registry.instance_mut(world).unwrap();
        let mut told = hooks::teleported(instance, ALICE, now);
        told.extend(run(&mut registry, &mut now, 2_600));
        let told = to(&told, 1);
        let sends: Vec<&Vec<Part>> = (told.iter())
            .filter_map(|event| match event {
                WorldEvent::Delve(DelveEvent::Spawn { entity, record, .. })
                    if *entity == checkpoint =>
                {
                    Some(&record.parts)
                }
                WorldEvent::Delve(DelveEvent::DeviceUpdate { entity, parts })
                    if *entity == checkpoint =>
                {
                    Some(parts)
                }
                _ => None,
            })
            .collect();
        assert_eq!(sends.len(), 2, "{sends:#?}");
        let awake = Part::Path(PathPart::Animation(4));
        let woken = [
            state(Some(false), Some(false)),
            awake,
            sign(true, &data.text),
        ];
        assert_eq!(sends[0][1..], woken);
        assert_eq!(
            *sends[1],
            [state(None, Some(true)), sign(false, &data.inactive)]
        );

        // A use before any clear.
        let instance = registry.instance_mut(world).unwrap();
        let used = hooks::interacted(instance, ALICE, checkpoint, 4, now).unwrap();
        let refused = WorldEvent::Delve(DelveEvent::Loc {
            key: "$DelveCheckpoint_NotSet".to_owned(),
            f0: -65536,
            args: Vec::new(),
        });
        assert_eq!(used, [Outgoing::new(ALICE, refused)]);

        // Rooms 0 and 1 cleared: the checkpoint activates.
        for k in [0, 1] {
            for mob in living(&registry, world, 0, k) {
                let _ = kill(&mut registry, world, mob, now);
            }
        }
        let quiet = run(&mut registry, &mut now, 200);
        let active = [state(Some(true), None), sign(false, &data.active)];
        let activated = |told: &[Outgoing]| {
            to(told, 1).iter().any(|event| {
                matches!(event,
                WorldEvent::Delve(DelveEvent::DeviceUpdate { entity, parts })
                    if *entity == checkpoint && *parts == active)
            })
        };
        assert!(!activated(&quiet));
        assert!(activated(&run(&mut registry, &mut now, 1_100)));

        // A use after them: the next frame takes alice to room 1's point.
        let instance = registry.instance_mut(world).unwrap();
        let used = hooks::interacted(instance, ALICE, checkpoint, 5, now).unwrap();
        assert!(used.is_empty());
        let next = run(&mut registry, &mut now, 40);
        let alice = registry.instance(world).unwrap().sim.players[&ALICE].entity;
        let arrive = [26.5, 32.0, 30.5];
        let teleport = WorldEvent::Delve(DelveEvent::Net {
            entity: alice,
            part: Part::Path(PathPart::TeleportTo {
                at: arrive,
                yaw: std::f32::consts::FRAC_PI_2,
            }),
        });
        assert!(next.contains(&Outgoing::new(ALICE, teleport)), "{next:#?}");
        let player = &registry.instance(world).unwrap().sim.players[&ALICE];
        assert_eq!(player.position.to_array(), arrive);

        // Presence on tier 0's record: bob, never stamped, from where he stands now.
        let instance = registry.instance_mut(world).unwrap();
        super::super::presence::joined(instance, BOB);
        let bob = instance.sim.players[&BOB].entity;
        let pd = |instance: &Instance| {
            let record = &instance.delve().unwrap().service().state().tiers[0];
            record.player(bob).cloned().unwrap()
        };
        let beat = |instance: &mut Instance| {
            let at = instance.delve().unwrap().path.next_beat.unwrap();
            assert!(heartbeat(instance, at));
            at
        };
        let ms = |instance: &Instance, at| unix_ms(instance.delve().unwrap(), at);
        let step = |instance: &mut Instance, by: f32| {
            let player = instance.sim.players.get_mut(&BOB).unwrap();
            let from = player.position.to_array();
            player.position = Position::new(from[0] + by, from[1], from[2]);
            hooks::moved(instance, BOB, Some(from), now)
        };
        assert_eq!(pd(instance).entered_ms, 0);
        let _ = step(instance, 0.5);
        let _ = beat(instance);
        assert_eq!(pd(instance).entered_ms, 0);
        let _ = step(instance, 0.6);
        let stamped = beat(instance);
        let stamp = ms(instance, stamped);
        assert_eq!(
            (pd(instance).entered_ms, pd(instance).presence_ms),
            (stamp, 0)
        );
        let _ = hooks::teleported(instance, BOB, stamped);
        let _ = beat(instance);
        assert_eq!(pd(instance).entered_ms, stamp);
        let died = stamped + Duration::from_secs(5);
        let _ = hooks::on_player_death(instance, BOB, arrive, died);
        let gone = ms(instance, died) - stamp;
        assert_eq!(
            (pd(instance).entered_ms, pd(instance).presence_ms),
            (0, gone)
        );
        let _ = hooks::teleported(instance, BOB, died);
        let back = beat(instance);
        assert_eq!(pd(instance).entered_ms, ms(instance, back));
        let record = instance.delve().unwrap().service().state().tiers[0].clone();
        let share = super::super::presence::share(&record, &pd(instance), ms(instance, back));
        let span = ms(instance, back) - record.path_start_ms;
        assert!((share - gone as f64 / span as f64).abs() < 1e-9);
        let end = ms(instance, back) + 500;
        let delve = instance.delve.as_mut().unwrap();
        delve.service_mut().state_mut().tiers[0].path_end_ms = end;
        let _ = hooks::on_postpath(instance, 0, back);
        assert_eq!(
            (pd(instance).entered_ms, pd(instance).presence_ms),
            (end + 16, 0)
        );
        let _ = hooks::on_bossphase(instance, 0, back);
        assert_eq!(pd(instance).entered_ms, end + 16);
    }
}

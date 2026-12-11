//! The lair: first sight, controller, triggers, postpath, bossphase and boss death (D3b; plan D3b,
//! gap-1-2 §6-8, gap-1-3 §3, gap-2-6 §4.3). data/delves/lair.yaml holds its numbers.
//!
//! - **Lazy lair.** Each tier's start stands its quest controller (a kind-39 entity of no prefab)
//!   at P and trigger #1 at P + (0.5, 0, 0.5) facing 180° (`stand`); the column view sends them
//!   with their parts ([`view_parts`]). The controller's first send writes T.f5 once
//!   (`first_sent`) and retires trigger #1 0.16-1.17 s later: its 0x02 f24 1 and the
//!   controller's 0xEE s0 f2 INT_MAX ×3 in one frame, its removal in the next.
//! - **Postpath** ([`postpath`], on the heartbeat that finds X and the crowd met): `#INFO
//!   $Delve_GetToTheSkullPile`, T.f1 then the postpath hook, the respawn blob, the 0x3AC update
//!   (f3, T.f8, f9, f16, f14, f4), the controller's 0xC0 f20 false. Trigger #2 follows
//!   0.025-1.59 s later at the first free cell around the controller's, with its 0x166 link and
//!   the controller's 0xEE s0 f2.
//! - **Bossphase** (`interact` 78-119 ms or `hit` 138-203 ms after the use or hit on trigger
//!   #2): the boss's asset spawn at P, its `noloot` tag, the world health list, trigger #2's 0x0A
//!   f11 0 and 0xCE f2, the 0x3AC update, the controller's 0xEE start; 0xEE s1 f3 false
//!   0.29-1.29 s later or in the kill frame.
//! - **Boss death** (`died`): the ring's spawns by the tier's outcome ([`Outcome`]), the
//!   boss-death hook, `#INFO $Quest_Complete`, `QuestRewardsGranted`, the quest service's entry,
//!   the 0x3AC update (no f4/f14), trigger #2's f24 1, the controller's 0xC0 f12 and 0xEE end;
//!   trigger #2 gone 31-39 ms later, the boss and the world health list 71-79 ms later, the next
//!   tier's record 0.11-1.21 s later ([`super::record`]).
//! - A tier whose deadline passed ([`super::timers`]) ends `interphasepostbossstopped` with the
//!   cannot-advance sign and NPC in the station's and discovery NPC's spots; the depth cap's too,
//!   with the station at f9 4 and no sign or NPC (D4).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::DelveData;
use super::births::{self, Birth};
use super::devices::{DelveDevice, DeviceKind, DeviceState};
use super::events::{CommonPart, DelveEvent, Part};
use super::later::What;
use super::path;
use super::plan::{self, TierPlan};
use super::rating::{self, RatingData};
use super::service::Requirement;
use super::types::{SpawnForm, SpawnRecord};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::Instance;
use crate::{Block, BlockPos};

/// The lair's components and net events on the wire, each encoded by trvd's
/// `protocol::delves::lair`.
#[derive(Debug, Clone, PartialEq)]
pub enum LairPart {
    /// 0xC0 QuestController whole, the controller's sends.
    Quest(Box<QuestView>),
    /// 0xC0 in part: f12 (its quest done) and f20 (its path running), those given.
    QuestFlags {
        /// f12.
        done: Option<bool>,
        /// f20.
        running: Option<bool>,
    },
    /// 0xEE AssaultQuest whole, the controller's sends.
    Assault(Box<AssaultView>),
    /// 0xEE in part.
    AssaultChange(AssaultChange),
    /// 0x02 {f22 1.0, f23 −1, f24 `dead` 1 or 0, f25 0}: a trigger's full sends (OBSERVED).
    TriggerHealth {
        /// Whether it is spent (f24 1).
        dead: bool,
    },
    /// 0x166 s1 f0: the controller a trigger names (OBSERVED).
    Link(EntityId),
    /// 0xD4 f1's element `count − 1` of `count`: a tag appended (the boss's `noloot`).
    TagAppended {
        /// The vector's count after it.
        count: u64,
        /// The tag.
        tag: String,
    },
    /// 0x0A f11, the collision mask.
    Mask(i64),
    /// 0xCE f2 (a used trigger's, OBSERVED; meaning UNKNOWN).
    Hidden(bool),
    /// The net event `QuestRewardsGranted` on the controller at this point.
    Rewards([f32; 3]),
    /// The net event `OnDailyReset` on an armor forge (its store's, 0x218; D10).
    DailyReset,
    /// The world quest service's 0xC6 f6 entry of the controller {f0 `cell`, f1 `shape`}, `count`
    /// entries after it (trvd's host finds the service).
    Done {
        /// f0.
        cell: [i32; 3],
        /// f1.
        shape: i64,
        /// The map's size after it.
        count: usize,
    },
}

/// What a controller's 0xC0 holds (gap-1-2 §6.1).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QuestView {
    /// f9 f0 and f1: the 64-aligned block holding P.
    pub region: ([i32; 3], [i32; 3]),
    /// f9 f2, and f4's one element.
    pub shape: i64,
    /// f9 f3, P.
    pub point: [f32; 3],
    /// f9 f5.
    pub uuid: String,
    /// f10.
    pub f10: i64,
    /// f15 and f16.
    pub poi: String,
    /// f21, `delve_boss_<boss>`.
    pub quest: String,
    /// f12.
    pub done: bool,
    /// f20.
    pub running: bool,
    /// The awake form's f13 false (D9).
    pub awake: bool,
}

/// What a controller's 0xEE holds (gap-1-2 §6.1-6.2).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AssaultView {
    /// s0 f0, the triggers' prefab.
    pub trigger: String,
    /// s0 f2, the live trigger's cell; `None` for INT_MAX ×3.
    pub cell: Option<[i32; 3]>,
    /// s0 f4, f5 and f6 once the fight began: the world clock, a unit direction, the mask.
    pub started: Option<(f64, [f32; 3], i64)>,
    /// s1 f0's one wave: the boss's prefab.
    pub boss: String,
    /// s1 f1, the wave: −1 before and after, 0 during.
    pub wave: i64,
    /// s1 f2.
    pub radius: f32,
    /// s1 f3.
    pub waiting: bool,
    /// s1 f7, f8 (the boss's name) and f9.
    pub texts: [String; 3],
    /// s1 f11 `{0: [(mob, died)]}`.
    pub statuses: Vec<(EntityId, bool)>,
    /// s1 f12.
    pub f12: i64,
}

/// A change of a controller's 0xEE.
#[derive(Debug, Clone, PartialEq)]
pub enum AssaultChange {
    /// s0 f2: the live trigger's cell, `None` for INT_MAX ×3.
    Cell(Option<[i32; 3]>),
    /// The fight began: s0 {f4 `at`, f5 `toward`, f6 `mask`}, s1 {f1 0, f11 `{0: [boss]}`}.
    Started {
        /// The world clock.
        at: f64,
        /// A unit direction.
        toward: [f32; 3],
        /// The trigger's mask.
        mask: i64,
        /// The boss.
        boss: EntityId,
    },
    /// s1 f3 false.
    Fighting,
    /// The boss died: s0 f2 INT_MAX ×3, s1 f1 −1, s1 f11 `{0: {f0: {0: {f1 true}}}}`; s1 f3 false
    /// too when it was still true.
    Ended {
        /// Whether s1 f3 goes false in it.
        fighting: bool,
    },
}

/// The quest controller's state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ControllerState {
    /// Its 0xC0.
    pub quest: Box<QuestView>,
    /// Its 0xEE.
    pub assault: Box<AssaultView>,
    /// Its 0xD4 f1: the boss's tags (gap-1-2 §6.1).
    pub tags: Vec<String>,
}

/// A trigger's state, #1's and #2's.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TriggerState {
    /// The controller it names.
    pub controller: Option<EntityId>,
    /// Whether it began the fight (#2) or was retired (#1).
    pub spent: bool,
}

/// Where a tier's lair is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LairPhase {
    /// Its path runs.
    #[default]
    Path,
    /// Its path is done; trigger #2 waits.
    PostPath,
    /// Trigger #2 was used; the boss is due.
    Activating,
    /// The boss fights.
    Boss,
    /// The boss is dead.
    Done,
}

/// How a tier ends at its boss's death: the set of spawns it stands (lair.yaml `sets`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// `interphasepostbosscontinue`.
    Continue,
    /// A vault tier's.
    Vault,
    /// `interphasepostbossstopped`: a deadline passed.
    Timeout,
    /// The depth cap: the continue set, the station D4's state 4.
    Cap,
}

/// One tier's lair.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TierLair {
    /// P.
    pub(crate) point: [f32; 3],
    /// Its controller.
    pub(crate) controller: Option<EntityId>,
    /// Trigger #1.
    pub(crate) first: Option<EntityId>,
    /// Trigger #2.
    pub(crate) second: Option<EntityId>,
    /// The boss.
    pub(crate) boss: Option<EntityId>,
    /// Its phase.
    pub(crate) phase: LairPhase,
    /// Whether a deadline passed in it.
    pub(crate) late: bool,
    /// Whether 0xEE s1 f3 is still true after the fight began.
    pub(crate) waiting: bool,
    /// Whether its controller was sent yet.
    pub(crate) sighted: bool,
    /// Where the ready station (or the sign) stands, which the portal takes (D4).
    pub(crate) station: Option<[f32; 3]>,
}

/// What a delve keeps of its lairs (the `lair` field of [`super::Delve`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LairState {
    /// Each started tier's lair.
    pub(crate) tiers: BTreeMap<u32, TierLair>,
    /// What the heartbeat writes of f4 and f14 ([`super::timers`]).
    pub(crate) track: Option<super::timers::Track>,
    /// The quests ended in the world, the quest service's f6 entries.
    pub(crate) ended: usize,
    /// The tiers whose controller was first sent since the last tick.
    pub(crate) sighted: Vec<u32>,
}

/// A delayed step of the lair.
#[derive(Debug, Clone, PartialEq)]
pub enum LairStep {
    /// Tier `n`'s trigger #1 retires.
    Retire(u32),
    /// The device goes.
    Leave(EntityId),
    /// Tier `n`'s trigger #2 stands.
    Second(u32),
    /// Tier `n`'s boss fight begins, `session`'s player its starter.
    Bossphase(u32, Option<SessionId>),
    /// Tier `n`'s 0xEE s1 f3 false.
    Fighting(u32),
    /// The dead boss goes and the world health list is told.
    BossGone(EntityId),
    /// Tier `n`'s next record.
    Record(u32),
    /// The armor forge's `OnDailyReset` (D10).
    ForgeReset(EntityId),
}

// the data

/// data/delves/lair.yaml (D3b). Its file holds each value's source.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct LairData {
    pub src: String,
    pub controller: ControllerData,
    pub triggers: TriggerData,
    pub delays: Delays,
    pub lines: Lines,
    pub rewards_offset: [f32; 3],
    pub done_shape: i64,
    pub sets: Sets,
    pub props: BTreeMap<String, PropRow>,
    pub ring: RingData,
    pub trophy_prefix: String,
    pub trophies: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct ControllerData {
    pub region: i32,
    pub shape: i64,
    pub f10: i64,
    pub poi: String,
    pub radius: f32,
    pub f12: i64,
    pub activate: String,
    pub out_of_range: String,
    pub boss_tag: String,
    pub name_prefix: String,
    pub mask: i64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct TriggerData {
    pub first_offset: [f32; 3],
    pub first_yaw: f32,
    pub search: Vec<[i32; 3]>,
    pub cell_offset: [f32; 3],
    pub health: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Delays {
    pub retire: [u64; 2],
    pub trigger2: [u64; 2],
    pub use_reply: [u64; 2],
    pub hit_reply: [u64; 2],
    pub s1f3_false: [u64; 2],
    pub record: [u64; 2],
    pub leave2: [u64; 2],
    pub leave_boss: [u64; 2],
    pub forge_reset: [u64; 2],
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Lines {
    pub postpath: String,
    pub complete: String,
    pub challenge_mode: i64,
    pub late_on_path: String,
    pub late_in_lair: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct Sets {
    pub r#continue: Vec<String>,
    pub vault: Vec<String>,
    pub stopped_timeout: Vec<String>,
    pub stopped_cap: Vec<String>,
}

impl Sets {
    /// The set of `outcome`.
    #[must_use]
    pub fn of(&self, outcome: Outcome) -> &[String] {
        match outcome {
            Outcome::Continue => &self.r#continue,
            Outcome::Vault => &self.vault,
            Outcome::Timeout => &self.stopped_timeout,
            Outcome::Cap => &self.stopped_cap,
        }
    }
}

/// A boss-death prop: a device or an NPC, its ring and its yaw in degrees.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct PropRow {
    #[serde(default)]
    pub device: Option<PropDevice>,
    #[serde(default)]
    pub npc: Option<String>,
    #[serde(default)]
    pub prefab: Option<String>,
    pub ring: Ring,
    #[serde(default)]
    pub yaw: Option<f32>,
}

/// A boss-death device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum PropDevice {
    Chest,
    HeavyChest,
    ShadowChest,
    Armorforge,
    Station,
    Sign,
    Deconstructor,
    StorageChest,
    Shadowkey,
}

impl PropDevice {
    /// Its device kind.
    #[must_use]
    pub const fn kind(self) -> DeviceKind {
        match self {
            Self::Chest => DeviceKind::Chest { heavy: false },
            Self::HeavyChest => DeviceKind::Chest { heavy: true },
            Self::ShadowChest => DeviceKind::ShadowChest,
            Self::Armorforge => DeviceKind::Armorforge,
            Self::Station => DeviceKind::Station,
            Self::Sign => DeviceKind::CannotAdvanceSign,
            Self::Deconstructor => DeviceKind::Deconstructor,
            Self::StorageChest => DeviceKind::PersonalChest,
            Self::Shadowkey => DeviceKind::ShadowkeyStation,
        }
    }
}

/// Which ring a prop stands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum Ring {
    Centre,
    Ring1,
    Deconstructor,
    Ring2,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub struct RingData {
    pub centre: [f32; 3],
    pub ring1: [f32; 2],
    pub deconstructor: [f32; 2],
    pub ring2: [f32; 2],
    pub step: f32,
    pub apart: f32,
}

impl RingData {
    /// The radii of `ring`; `None` for the centre.
    #[must_use]
    pub fn radii(&self, ring: Ring) -> Option<[f32; 2]> {
        match ring {
            Ring::Centre => None,
            Ring::Ring1 => Some(self.ring1),
            Ring::Deconstructor => Some(self.deconstructor),
            Ring::Ring2 => Some(self.ring2),
        }
    }
}

fn data() -> &'static LairData {
    &DelveData::builtin().lair
}

// the lazy lair

/// Tier `n`'s lair stands at its start, at `now`: its controller at P and trigger #1 beside it
/// facing 180° (module docs); the heartbeat stops tracking f4 and f14. Nothing before the path
/// knows P.
pub(crate) fn stand(instance: &mut Instance, n: u32) {
    let lair = data();
    let plan_data = &DelveData::builtin().plan;
    if let Some(delve) = instance.delve.as_mut() {
        delve.lair.track = None;
    }
    let Some(plan) = plan::plan_of(instance, n) else {
        return;
    };
    let point = instance.delve().and_then(|delve| delve.path.tiers.get(&n));
    let Some(point) = point.map(|tier| tier.lair) else {
        return;
    };
    let seed = instance.delve().map_or(0, |delve| delve.plans.run().seed);
    let birth = Birth::boss(plan_data, &plan);
    let content = std::sync::Arc::clone(instance.content());
    let prefab = content.prefabs.get(&birth.prefab);
    let numbers = births::numbers(plan_data, &content.data, prefab, &birth);
    let tags = controller_tags(plan_data, &births::tags(plan_data, &birth, &numbers));
    let name = (prefab.and_then(|prefab| prefab.name.clone()))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| {
            let tail = plan.boss_prefab.replace('/', "_");
            format!("{}{tail}", lair.controller.name_prefix)
        });
    let size = lair.controller.region;
    let low = point.map(|v| (v.floor() as i32).div_euclid(size) * size);
    let first_at = add(point, lair.triggers.first_offset);
    let first_cell = first_at.map(|v| v.floor() as i32);
    let trigger = DeviceKind::Trigger1.prefab().unwrap_or_default();
    let quest = QuestView {
        region: (low, low.map(|v| v + size)),
        shape: lair.controller.shape,
        point,
        uuid: uuid(path::draw(seed, &[u64::from(n), 0x1a1])),
        f10: lair.controller.f10,
        poi: lair.controller.poi.clone(),
        quest: plan.lair_entry().to_lowercase(),
        done: false,
        running: true,
        awake: false,
    };
    let assault = AssaultView {
        trigger: trigger.to_owned(),
        cell: Some(first_cell),
        started: None,
        boss: wave_prefab(&plan),
        wave: -1,
        radius: lair.controller.radius,
        waiting: true,
        texts: [
            lair.controller.activate.clone(),
            name,
            lair.controller.out_of_range.clone(),
        ],
        statuses: Vec::new(),
        f12: lair.controller.f12,
    };
    let state = ControllerState {
        quest: Box::new(quest),
        assault: Box::new(assault),
        tags,
    };
    let device = DelveDevice::new(DeviceKind::Controller, "", n);
    let controller = path::place(instance, device, DeviceState::Controller(state), point);
    let device = DelveDevice::new(DeviceKind::Trigger1, trigger, n).facing(lair.triggers.first_yaw);
    let linked = TriggerState {
        controller: Some(controller),
        spent: false,
    };
    let first = path::place(instance, device, DeviceState::Trigger1(linked), first_at);
    if let Some(delve) = instance.delve.as_mut() {
        let tier = TierLair {
            point,
            controller: Some(controller),
            first: Some(first),
            ..TierLair::default()
        };
        delve.lair.tiers.insert(n, tier);
    }
}

/// The controller's 0xD4 f1 of the boss's `tags`: up to its room tag, `delveBoss` after
/// `delveLairBoss<L>` (OBSERVED conn 6 fr 4648 and fr 13324).
fn controller_tags(data: &plan::PlanData, tags: &[String]) -> Vec<String> {
    let names = &data.tags;
    let mut tags = tags.to_vec();
    if let Some(at) = tags.iter().position(|tag| tag.starts_with(&names.room)) {
        tags.truncate(at + 1);
    }
    let lair_boss = tags
        .iter()
        .position(|tag| tag.starts_with(&names.lair_boss));
    tags.insert(lair_boss.map_or(0, |at| at + 1), data_boss_tag());
    tags
}

fn data_boss_tag() -> String {
    data().controller.boss_tag.clone()
}

/// The boss's prefab as 0xEE's wave names it: the tier data's case where its id is its prefab
/// (OBSERVED `saurianSwamp_…`), else its prefab path.
fn wave_prefab(plan: &TierPlan) -> String {
    let tail = if plan.boss.eq_ignore_ascii_case(&plan.boss_prefab) {
        &plan.boss
    } else {
        &plan.boss_prefab
    };
    format!("npc/delve/boss/{tail}")
}

/// A UUID's 36 characters of `draw` (ours: the official one is per quest, its source UNKNOWN).
fn uuid(draw: u64) -> String {
    let other = path::draw(draw.cast_signed(), &[1]);
    let hex = format!("{draw:016x}{other:016x}");
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// The tier of the lair device `id`, with its lair.
fn tier_of(instance: &Instance, id: EntityId) -> Option<u32> {
    let (_, tier) = path::device_of(instance, id)?;
    let lair = instance.delve()?.lair.tiers.get(&tier)?;
    [lair.controller, lair.first, lair.second]
        .contains(&Some(id))
        .then_some(tier)
}

fn tier_mut(instance: &mut Instance, n: u32) -> Option<&mut TierLair> {
    instance.delve.as_mut()?.lair.tiers.get_mut(&n)
}

fn controller_mut(instance: &mut Instance, id: EntityId) -> Option<&mut ControllerState> {
    match &mut instance.sim.ents.device.get_mut(&id)?.state {
        DeviceState::Controller(state) => Some(state),
        _ => None,
    }
}

fn trigger_mut(instance: &mut Instance, id: EntityId) -> Option<&mut TriggerState> {
    match &mut instance.sim.ents.device.get_mut(&id)?.state {
        DeviceState::Trigger1(state) | DeviceState::Trigger2(state) => Some(state),
        _ => None,
    }
}

/// The device `entity` went to `session`'s client for the first time: a controller's first send
/// writes T.f5 once (never on re-sends) and its trigger #1's retirement waits on the next tick
/// ([`settle`]).
pub(crate) fn first_sent(instance: &mut Instance, entity: EntityId, session: SessionId) {
    let _ = session;
    let Some(n) = tier_of(instance, entity) else {
        return;
    };
    let Some(delve) = instance.delve.as_mut() else {
        return;
    };
    let Some(tier) = delve.lair.tiers.get_mut(&n) else {
        return;
    };
    if tier.controller != Some(entity) || tier.sighted {
        return;
    }
    tier.sighted = true;
    delve.lair.sighted.push(n);
    let state = delve.service_mut().state_mut();
    if let Some(record) = state.tiers.get_mut(n as usize) {
        record.entity = entity.0.cast_signed();
    }
}

/// Every tick at `now`: the retirements of the triggers #1 whose controllers were first sent
/// since the last; those tiers.
pub(crate) fn settle(instance: &mut Instance, now: Instant) -> Vec<u32> {
    let Some(delve) = instance.delve.as_mut() else {
        return Vec::new();
    };
    let sighted = std::mem::take(&mut delve.lair.sighted);
    let seed = delve.plans.run().seed;
    for &n in &sighted {
        let wait = path::delay(
            path::draw(seed, &[u64::from(n), 0x1a2]),
            data().delays.retire,
        );
        delve
            .later_mut()
            .push(now + wait, What::Lair(LairStep::Retire(n)));
    }
    sighted
}

/// The parts of the lair device `id`'s send (module docs); none for another entity.
#[must_use]
pub fn view_parts(instance: &Instance, id: EntityId, awake: bool, woke: bool) -> Vec<Part> {
    let _ = woke;
    let Some(device) = instance.sim.ents.device.get(&id) else {
        return Vec::new();
    };
    match &device.state {
        DeviceState::Controller(state) => {
            let quest = QuestView {
                awake,
                ..(*state.quest).clone()
            };
            let zero = Some(EntityId(0));
            vec![
                Part::Lair(LairPart::Quest(Box::new(quest))),
                Part::Lair(LairPart::Assault(state.assault.clone())),
                Part::Common(CommonPart::Team {
                    owner: zero,
                    team: Some(0),
                    spawner: zero,
                    quest: zero,
                }),
                Part::Common(CommonPart::Tags(state.tags.clone())),
            ]
        }
        DeviceState::Trigger1(state) | DeviceState::Trigger2(state) => {
            let second = matches!(device.kind, DeviceKind::Trigger2);
            let mut parts = Vec::new();
            parts.extend(state.controller.map(|id| Part::Lair(LairPart::Link(id))));
            let dead = state.spent && !second;
            parts.push(Part::Lair(LairPart::TriggerHealth { dead }));
            if second && state.spent {
                parts.push(Part::Lair(LairPart::Mask(0)));
                parts.push(Part::Lair(LairPart::Hidden(true)));
            }
            parts
        }
        _ => Vec::new(),
    }
}

/// `event` to every player of the world.
fn to_every(instance: &Instance, event: &WorldEvent) -> Vec<Outgoing> {
    (instance.sim.players.keys())
        .map(|&session| Outgoing::new(session, event.clone()))
        .collect()
}

fn update(entity: EntityId, parts: Vec<LairPart>) -> WorldEvent {
    let parts = parts.into_iter().map(Part::Lair).collect();
    WorldEvent::Delve(DelveEvent::DeviceUpdate { entity, parts })
}

fn info(key: &str) -> WorldEvent {
    WorldEvent::Delve(DelveEvent::Info {
        key: key.to_owned(),
        args: Vec::new(),
    })
}

/// `step` waits until `at`.
fn later(instance: &mut Instance, at: Instant, step: LairStep) {
    if let Some(delve) = instance.delve.as_mut() {
        delve.later_mut().push(at, What::Lair(step));
    }
}

/// A delay of `range` drawn from the run's seed and `parts`.
fn wait(instance: &Instance, parts: &[u64], range: [u64; 2]) -> Duration {
    let seed = instance.delve().map_or(0, |delve| delve.plans.run().seed);
    path::delay(path::draw(seed, parts), range)
}

/// One of the lair's delayed steps at `now`.
pub(crate) fn step(instance: &mut Instance, step: LairStep, now: Instant) -> Vec<Outgoing> {
    match step {
        LairStep::Retire(n) => retire(instance, n, now),
        LairStep::Leave(id) => instance.remove_device(id),
        LairStep::Second(n) => second(instance, n),
        LairStep::Bossphase(n, session) => bossphase(instance, n, session, now),
        LairStep::Fighting(n) => fighting(instance, n),
        LairStep::BossGone(boss) => {
            let mut events = Vec::new();
            if instance.sim.ents.brain.contains_key(&boss) {
                events.extend(instance.sim.take_away(vec![boss], now));
            }
            events.extend(instance.tell_world_health());
            events
        }
        LairStep::Record(n) => super::record::append(instance, n, now),
        LairStep::ForgeReset(id) if instance.sim.ents.device.contains_key(&id) => {
            let reset = WorldEvent::Delve(DelveEvent::Net {
                entity: id,
                part: Part::Lair(LairPart::DailyReset),
            });
            instance.sim.to_all(&reset)
        }
        LairStep::ForgeReset(_) => Vec::new(),
    }
}

/// Tier `n`'s trigger #1 retires at `now`: its 0x02 f24 1 and the controller's 0xEE s0 f2 INT_MAX
/// ×3 in one frame, its removal in the next (gap-1-2 §6.2, §7).
fn retire(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    let Some(tier) = instance.delve().and_then(|delve| delve.lair.tiers.get(&n)) else {
        return Vec::new();
    };
    let (Some(first), Some(controller)) = (tier.first, tier.controller) else {
        return Vec::new();
    };
    if let Some(state) = trigger_mut(instance, first) {
        state.spent = true;
    }
    if let Some(state) = controller_mut(instance, controller) {
        state.assault.cell = None;
    }
    let dead = WorldEvent::Delve(DelveEvent::DeviceUpdate {
        entity: first,
        parts: vec![Part::Common(CommonPart::Dead)],
    });
    let mut events = instance.sim.to_all(&dead);
    let cell = update(
        controller,
        vec![LairPart::AssaultChange(AssaultChange::Cell(None))],
    );
    events.extend(instance.sim.to_all(&cell));
    if let Some(tier) = tier_mut(instance, n) {
        tier.first = None;
    }
    later(
        instance,
        now + Duration::from_millis(1),
        LairStep::Leave(first),
    );
    events
}

// postpath

/// The heartbeat's lair part at `now`, after the timers: the postpath of the current tier once its
/// path is done ([`path::path_met`]).
pub(crate) fn beat(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let Some(scalars) = instance
        .delve()
        .map(|delve| &delve.service().state().scalars)
    else {
        return Vec::new();
    };
    if !scalars.path_phase {
        return Vec::new();
    }
    let n = u32::try_from(scalars.index).unwrap_or(0);
    let ready = (instance.delve().and_then(|delve| delve.lair.tiers.get(&n)))
        .is_some_and(|tier| tier.phase == LairPhase::Path);
    if !ready || !path::path_met(instance, n, now) {
        return Vec::new();
    }
    postpath(instance, n, now)
}

/// Tier `n`'s path ended at `now` (module docs; plan D3b "Postpath frame").
pub fn postpath(instance: &mut Instance, n: u32, now: Instant) -> Vec<Outgoing> {
    let lair = data();
    let timers = &DelveData::builtin().world.timers;
    let Some(plan) = plan::plan_of(instance, n) else {
        return Vec::new();
    };
    let Some(tier) = tier_mut(instance, n) else {
        return Vec::new();
    };
    tier.phase = LairPhase::PostPath;
    let controller = tier.controller;
    let mut events = instance.to_all(&info(&lair.lines.postpath));
    if let Some(delve) = instance.delve.as_mut() {
        let now_ms = path::unix_ms(delve, now);
        let state = delve.service_mut().state_mut();
        if let Some(record) = state.tiers.get_mut(n as usize) {
            record.path_end_ms = now_ms;
            let seconds = (now_ms - record.path_start_ms) as f64 / 1000.0;
            record.f8 = RatingData::builtin().tier_score(rating::Part::Path, seconds);
        }
    }
    events.extend(super::hooks::on_postpath(instance, n, now));
    let Some(delve) = instance.delve.as_mut() else {
        return events;
    };
    let world = path::world_s(delve, now);
    let spawn = respawn(instance, n);
    let level = i32::try_from(plan.level).unwrap_or(i32::MAX);
    events.extend(super::Delve::blob(instance, level, spawn, world));
    let target = boss_target(instance, n);
    if let Some(delve) = instance.delve.as_mut() {
        let state = delve.service_mut().state_mut();
        state.requirement = Some(Requirement::post_path());
        state.deltaliths = postpath_decos(&plan);
        state.scalars.path_phase = false;
        state.scalars.deadline = world + timers.boss_s;
        state.scalars.timer = world + f64::from(target);
        delve.lair.track = Some(super::timers::Track::PostPath(n));
    }
    events.extend(super::hooks::flush_service(instance));
    if let Some(controller) = controller {
        if let Some(state) = controller_mut(instance, controller) {
            state.quest.running = false;
        }
        let flags = LairPart::QuestFlags {
            done: None,
            running: Some(false),
        };
        events.extend(instance.sim.to_all(&update(controller, vec![flags])));
    }
    let wait = wait(instance, &[u64::from(n), 0x1a3], lair.delays.trigger2);
    later(instance, now + wait, LairStep::Second(n));
    events
}

/// The postpath f9 of `plan` (modifiers.md §4): its mutator, `lootlevel` on a vault tier, its lair
/// mod's deco, its boss's creature mods' and the boss's trophy (ours the order; the official one
/// is UNKNOWN).
#[must_use]
pub fn postpath_decos(plan: &TierPlan) -> Vec<String> {
    let data = &DelveData::builtin().plan;
    let mut decos: Vec<String> = Vec::new();
    let mut add = |deco: Option<String>| {
        if let Some(deco) = deco.filter(|deco| !decos.contains(deco)) {
            decos.push(deco);
        }
    };
    add(plan.mutator.as_ref().map(|(_, deco)| plan::deco_path(deco)));
    add(plan.vault.then(|| plan::deco_path(&data.vault.deco)));
    let lair_mod = plan.lair_mod.as_deref();
    let lair_mod = lair_mod.and_then(|id| data.lair_mods.rows.iter().find(|row| row.id == id));
    add(lair_mod.map(|row| plan::deco_path(&row.deco)));
    for id in &plan.boss_mods {
        add((data.creature_mod(id)).and_then(|row| row.deco.as_deref().map(plan::deco_path)));
    }
    let trophy = data_trophy(&plan.boss_prefab);
    add(trophy);
    decos
}

fn data_trophy(boss_prefab: &str) -> Option<String> {
    let lair = data();
    let key = lair.trophies.get(&boss_prefab.to_lowercase())?;
    Some(format!("{}{key}", lair.trophy_prefix))
}

/// Tier `n`'s lair respawn cell, its tag-15 cell (D1a); P's where the ground does not say.
fn respawn(instance: &Instance, n: u32) -> [i32; 3] {
    let ground = super::timers::ground_index(instance, n);
    ground.map_or_else(
        || {
            let tier = instance.delve().and_then(|delve| delve.lair.tiers.get(&n));
            tier.map_or([0; 3], |tier| tier.point.map(|v| v.floor() as i32))
        },
        |index| index.lair.respawn,
    )
}

/// B of tier `n`: the boss part's DSVC f4 offset for its players' mean boss rating (D0c).
pub(crate) fn boss_target(instance: &mut Instance, n: u32) -> u32 {
    let depth = plan::plan_of(instance, n).map_or(0, |plan| plan.depth);
    let state = instance.delve().map(|delve| delve.service().state());
    let ratings = state.and_then(|state| state.tiers.get(n as usize));
    let ratings: Vec<f32> = ratings.map_or_else(Vec::new, |record| {
        record.players.iter().map(|pd| pd.f4).collect()
    });
    let rating = super::timers::mean(&ratings);
    RatingData::builtin().target_at(rating::Part::Boss, depth, rating)
}

/// Tier `n`'s trigger #2 stands, 0.025-1.59 s after its postpath (module docs): its asset spawn,
/// then its 0x166 link and the controller's 0xEE s0 f2 in the same frame.
fn second(instance: &mut Instance, n: u32) -> Vec<Outgoing> {
    let lair = data();
    let Some(tier) = instance.delve().and_then(|delve| delve.lair.tiers.get(&n)) else {
        return Vec::new();
    };
    if tier.phase != LairPhase::PostPath || tier.second.is_some() {
        return Vec::new();
    }
    let (point, controller) = (tier.point, tier.controller);
    let cell = free_cell(instance, point.map(|v| v.floor() as i32));
    let at = add(cell.map(|v| v as f32), lair.triggers.cell_offset);
    let seed = instance.delve().map_or(0, |delve| delve.plans.run().seed);
    let yaw = (path::draw(seed, &[u64::from(n), 0x1a4]) % 4) as f32 * 90.0;
    let prefab = DeviceKind::Trigger2.prefab().unwrap_or_default();
    let mut device = DelveDevice::new(DeviceKind::Trigger2, prefab, n);
    device.state = DeviceState::Trigger2(TriggerState {
        controller,
        spent: false,
    });
    if yaw != 0.0 {
        device = device.facing(yaw);
    }
    let id = instance.sim.ids.next();
    instance.spawn_device(id, device, at, None);
    if let Some(tier) = tier_mut(instance, n) {
        tier.second = Some(id);
    }
    let record = SpawnRecord {
        kind: Some(DeviceKind::Trigger2),
        prefab: prefab.to_owned(),
        tier: n,
        at,
        yaw: (yaw != 0.0).then_some(yaw),
        form: SpawnForm::Asset,
        parts: vec![Part::Common(CommonPart::Health(lair.triggers.health))],
    };
    let mut events = instance.show_created(id, record);
    let Some(controller) = controller else {
        return events;
    };
    events.extend(
        instance
            .sim
            .to_all(&update(id, vec![LairPart::Link(controller)])),
    );
    if let Some(state) = controller_mut(instance, controller) {
        state.assault.cell = Some(cell);
    }
    let change = LairPart::AssaultChange(AssaultChange::Cell(Some(cell)));
    events.extend(instance.sim.to_all(&update(controller, vec![change])));
    events
}

/// The first free cell around the controller's cell `cell` in lair.yaml's search order (FACT
/// FUN_140829580): one of air; the first of the order where none is.
fn free_cell(instance: &Instance, cell: [i32; 3]) -> [i32; 3] {
    let search = &data().triggers.search;
    let around = search
        .iter()
        .map(|d| [cell[0] + d[0], cell[1] + d[1], cell[2] + d[2]]);
    let mut around = around.peekable();
    let first = around.peek().copied().unwrap_or(cell);
    around
        .find(|&[x, y, z]| instance.block_at(BlockPos { x, y, z }) == Block::Air)
        .unwrap_or(first)
}

// bossphase

/// `session`'s use of the device `id` at `now`: trigger #2 of a tier past its path begins the
/// boss fight 78-119 ms later; nothing more for another use of a lair device; `None` for no lair
/// device.
pub(crate) fn interact(
    instance: &mut Instance,
    session: SessionId,
    id: EntityId,
    now: Instant,
) -> Option<Vec<Outgoing>> {
    let n = tier_of(instance, id)?;
    activate(instance, n, id, Some(session), data().delays.use_reply, now);
    Some(Vec::new())
}

/// A player's hit, its root `attacker`, on the device `prop` at `now`: trigger #2 of a tier past
/// its path begins the boss fight 138-203 ms later.
pub(crate) fn hit(
    instance: &mut Instance,
    prop: EntityId,
    attacker: EntityId,
    now: Instant,
) -> Vec<Outgoing> {
    let Some(n) = tier_of(instance, prop) else {
        return Vec::new();
    };
    let session = (instance.sim.players.iter())
        .find(|(_, player)| player.entity == attacker)
        .map(|(&session, _)| session);
    activate(instance, n, prop, session, data().delays.hit_reply, now);
    Vec::new()
}

fn activate(
    instance: &mut Instance,
    n: u32,
    id: EntityId,
    session: Option<SessionId>,
    range: [u64; 2],
    now: Instant,
) {
    let Some(tier) = tier_mut(instance, n) else {
        return;
    };
    if tier.second != Some(id) || tier.phase != LairPhase::PostPath {
        return;
    }
    tier.phase = LairPhase::Activating;
    let wait = wait(instance, &[u64::from(n), id.0, 0x1a5], range);
    later(instance, now + wait, LairStep::Bossphase(n, session));
}

/// Tier `n`'s boss fight begins at `now`, `session`'s player its starter (module docs; plan D3b
/// "Bossphase"): one frame, then the bossphase and boss-birth hooks.
fn bossphase(
    instance: &mut Instance,
    n: u32,
    session: Option<SessionId>,
    now: Instant,
) -> Vec<Outgoing> {
    let lair = data();
    let timers = &DelveData::builtin().world.timers;
    let Some(tier) = tier_mut(instance, n) else {
        return Vec::new();
    };
    if tier.phase != LairPhase::Activating {
        return Vec::new();
    }
    tier.phase = LairPhase::Boss;
    tier.waiting = true;
    let (point, second, controller) = (tier.point, tier.second, tier.controller);
    let Some(plan) = plan::plan_of(instance, n) else {
        return Vec::new();
    };
    let birth = Birth::boss(&DelveData::builtin().plan, &plan);
    let (boss, mut events) = births::spawn(instance, &birth, point, 0.0, SpawnForm::Asset, now);
    events.extend(path::activated(instance, boss));
    if let Some(tier) = tier_mut(instance, n) {
        tier.boss = Some(boss);
    }
    // Its `noloot` tag, appended (the chest pays, not the kill).
    let no_loot = DelveData::builtin().plan.tags.no_loot.clone();
    let count = instance.sim.ents.brain.get_mut(&boss).map(|mind| {
        mind.view.tags.push(no_loot.clone());
        mind.view.tags.len() as u64
    });
    (instance.sim.ents.tags.entry(boss).or_default()).push(no_loot.clone());
    if let Some(count) = count {
        let tag = LairPart::TagAppended {
            count,
            tag: no_loot,
        };
        let tag = update(boss, vec![tag]);
        let seers = path::seers(instance, boss).into_iter();
        events.extend(seers.map(|session| Outgoing::new(session, tag.clone())));
    }
    events.extend(instance.tell_world_health());
    if let Some(second) = second {
        if let Some(state) = trigger_mut(instance, second) {
            state.spent = true;
        }
        let used = update(second, vec![LairPart::Mask(0), LairPart::Hidden(true)]);
        events.extend(instance.sim.to_all(&used));
    }
    let target = boss_target(instance, n);
    let Some(delve) = instance.delve.as_mut() else {
        return events;
    };
    let world = path::world_s(delve, now);
    let now_ms = path::unix_ms(delve, now);
    delve.lair.track = None;
    let state = delve.service_mut().state_mut();
    if let Some(record) = state.tiers.get_mut(n as usize) {
        record.boss_start_ms = now_ms;
    }
    state.requirement = Some(Requirement::boss_phase());
    state.scalars.boss_phase = true;
    state.scalars.path_phase = false;
    state.scalars.deadline = world + timers.boss_s;
    state.scalars.timer = world + f64::from(target);
    events.extend(super::hooks::flush_service(instance));
    if let Some(controller) = controller {
        let toward = toward(instance, session, second, point);
        let mask = lair.controller.mask;
        if let Some(state) = controller_mut(instance, controller) {
            state.assault.started = Some((world, toward, mask));
            state.assault.wave = 0;
            state.assault.statuses = vec![(boss, false)];
        }
        let started = AssaultChange::Started {
            at: world,
            toward,
            mask,
            boss,
        };
        let change = update(controller, vec![LairPart::AssaultChange(started)]);
        events.extend(instance.sim.to_all(&change));
    }
    events.extend(super::hooks::on_bossphase(instance, n, now));
    events.extend(super::hooks::on_boss_birth(instance, n, boss, now));
    let wait = wait(instance, &[u64::from(n), 0x1a6], lair.delays.s1f3_false);
    later(instance, now + wait, LairStep::Fighting(n));
    events
}

/// The unit direction from trigger #2 (P without it) to `session`'s player, level; +z for none
/// (ours: OBSERVED a unit vector of y ≈ −0.0004, its reference UNKNOWN).
fn toward(
    instance: &Instance,
    session: Option<SessionId>,
    second: Option<EntityId>,
    point: [f32; 3],
) -> [f32; 3] {
    let from = second
        .and_then(|id| instance.sim.ents.place.get(&id))
        .map_or(point, |place| place.at);
    let to = session.and_then(|session| instance.sim.players.get(&session));
    let to = to.map(|player| player.position.to_array());
    let (dx, dz) = to.map_or((0.0, 1.0), |to| (to[0] - from[0], to[2] - from[2]));
    let length = dx.hypot(dz);
    if length < 1e-6 {
        return [0.0, 0.0, 1.0];
    }
    [dx / length, 0.0, dz / length]
}

/// Tier `n`'s 0xEE s1 f3 goes false, 0.29-1.29 s after the fight began, unless the kill frame
/// held it.
fn fighting(instance: &mut Instance, n: u32) -> Vec<Outgoing> {
    let Some(tier) = tier_mut(instance, n) else {
        return Vec::new();
    };
    if !tier.waiting || tier.phase != LairPhase::Boss {
        return Vec::new();
    }
    tier.waiting = false;
    let Some(controller) = tier.controller else {
        return Vec::new();
    };
    if let Some(state) = controller_mut(instance, controller) {
        state.assault.waiting = false;
    }
    let change = update(
        controller,
        vec![LairPart::AssaultChange(AssaultChange::Fighting)],
    );
    instance.sim.to_all(&change)
}

// the boss's death

/// How tier `n` ends: stopped where a deadline passed in it, a vault tier's set, the depth cap's
/// at Max Floors or where the ground ends past it ([`super::station::at_cap`]), else continue.
fn outcome(instance: &mut Instance, n: u32) -> Outcome {
    let late =
        (instance.delve().and_then(|delve| delve.lair.tiers.get(&n))).is_some_and(|tier| tier.late);
    if late {
        return Outcome::Timeout;
    }
    if plan::plan_of(instance, n).is_some_and(|plan| plan.vault) {
        return Outcome::Vault;
    }
    if super::station::at_cap(instance, n) {
        return Outcome::Cap;
    }
    Outcome::Continue
}

/// The mob `mob` died at `now`: when it is a tier's boss, that tier's boss-death frame (module
/// docs; plan D3b "Boss death frame").
pub(crate) fn died(instance: &mut Instance, mob: EntityId, now: Instant) -> Vec<Outgoing> {
    let lair = data();
    let found = instance.delve().and_then(|delve| {
        (delve.lair.tiers.iter())
            .find(|(_, tier)| tier.boss == Some(mob) && tier.phase == LairPhase::Boss)
            .map(|(&n, tier)| (n, tier.clone()))
    });
    let Some((n, tier)) = found else {
        return Vec::new();
    };
    let outcome = outcome(instance, n);
    if let Some(tier) = tier_mut(instance, n) {
        tier.phase = LairPhase::Done;
        tier.waiting = false;
    }
    let mut events = ring_spawns(instance, n, lair.sets.of(outcome), now);
    events.extend(super::hooks::on_boss_death(instance, n, mob, now));
    events.extend(instance.to_all(&info(&lair.lines.complete)));
    let point = tier.point;
    let cell = point.map(|v| v.floor() as i32);
    if let Some(controller) = tier.controller {
        let at = add(point, lair.rewards_offset);
        let rewards = WorldEvent::Delve(DelveEvent::Net {
            entity: controller,
            part: Part::Lair(LairPart::Rewards(at)),
        });
        events.extend(instance.sim.to_all(&rewards));
        let count = instance.delve.as_mut().map_or(1, |delve| {
            delve.lair.ended += 1;
            delve.lair.ended
        });
        let done = WorldEvent::Delve(DelveEvent::Net {
            entity: controller,
            part: Part::Lair(LairPart::Done {
                cell,
                shape: lair.done_shape,
                count,
            }),
        });
        events.extend(to_every(instance, &done));
    }
    if let Some(delve) = instance.delve.as_mut() {
        let now_ms = path::unix_ms(delve, now);
        delve.lair.track = None;
        let state = delve.service_mut().state_mut();
        if let Some(record) = state.tiers.get_mut(n as usize) {
            record.boss_end_ms = now_ms;
            record.f9 = cell;
            let seconds = (now_ms - record.boss_start_ms) as f64 / 1000.0;
            record.f10 = RatingData::builtin().tier_score(rating::Part::Boss, seconds);
        }
        state.requirement = Some(if matches!(outcome, Outcome::Timeout | Outcome::Cap) {
            Requirement::post_boss_stopped()
        } else {
            Requirement::post_boss_continue()
        });
        state.deltaliths = Vec::new();
        state.scalars.rooms_cleared = 0;
        state.scalars.monoliths_left = 255;
        state.scalars.boss_phase = false;
    }
    events.extend(super::hooks::flush_service(instance));
    if let Some(second) = tier.second {
        let dead = WorldEvent::Delve(DelveEvent::DeviceUpdate {
            entity: second,
            parts: vec![Part::Common(CommonPart::Dead)],
        });
        events.extend(instance.sim.to_all(&dead));
        let wait = wait(instance, &[u64::from(n), 0x1a7], lair.delays.leave2);
        later(instance, now + wait, LairStep::Leave(second));
    }
    if let Some(controller) = tier.controller {
        if let Some(state) = controller_mut(instance, controller) {
            state.quest.done = true;
            state.assault.cell = None;
            state.assault.wave = -1;
            state.assault.waiting = false;
            for status in &mut state.assault.statuses {
                status.1 = true;
            }
        }
        let flags = LairPart::QuestFlags {
            done: Some(true),
            running: None,
        };
        events.extend(instance.sim.to_all(&update(controller, vec![flags])));
        let ended = AssaultChange::Ended {
            fighting: tier.waiting,
        };
        let change = update(controller, vec![LairPart::AssaultChange(ended)]);
        events.extend(instance.sim.to_all(&change));
    }
    let wait = wait(instance, &[u64::from(n), 0x1a8], lair.delays.leave_boss);
    later(instance, now + wait, LairStep::BossGone(mob));
    let wait = wait_record(instance, n);
    later(instance, now + wait, LairStep::Record(n));
    events
}

fn wait_record(instance: &Instance, n: u32) -> Duration {
    wait(instance, &[u64::from(n), 0x1a9], data().delays.record)
}

/// The spawns of `set` around tier `n`'s P at `now`, each on its ring (module docs; gap-2-6
/// §4.3): devices in the asset form, NPCs born there; the station's spot kept for the portal.
fn ring_spawns(instance: &mut Instance, n: u32, set: &[String], now: Instant) -> Vec<Outgoing> {
    let lair = data();
    let Some(plan) = plan::plan_of(instance, n) else {
        return Vec::new();
    };
    let Some(point) =
        (instance.delve().and_then(|delve| delve.lair.tiers.get(&n))).map(|tier| tier.point)
    else {
        return Vec::new();
    };
    let centre = add(point, lair.ring.centre);
    let seed = instance.delve().map_or(0, |delve| delve.plans.run().seed);
    let mut placed: Vec<[f32; 3]> = Vec::new();
    let mut events = Vec::new();
    for (i, name) in set.iter().enumerate() {
        let Some(row) = lair.props.get(name) else {
            continue;
        };
        let draw = path::draw(seed, &[u64::from(n), 0x51, i as u64]);
        let spot = match lair.ring.radii(row.ring) {
            None => centre,
            Some(radii) => ring_spot(instance, centre, radii, &placed, draw),
        };
        placed.push(spot);
        events.extend(spawn_prop(instance, n, &plan, row, spot, now));
    }
    events
}

/// A spot on the ring `[start, end]` around `centre` (gap-2-6 §4.3): at a uniform angle, the
/// first radius from `start` by `step` whose cell offset is at least `start` long, stands on lair
/// floor and is `apart` from every spot in `placed`; another angle where none to `end` is (ours,
/// up to 64); the last tried where none is.
#[must_use]
pub fn ring_spot(
    instance: &Instance,
    centre: [f32; 3],
    [start, end]: [f32; 2],
    placed: &[[f32; 3]],
    draw: u64,
) -> [f32; 3] {
    let ring = &data().ring;
    let mut draw = draw;
    let mut last = centre;
    for _ in 0..64 {
        let unit = (draw >> 11) as f64 / (1_u64 << 53) as f64;
        let angle = unit * std::f64::consts::TAU;
        let mut r = f64::from(start);
        while r <= f64::from(end) + 1e-6 {
            let (dx, dz) = ((r * angle.cos()).round(), (r * angle.sin()).round());
            let spot = [centre[0] + dx as f32, centre[1], centre[2] + dz as f32];
            last = spot;
            let long = dx.hypot(dz) >= f64::from(start);
            let apart = (placed.iter()).all(|other| {
                let (ox, oz) = (other[0] - spot[0], other[2] - spot[2]);
                ox.hypot(oz) >= ring.apart
            });
            if long && apart && on_floor(instance, spot) {
                return spot;
            }
            r += f64::from(ring.step);
        }
        draw = path::draw(draw.cast_signed(), &[2]);
    }
    last
}

/// Whether the cell of `spot` is air over a block: lair floor.
fn on_floor(instance: &Instance, spot: [f32; 3]) -> bool {
    let [x, y, z] = spot.map(|v| v.floor() as i32);
    instance.block_at(BlockPos { x, y, z }) == Block::Air
        && instance.block_at(BlockPos { x, y: y - 1, z }) != Block::Air
}

/// The prop `row` of tier `n` (`plan`) at `spot`: a device's asset spawn (the station's and the
/// sign's through D4's `station::stand`, the chests' and the vault's through D6a's, with their
/// vitals and loot), the armor forge's `OnDailyReset` after it, or an NPC's birth.
fn spawn_prop(
    instance: &mut Instance,
    n: u32,
    plan: &TierPlan,
    row: &PropRow,
    spot: [f32; 3],
    now: Instant,
) -> Vec<Outgoing> {
    if let Some(npc) = &row.npc {
        let birth = Birth::npc(&DelveData::builtin().plan, plan, npc);
        let yaw = row.yaw.unwrap_or(0.0).to_radians();
        let (mob, mut events) = births::spawn(instance, &birth, spot, yaw, SpawnForm::Asset, now);
        events.extend(path::activated(instance, mob));
        return events;
    }
    let Some(device) = row.device else {
        return Vec::new();
    };
    let kind = device.kind();
    match device {
        PropDevice::Station | PropDevice::Sign => {
            if let Some(tier) = tier_mut(instance, n) {
                tier.station = Some(spot);
            }
            return super::station::stand(instance, n, spot, kind, row.yaw, now);
        }
        PropDevice::Chest | PropDevice::HeavyChest => {
            return super::chests::spawn_chest(instance, plan, spot, None);
        }
        PropDevice::ShadowChest => return super::vault::spawn_vault(instance, plan, spot, now),
        _ => {}
    }
    let prefab = (row.prefab.as_deref())
        .or(kind.prefab())
        .unwrap_or_default();
    let mut record = SpawnRecord::bare(Some(kind), prefab, n, spot);
    record.yaw = row.yaw;
    let mut held = DelveDevice::new(kind, prefab, n);
    if let Some(yaw) = row.yaw {
        held = held.facing(yaw);
    }
    let id = instance.sim.ids.next();
    instance.spawn_device(id, held, spot, None);
    if device == PropDevice::Armorforge {
        let wait = wait(instance, &[u64::from(n), 0x218], data().delays.forge_reset);
        later(instance, now + wait, LairStep::ForgeReset(id));
    }
    instance.show_created(id, record)
}

/// Where tier `n`'s ready station (or its sign) stands, which its portal takes (D4); `None`
/// before its boss died.
#[must_use]
pub fn station_spot(instance: &Instance, n: u32) -> Option<[f32; 3]> {
    instance.delve()?.lair.tiers.get(&n)?.station
}

/// Tier `n`'s controller, once its lair stands.
#[must_use]
pub fn controller_of(instance: &Instance, n: u32) -> Option<EntityId> {
    instance.delve()?.lair.tiers.get(&n)?.controller
}

/// Tier `n`'s boss, once born.
#[must_use]
pub fn boss_of(instance: &Instance, n: u32) -> Option<EntityId> {
    instance.delve()?.lair.tiers.get(&n)?.boss
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use libretrv_store::{Store, WorldId, WorldKind};

    use super::*;
    use crate::delves::ground::templates::{Class, Orient};
    use crate::delves::ground::{BlockIndex, GroundIndex, LairIndex, Marker, StartIndex};
    use crate::delves::plan::Objective;
    use crate::delves::service::{SVal, ServiceChange};
    use crate::delves::{DelveOrder, hooks};
    use crate::test_rig::{account, class, flat_hub, palette, registry};
    use crate::{
        BlockCatalog, ClassCatalog, PlayerSeed, Position, Registry, WorldContent, WorldFactory,
        WorldSpec,
    };

    pub(crate) const ALICE: SessionId = SessionId(1);
    pub(crate) const BOB: SessionId = SessionId(2);
    pub(crate) const CAROL: SessionId = SessionId(3);
    /// The floor in the flat world (`FLAT_SURFACE_Y` + 1).
    const Y: i32 = 32;

    /// A depth-23 delve's world on flat ground, alice, bob and carol in it far from every lair.
    pub(crate) fn world() -> (Store, Registry, WorldId) {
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
            put(&mut registry, world, session, [0.0, 32.0, 600.0]);
        }
        let instance = registry.instance_mut(world).unwrap();
        let service = instance.delve.as_mut().unwrap().service_mut();
        service.set_entity(EntityId(41));
        let _ = service.take_deltas();
        (store, registry, world)
    }

    /// P of tier n: x0 + (50, 0, 80).
    pub(crate) fn lair_point(n: u32) -> [f32; 3] {
        [832.0 * n as f32 + 50.0, Y as f32, 80.0]
    }

    /// Tier n's ground by hand: no path blocks, the lair at P.
    pub(crate) fn ground(n: u32) -> GroundIndex {
        let p = lair_point(n).map(|v| v as i32);
        let block = BlockIndex {
            room: Some((23 + n) * 256 + 12),
            cell: [12, 0, 0],
            family: String::new(),
            class: Class::Other,
            orient: Orient::ALL[0],
            inward: None,
            out: None,
            value: 0,
            bounds: ([p[0] - 32, 0, 48], [p[0] + 31, 63, 111]),
            room_point: p,
            slots: Vec::new(),
            anchors: Vec::new(),
            homes: Vec::new(),
        };
        GroundIndex {
            region: n,
            depth: 23 + n,
            marker: Marker::default(),
            start: StartIndex {
                block: BlockIndex {
                    room: None,
                    ..block.clone()
                },
                checkpoint: None,
                slots: Vec::new(),
                creature_signs: Vec::new(),
                other_signs: Vec::new(),
            },
            blocks: Vec::new(),
            lair: LairIndex {
                block,
                p,
                floating: None,
                respawn: [p[0], Y, 70],
                deltaliths: Vec::new(),
                trophy: None,
                centre: [0.0; 3],
            },
        }
    }

    /// Tier n's plan by hand: a checkpoint objective of one room, the vampirism mutator, a lair
    /// mod and the fae queen.
    pub(crate) fn plan(n: u32) -> TierPlan {
        TierPlan {
            n,
            depth: 23 + n,
            level: 1,
            vault: false,
            biome: "Graveyard".to_owned(),
            types: Vec::new(),
            rooms: Vec::new(),
            objective: Objective::Checkpoints(1),
            boss: String::new(),
            boss_prefab: "fae_wildfae_queen".to_owned(),
            boss_mods: Vec::new(),
            lair_mod: Some("increaseIncDmg_15".to_owned()),
            path_mod: None,
            mutator: Some(("vampirism".to_owned(), "vampirism".to_owned())),
            forced: Vec::new(),
            expired: Vec::new(),
        }
    }

    pub(crate) fn put(registry: &mut Registry, world: WorldId, session: SessionId, at: [f32; 3]) {
        let instance = registry.instance_mut(world).unwrap();
        let player = instance.sim.players.get_mut(&session).unwrap();
        player.position = Position::new(at[0], at[1], at[2]);
    }

    pub(crate) fn instance(registry: &mut Registry, world: WorldId) -> &mut Instance {
        registry.instance_mut(world).unwrap()
    }

    pub(crate) fn tier(registry: &Registry, world: WorldId, n: u32) -> TierLair {
        registry.delve(world).unwrap().lair.tiers[&n].clone()
    }

    /// One tick 40 ms on.
    pub(crate) fn tick(registry: &mut Registry, now: &mut Instant) -> Vec<Outgoing> {
        *now += Duration::from_millis(40);
        registry.tick(*now)
    }

    /// The ticks until one whose events `test` takes, within `ms`: that tick's events.
    pub(crate) fn until(
        registry: &mut Registry,
        now: &mut Instant,
        ms: u64,
        test: impl Fn(&Registry, &[Outgoing]) -> bool,
    ) -> Vec<Outgoing> {
        let end = *now + Duration::from_millis(ms);
        while *now < end {
            let events = tick(registry, now);
            if test(registry, &events) {
                return events;
            }
        }
        panic!("not within {ms} ms");
    }

    pub(crate) fn told(events: &[Outgoing], session: SessionId) -> Vec<&WorldEvent> {
        (events.iter())
            .filter(|out| out.to == session)
            .map(|out| &out.event)
            .collect()
    }

    fn at(told: &[&WorldEvent], test: impl Fn(&WorldEvent) -> bool) -> usize {
        let found = told.iter().position(|&event| test(event));
        found.unwrap_or_else(|| panic!("not told: {told:#?}"))
    }

    fn spawned(event: &WorldEvent, id: EntityId) -> bool {
        matches!(event, WorldEvent::Delve(DelveEvent::Spawn { entity, .. }) if *entity == id)
    }

    fn updated(event: &WorldEvent, id: EntityId, test: impl Fn(&LairPart) -> bool) -> bool {
        matches!(event, WorldEvent::Delve(DelveEvent::DeviceUpdate { entity, parts })
            if *entity == id && parts.iter().any(|part| matches!(part, Part::Lair(p) if test(p))))
    }

    fn dead(event: &WorldEvent, id: EntityId) -> bool {
        matches!(event, WorldEvent::Delve(DelveEvent::DeviceUpdate { entity, parts })
            if *entity == id && parts == &[Part::Common(CommonPart::Dead)])
    }

    fn info_of(event: &WorldEvent, line: &str) -> bool {
        matches!(event, WorldEvent::Delve(DelveEvent::Info { key, .. }) if key == line)
    }

    fn changes_of(event: &WorldEvent) -> Option<&[ServiceChange]> {
        match event {
            WorldEvent::Delve(DelveEvent::Service(delta)) => Some(&delta.changes),
            _ => None,
        }
    }

    /// The scalar field `num` a delta of `told` writes, the last.
    fn scalar(told: &[&WorldEvent], num: u64) -> Option<SVal> {
        let changes = told.iter().filter_map(|event| changes_of(event)).flatten();
        let fields = changes.filter_map(|change| match change {
            ServiceChange::Scalars(fields) => Some(fields),
            _ => None,
        });
        let found = fields.flatten().rfind(|(n, _)| *n == num);
        found.map(|(_, value)| value.clone())
    }

    /// The fields tier `n`'s record changed in a delta of `told`.
    fn tier_fields(told: &[&WorldEvent], n: u64) -> Vec<u64> {
        let changes = told.iter().filter_map(|event| changes_of(event)).flatten();
        let tiers = changes.filter_map(|change| match change {
            ServiceChange::TiersChanged { tiers, .. } => Some(tiers),
            _ => None,
        });
        let fields = tiers.flatten().filter(|(i, _)| *i == n);
        fields
            .flat_map(|(_, change)| change.fields.iter().map(|(num, _)| *num))
            .collect()
    }

    fn f64_of(value: Option<SVal>) -> f64 {
        match value {
            Some(SVal::F64(v)) => v,
            other => panic!("no double: {other:?}"),
        }
    }

    fn world_now(registry: &Registry, world: WorldId, now: Instant) -> f64 {
        path::world_s(registry.delve(world).unwrap(), now)
    }

    /// Tier n begun with everyone 10 from its P, its objective met: the ticks to its trigger #2.
    pub(crate) fn to_second(
        registry: &mut Registry,
        world: WorldId,
        n: u32,
        now: &mut Instant,
    ) -> TierLair {
        let p = lair_point(n);
        for session in [ALICE, BOB, CAROL] {
            put(registry, world, session, [p[0], p[1], p[2] - 10.0]);
        }
        let _ = path::begin(instance(registry, world), &plan(n), &ground(n), *now);
        let delve = instance(registry, world).delve.as_mut().unwrap();
        delve.service_mut().state_mut().scalars.rooms_cleared = 1;
        let _ = until(registry, now, 4_000, |registry, _| {
            tier(registry, world, n).second.is_some()
        });
        tier(registry, world, n)
    }

    /// The lair from its first sight to its boss (plan D3b test 1): the first sight's frame holds
    /// the controller, trigger #1 and T.f5, a later sight no T.f5; trigger #1's retirement and its
    /// removal the next frame; the postpath frame in order, the blob's clock f14 − 180 and its
    /// respawn cell, f9 as a set; trigger #2 at the controller's cell z − 1 in its yaw, its link
    /// and the controller's cell; a use and a hit each begin the boss fight in order.
    #[test]
    fn the_lair_goes_from_first_sight_to_its_boss_as_observed() {
        let (_store, mut registry, world) = world();
        let mut now = Instant::now();
        let p = lair_point(0);
        let _ = path::begin(instance(&mut registry, world), &plan(0), &ground(0), now);
        let lair = tier(&registry, world, 0);
        let (controller, first) = (lair.controller.unwrap(), lair.first.unwrap());
        for _ in 0..10 {
            let events = tick(&mut registry, &mut now);
            assert!(!events.iter().any(|out| spawned(&out.event, controller)));
        }

        // First sight: one frame.
        put(&mut registry, world, ALICE, [p[0], p[1], p[2] - 10.0]);
        let events = until(&mut registry, &mut now, 2_000, |_, events| {
            events.iter().any(|out| spawned(&out.event, controller))
        });
        let alice = told(&events, ALICE);
        let _ = at(&alice, |event| spawned(event, first));
        assert!(tier_fields(&alice, 0).contains(&5), "{alice:#?}");
        let state = registry.delve(world).unwrap().service().state();
        assert_eq!(state.tiers[0].entity, controller.0.cast_signed());

        // Trigger #1 retires 0.16-1.17 s on, then goes.
        let sighted = now;
        let events = until(&mut registry, &mut now, 1_300, |_, events| {
            events.iter().any(|out| dead(&out.event, first))
        });
        assert!(now - sighted >= Duration::from_millis(160));
        let alice = told(&events, ALICE);
        let retired = at(&alice, |event| dead(event, first));
        let cell = at(&alice, |event| {
            updated(event, controller, |part| {
                *part == LairPart::AssaultChange(AssaultChange::Cell(None))
            })
        });
        assert!(retired < cell);
        let events = tick(&mut registry, &mut now);
        let gone = told(&events, ALICE);
        let _ = at(
            &gone,
            |event| matches!(event, WorldEvent::PropRemoved { entity, .. } if *entity == first),
        );

        // A later sight writes no T.f5.
        put(&mut registry, world, BOB, [p[0], p[1], p[2] - 10.0]);
        let events = until(&mut registry, &mut now, 2_000, |_, events| {
            told(events, BOB)
                .iter()
                .any(|event| spawned(event, controller))
        });
        assert!(!tier_fields(&told(&events, BOB), 0).contains(&5));

        // Postpath.
        put(&mut registry, world, CAROL, [p[0], p[1], p[2] - 10.0]);
        let delve = instance(&mut registry, world).delve.as_mut().unwrap();
        delve.service_mut().state_mut().scalars.rooms_cleared = 1;
        let line = &data().lines.postpath;
        let events = until(&mut registry, &mut now, 3_000, |_, events| {
            events.iter().any(|out| info_of(&out.event, line))
        });
        let alice = told(&events, ALICE);
        let info = at(&alice, |event| info_of(event, line));
        let blob = at(&alice, |event| {
            matches!(event, WorldEvent::Delve(DelveEvent::Blob { .. }))
        });
        let service = at(&alice, |event| {
            changes_of(event).is_some_and(|changes| {
                changes.contains(&ServiceChange::Requirement(Requirement::post_path()))
            })
        });
        let flags = at(&alice, |event| {
            updated(event, controller, |part| {
                matches!(
                    part,
                    LairPart::QuestFlags {
                        running: Some(false),
                        done: None
                    }
                )
            })
        });
        assert!(
            info < blob && blob < service && service < flags,
            "{alice:#?}"
        );
        let f14 = f64_of(scalar(&alice, 14));
        let WorldEvent::Delve(DelveEvent::Blob { spawn, clock, .. }) = alice[blob] else {
            unreachable!()
        };
        assert!((clock - (f14 - 180.0)).abs() < 1e-9);
        // The flat world holds no delve ground: P's cell stands in for the tag-15 cell.
        assert_eq!(*spawn, p.map(|v| v as i32));
        assert!(scalar(&alice, 4).is_some() && scalar(&alice, 16) == Some(SVal::Bool(false)));
        assert!(tier_fields(&alice, 0).contains(&1) && tier_fields(&alice, 0).contains(&8));
        let decos: std::collections::BTreeSet<String> = (registry
            .delve(world)
            .unwrap()
            .service()
            .state()
            .deltaliths
            .iter())
        .cloned()
        .collect();
        let want = [
            "placeable/deco/delve/vampirism",
            "placeable/deco/delve/deltalith_bossIncreaseDamage_15",
            "placeable/deco/trophy_wFaeQueen",
        ];
        assert_eq!(decos, want.map(str::to_owned).into());

        // Trigger #2, 0.025-1.59 s on.
        let events = until(&mut registry, &mut now, 1_700, |registry, _| {
            tier(registry, world, 0).second.is_some()
        });
        let second = tier(&registry, world, 0).second.unwrap();
        let alice = told(&events, ALICE);
        let born = at(&alice, |event| spawned(event, second));
        let WorldEvent::Delve(DelveEvent::Spawn { record, .. }) = alice[born] else {
            unreachable!()
        };
        let want_cell = [p[0] as i32, Y, p[2] as i32 - 1];
        assert_eq!(record.at, [p[0] + 0.5, p[1], p[2] - 0.5]);
        assert_eq!(record.form, SpawnForm::Asset);
        let seed = registry.delve(world).unwrap().plans.run().seed;
        let yaw = (path::draw(seed, &[0, 0x1a4]) % 4) as f32 * 90.0;
        assert_eq!(record.yaw, (yaw != 0.0).then_some(yaw));
        let link = at(&alice, |event| {
            updated(event, second, |part| *part == LairPart::Link(controller))
        });
        let moved = at(&alice, |event| {
            updated(event, controller, |part| {
                *part == LairPart::AssaultChange(AssaultChange::Cell(Some(want_cell)))
            })
        });
        assert!(born < link && link < moved);

        // A use begins the fight 78-119 ms on.
        let used = now;
        let reply = registry.delve_interaction(ALICE, second, 1, now);
        assert_eq!(reply, Some(Vec::new()));
        let events = until(&mut registry, &mut now, 400, |registry, _| {
            tier(registry, world, 0).boss.is_some()
        });
        assert!(
            now - used >= Duration::from_millis(78) && now - used <= Duration::from_millis(160)
        );
        bossphase_frame(&registry, world, &events, 0);

        // A hit does too, 138-203 ms on.
        let (_store, mut registry, world) = self::world();
        let lair = to_second(&mut registry, world, 0, &mut now);
        let second = lair.second.unwrap();
        let hit = now;
        let alice_entity = instance(&mut registry, world).sim.players[&ALICE].entity;
        let _ = hooks::on_prop_hit(
            instance(&mut registry, world),
            second,
            alice_entity,
            5.0,
            now,
        );
        let events = until(&mut registry, &mut now, 400, |registry, _| {
            tier(registry, world, 0).boss.is_some()
        });
        assert!(now - hit >= Duration::from_millis(138) && now - hit <= Duration::from_millis(240));
        bossphase_frame(&registry, world, &events, 0);
    }

    /// The bossphase frame of tier `n` in `events` as alice is told it: the boss's birth, its
    /// `noloot`, trigger #2's mask and sign, the 0x3AC update, the controller's start.
    fn bossphase_frame(registry: &Registry, world: WorldId, events: &[Outgoing], n: u32) {
        let lair = tier(registry, world, n);
        let (boss, second, controller) = (
            lair.boss.unwrap(),
            lair.second.unwrap(),
            lair.controller.unwrap(),
        );
        let alice = told(events, ALICE);
        let born = at(
            &alice,
            |event| matches!(event, WorldEvent::MobSpawned(view) if view.entity == boss),
        );
        let tagged = at(&alice, |event| {
            updated(
                event,
                boss,
                |part| matches!(part, LairPart::TagAppended { tag, .. } if tag == "noloot"),
            )
        });
        let used = at(&alice, |event| {
            updated(event, second, |part| *part == LairPart::Hidden(true))
        });
        let service = at(&alice, |event| {
            changes_of(event).is_some_and(|changes| {
                changes.contains(&ServiceChange::Requirement(Requirement::boss_phase()))
            })
        });
        let started = at(&alice, |event| {
            updated(
                event,
                controller,
                |part| matches!(part, LairPart::AssaultChange(AssaultChange::Started { boss: b, mask: 209, .. }) if *b == boss),
            )
        });
        assert!(born < tagged && tagged < used && used < service && service < started);
        assert_eq!(scalar(&alice, 15), Some(SVal::Bool(true)));
        assert!(tier_fields(&alice, u64::from(n)).contains(&2));
        let delve = registry.delve(world).unwrap();
        assert!(delve.service().state().scalars.boss_phase);
    }

    /// The boss's death and the timers (plan D3b test 2): the ring's spots over 50 draws; the
    /// postpath's f4 and f14 tracking the clock, the bossphase's fixed; the death frame in order
    /// with the continue set, `QuestRewardsGranted` at P + (1.5, 0, 0.5), T.f9 = P, T.f10 and no
    /// f4/f14; the next record with its music, f4 and f14 tracking; a lair past its deadline:
    /// f18 false once with the challenge line, the stopped set with the sign and the NPC, the
    /// record still appended.
    #[test]
    fn the_boss_dies_and_the_timers_run_as_observed() {
        let (_store, mut registry, world) = world();
        let mut now = Instant::now();
        let ring = &data().ring;

        // The ring's rules over 50 draws, the vault set's spots.
        let instance_ref = instance(&mut registry, world);
        let centre = add(lair_point(0), ring.centre);
        for draw in 0..50_u64 {
            let mut placed = vec![centre];
            for name in data().sets.vault.iter().skip(1) {
                let radii = ring.radii(data().props[name].ring).unwrap();
                let spot = ring_spot(instance_ref, centre, radii, &placed, path::draw(1, &[draw]));
                let (dx, dz) = (spot[0] - centre[0], spot[2] - centre[2]);
                let r = dx.hypot(dz);
                assert!(r >= radii[0] && r <= radii[1] + 0.75, "{name} {draw}: {r}");
                assert!(on_floor(instance_ref, spot));
                for other in &placed {
                    let apart = (other[0] - spot[0]).hypot(other[2] - spot[2]);
                    assert!(apart >= ring.apart, "{name} {draw}: {apart}");
                }
                placed.push(spot);
            }
        }

        // Postpath: f4 and f14 track the clock.
        let lair = to_second(&mut registry, world, 0, &mut now);
        let (second, controller) = (lair.second.unwrap(), lair.controller.unwrap());
        let mut tracked = Vec::new();
        while tracked.len() < 2 {
            let events = tick(&mut registry, &mut now);
            let alice = told(&events, ALICE);
            if let Some(f14) = scalar(&alice, 14) {
                let world_s = world_now(&registry, world, now);
                let f4 = f64_of(scalar(&alice, 4));
                tracked.push((f64_of(Some(f14)) - world_s, f4 - world_s));
            }
        }
        assert!(tracked.iter().all(|&(f14, _)| (f14 - 180.0).abs() < 1e-9));
        assert!((tracked[0].1 - tracked[1].1).abs() < 1e-6, "{tracked:?}");

        // Bossphase: fixed.
        let _ = registry.delve_interaction(ALICE, second, 1, now);
        let _ = until(&mut registry, &mut now, 400, |registry, _| {
            tier(registry, world, 0).boss.is_some()
        });
        let boss = tier(&registry, world, 0).boss.unwrap();
        for _ in 0..80 {
            let events = tick(&mut registry, &mut now);
            let alice = told(&events, ALICE);
            assert!(scalar(&alice, 14).is_none() && scalar(&alice, 4).is_none());
        }

        // The death frame.
        let mut events = instance(&mut registry, world)
            .sim
            .admin_kill(boss, ALICE, now);
        events.extend(registry.tick(now));
        let alice = told(&events, ALICE);
        let kinds: Vec<Option<DeviceKind>> = (alice.iter())
            .filter_map(|event| match event {
                WorldEvent::Delve(DelveEvent::Spawn { record, .. }) => Some(record.kind),
                WorldEvent::MobSpawned(_) => Some(None),
                _ => None,
            })
            .collect();
        let want = [
            Some(DeviceKind::Chest { heavy: false }),
            Some(DeviceKind::Armorforge),
            Some(DeviceKind::Station),
            None,
            Some(DeviceKind::Deconstructor),
        ];
        assert_eq!(kinds, want);
        let deconstructor = alice.iter().find_map(|event| match event {
            WorldEvent::Delve(DelveEvent::Spawn { record, .. })
                if record.kind == Some(DeviceKind::Deconstructor) =>
            {
                Some(record.yaw)
            }
            _ => None,
        });
        assert_eq!(deconstructor, Some(Some(180.0)));
        let last_spawn = at(&alice, |event| {
            matches!(event, WorldEvent::Delve(DelveEvent::Spawn { record, .. })
                if record.kind == Some(DeviceKind::Deconstructor))
        });
        let complete = at(&alice, |event| info_of(event, &data().lines.complete));
        let p = lair_point(0);
        let rewards = at(&alice, |event| {
            matches!(event, WorldEvent::Delve(DelveEvent::Net { entity, part: Part::Lair(LairPart::Rewards(at)) })
                if *entity == controller && *at == [p[0] + 1.5, p[1], p[2] + 0.5])
        });
        let done = at(&alice, |event| {
            matches!(
                event,
                WorldEvent::Delve(DelveEvent::Net {
                    part: Part::Lair(LairPart::Done { count: 1, .. }),
                    ..
                })
            )
        });
        let continued = Requirement::post_boss_continue();
        let service = at(&alice, |event| {
            changes_of(event).is_some_and(|changes| {
                changes.contains(&ServiceChange::Requirement(continued.clone()))
            })
        });
        let spent = at(&alice, |event| dead(event, second));
        let flags = at(&alice, |event| {
            updated(event, controller, |part| {
                matches!(
                    part,
                    LairPart::QuestFlags {
                        done: Some(true),
                        running: None
                    }
                )
            })
        });
        let ended = at(&alice, |event| {
            updated(event, controller, |part| {
                matches!(part, LairPart::AssaultChange(AssaultChange::Ended { .. }))
            })
        });
        let order = [
            last_spawn, complete, rewards, done, service, spent, flags, ended,
        ];
        assert!(order.is_sorted(), "{order:?} {alice:#?}");
        assert!(scalar(&alice, 14).is_none() && scalar(&alice, 4).is_none());
        assert_eq!(scalar(&alice, 11), Some(SVal::Int(255)));
        let fields = tier_fields(&alice, 0);
        assert!(
            [3, 9, 10].iter().all(|num| fields.contains(num)),
            "{fields:?}"
        );
        let record = &registry.delve(world).unwrap().service().state().tiers[0];
        assert_eq!(record.f9, p.map(|v| v as i32));
        assert!(record.f10 > 0.0);

        // The next record, 0.11-1.21 s on, its f4 and f14 tracking.
        let died = now;
        let _ = until(&mut registry, &mut now, 1_300, |_, events| {
            events.iter().any(|out| {
                changes_of(&out.event).is_some_and(|changes| {
                    changes.iter().any(|change| {
                        matches!(change, ServiceChange::TiersAppended { from: 1, .. })
                    })
                })
            })
        });
        assert!(now - died >= Duration::from_millis(110));
        let next = plan::plan_of(instance(&mut registry, world), 1).unwrap();
        let music = &next.biome_row(&DelveData::builtin().plan).unwrap().music;
        let tiers = &registry.delve(world).unwrap().service().state().tiers;
        assert_eq!((&tiers[1].music, tiers.len()), (music, 2));
        let deadline = |registry: &Registry| {
            let scalars = &registry.delve(world).unwrap().service().state().scalars;
            scalars.deadline
        };
        let appended = deadline(&registry) - world_now(&registry, world, now);
        assert!((appended - 450.0).abs() < 1e-9);
        let before = deadline(&registry);
        let _ = until(&mut registry, &mut now, 1_500, |registry, _| {
            deadline(registry) > before
        });

        // Tier 1: its lair past its deadline in a challenge, its boss killed late.
        let delve = instance(&mut registry, world).delve.as_mut().unwrap();
        delve.service_mut().state_mut().scalars.mode = data().lines.challenge_mode;
        let lair = to_second(&mut registry, world, 1, &mut now);
        let _ = registry.delve_interaction(ALICE, lair.second.unwrap(), 1, now);
        let _ = until(&mut registry, &mut now, 400, |registry, _| {
            tier(registry, world, 1).boss.is_some()
        });
        let boss = tier(&registry, world, 1).boss.unwrap();
        now += Duration::from_secs(181);
        let events = until(&mut registry, &mut now, 2_000, |_, events| {
            scalar(&told(events, ALICE), 18).is_some()
        });
        let alice = told(&events, ALICE);
        assert_eq!(scalar(&alice, 18), Some(SVal::Bool(false)));
        let late = &data().lines.late_in_lair;
        assert_eq!(alice.iter().filter(|event| info_of(event, late)).count(), 1);
        for _ in 0..80 {
            let events = tick(&mut registry, &mut now);
            let alice = told(&events, ALICE);
            assert!(scalar(&alice, 18).is_none() && scalar(&alice, 14).is_none());
            assert!(!alice.iter().any(|event| info_of(event, late)));
        }
        let mut events = instance(&mut registry, world)
            .sim
            .admin_kill(boss, ALICE, now);
        events.extend(registry.tick(now));
        let alice = told(&events, ALICE);
        let kinds: Vec<Option<DeviceKind>> = (alice.iter())
            .filter_map(|event| match event {
                WorldEvent::Delve(DelveEvent::Spawn { record, .. }) => Some(record.kind),
                WorldEvent::MobSpawned(_) => Some(None),
                _ => None,
            })
            .collect();
        let want = [
            Some(DeviceKind::Chest { heavy: false }),
            Some(DeviceKind::Armorforge),
            Some(DeviceKind::CannotAdvanceSign),
            None,
            Some(DeviceKind::Deconstructor),
        ];
        assert_eq!(kinds, want);
        let npc = alice.iter().find_map(|event| match event {
            WorldEvent::MobSpawned(view) => Some(view),
            _ => None,
        });
        let npc = npc.unwrap();
        assert_eq!(npc.kind, "npc/delve/adventure_caverns_cannotadvance");
        // A delve birth: the host finds its giver by it (`adventures::delve_npc`).
        assert!(npc.delve.is_some());
        // The sign serves no use: its begin is cancelled to its player and those who see it.
        let sign = alice.iter().find_map(|event| match event {
            WorldEvent::Delve(DelveEvent::Spawn { entity, record, .. })
                if record.kind == Some(DeviceKind::CannotAdvanceSign) =>
            {
                Some(*entity)
            }
            _ => None,
        });
        let used = registry
            .delve_interaction(ALICE, sign.unwrap(), 7, now)
            .unwrap();
        let cancelled = |out: &Outgoing| {
            let to = crate::abilities::CancelTo::Viewers;
            matches!(out.event, WorldEvent::InteractionCancelled { counter: 7, to: told, .. } if told == to)
        };
        assert!(used.iter().all(cancelled) && used.iter().any(|out| out.to == ALICE));
        let stopped = Requirement::post_boss_stopped();
        assert!(
            alice.iter().any(|event| changes_of(event).is_some_and(
                |changes| changes.contains(&ServiceChange::Requirement(stopped.clone()))
            ))
        );
        let _ = until(&mut registry, &mut now, 1_300, |registry, _| {
            registry.delve(world).unwrap().service().state().tiers.len() == 3
        });
    }

    /// Plan D10's merged boss-death frame of a vault tier, through the lair: each of its set once
    /// in its order, the heavy chest with its health and tags and the vault with its lock (D6a's
    /// spawns, not bare ones), one storage chest; the armor forge's `OnDailyReset` its
    /// `forge_reset` on.
    #[test]
    fn a_vault_tiers_boss_death_stands_its_set_once_and_the_forge_resets() {
        let (_store, mut registry, world) = world();
        let mut now = Instant::now();
        let lair = to_second(&mut registry, world, 0, &mut now);
        let delve = instance(&mut registry, world).delve.as_mut().unwrap();
        let made = delve.plans.made(0).unwrap().clone();
        let vault = TierPlan {
            vault: true,
            ..made
        };
        delve.plans.set(&DelveData::builtin().plan, vault);
        let _ = registry.delve_interaction(ALICE, lair.second.unwrap(), 1, now);
        let _ = until(&mut registry, &mut now, 400, |registry, _| {
            tier(registry, world, 0).boss.is_some()
        });
        let boss = tier(&registry, world, 0).boss.unwrap();
        let mut events = instance(&mut registry, world)
            .sim
            .admin_kill(boss, ALICE, now);
        events.extend(registry.tick(now));
        let died = now;
        let alice = told(&events, ALICE);
        let spawns: Vec<(EntityId, &SpawnRecord)> = (alice.iter())
            .filter_map(|event| match event {
                WorldEvent::Delve(DelveEvent::Spawn { entity, record, .. }) => {
                    Some((*entity, record))
                }
                _ => None,
            })
            .collect();
        let kinds: Vec<DeviceKind> = spawns
            .iter()
            .filter_map(|(_, record)| record.kind)
            .collect();
        let want = [
            DeviceKind::Chest { heavy: true },
            DeviceKind::ShadowChest,
            DeviceKind::Armorforge,
            DeviceKind::Station,
            DeviceKind::Deconstructor,
            DeviceKind::PersonalChest,
            DeviceKind::ShadowkeyStation,
        ];
        assert_eq!(kinds, want);
        let parts = |kind: DeviceKind| {
            let found = spawns.iter().find(|(_, record)| record.kind == Some(kind));
            found.map(|(_, record)| record.parts.clone()).unwrap()
        };
        let heavy = parts(DeviceKind::Chest { heavy: true });
        assert!(
            heavy
                .iter()
                .any(|part| matches!(part, Part::Common(CommonPart::Health(_))))
        );
        assert!(
            heavy
                .iter()
                .any(|part| matches!(part, Part::Common(CommonPart::Tags(_))))
        );
        let locked = parts(DeviceKind::ShadowChest);
        assert!(
            locked
                .iter()
                .any(|part| matches!(part, Part::Loot(super::super::chests::LootPart::Lock(_))))
        );
        let instance = registry.instance(world).unwrap();
        let personal = (instance.devices())
            .filter(|(_, device)| device.kind == DeviceKind::PersonalChest)
            .count();
        assert_eq!(personal, 1);

        // The forge's OnDailyReset.
        let forge = spawns
            .iter()
            .find(|(_, record)| record.kind == Some(DeviceKind::Armorforge));
        let forge = forge.unwrap().0;
        let _ = until(&mut registry, &mut now, 400, |_, events| {
            events.iter().any(|out| {
                matches!(&out.event, WorldEvent::Delve(DelveEvent::Net { entity, part: Part::Lair(LairPart::DailyReset) })
                    if *entity == forge)
            })
        });
        let [low, high] = data().delays.forge_reset;
        let after = (now - died).as_millis() as u64;
        assert!((low..=high + 40).contains(&after), "{after}");
    }
}

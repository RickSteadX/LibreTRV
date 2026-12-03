//! The hourly challenge in the worlds: the run the shared [`Schedule`] gives a hub or an adventure
//! world, told to its players at their entry and live at its start and end, and each player's
//! statuses, kept in its profile's `extra` ([`CHALLENGES_KEY`]) and cached on its member from the
//! join.
//!
//! A dungeon chest of the run's biome scores for everyone it credits
//! ([`WorldHost::challenge_chests`]); each tier reached pays its claim, and the day's bonus while
//! one is left, in one frame, a coin game's tiers all in one ([`WorldHost::tiers_reached`]).
//!
//! Each world's players were last told one run, the world's [`Told`]: set at the first join, moved
//! only by [`WorldHost::follow_challenges`] at the tick, dropped with the world, so a joiner never
//! gets a second start. A run's start and end, and a new game day, are worked out in memory
//! from the stored record (the reading rules of [`Challenger`]) and never written: a player's
//! record is written only at a gain, a tier and an alert seen (a player who leaves without one
//! keeps its old f4 and f6 stored). Only players of TRV mastery
//! [`Schedule::min_mastery`] and up take part (FACT, `FUN_140638860`).
//!
//! An admin can start a run now, stop the one on, and show them: the hold is one [`Override`] cell
//! every host shares, which [`WorldHost::run_in`] reads first, so each world's next
//! [`WorldHost::follow_challenges`] tells the change.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use libretrv_admin::CHALLENGE_MINUTES_MAX;
use libretrv_admin::results::{ChallengeReport, ChallengeRun};
use libretrv_codec::RawMessage;
use libretrv_entity::{Delta, UpdateBuilder};
use libretrv_store::{AccountId, Actor, Store, WorldId, WorldKind};
use libretrv_world::worlds::ZoneLevel;
use libretrv_world::{CHALLENGE_REWARD, SessionId, WorldContent};
use serde::{Deserialize, Serialize};
use tracing::{error, warn};

use super::star_bar::BrokenChest;
use super::{Delivery, WorldHost, wallet};
use crate::protocol;
use crate::protocol::challenges::{ChallengesShown, RunShown, StatusShown};
use crate::world::content::{Claiming, Override, Run, Schedule, splitmix64};

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's challenge record.
pub(super) const CHALLENGES_KEY: &str = "challenges";

/// One challenge's status (FACT, the base status's three fields, `FUN_140636f50`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Status {
    key: String,
    /// The progress toward the level's goal.
    progress: i64,
    /// The level, from 1; above the highest, done.
    level: i64,
    /// The run id it was last reset for; not on the wire (ours: with a `tiers` row two worlds run
    /// two keys under one hour's id, so the record's one f4 cannot tell a key's old status).
    #[serde(default)]
    run: i64,
}

/// A player's challenges as its own 0x250 holds them: the record the store keeps, and what is
/// worked out from it in memory.
///
/// The reading rules: a stored `run` other than the running run's id resets the running key's
/// status to level 1, progress 0 (made at the end of the statuses when missing), and `seen` to ""
/// (FACT, `FUN_140638860`), and so does a status last reset for another run (ours, [`Status`]'s
/// `run`); a day whose end passed starts anew with one daily bonus (OBSERVED f5 1 in all 14
/// entries); a run's end clears what the player played (FACT, `FUN_1406387b0`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Challenger {
    /// f0, in first-play order (OBSERVED order, INFERRED rule).
    statuses: Vec<Status>,
    /// f4: the run id the statuses were last reset for.
    run: i64,
    /// f6: the key whose alert was seen in `run`.
    seen: String,
    /// When the game day of `daily_left` ends (11:00 UTC), Unix ms.
    day_ends: i64,
    /// f5 on that day.
    daily_left: i64,
    /// f3: the key it plays now, worked out at each entry and start.
    #[serde(skip)]
    key: String,
    /// f1: the bonus classes of the run it plays, drawn from its account and the run.
    #[serde(skip)]
    bonus: Vec<i64>,
}

/// Why an admin's `challenge.start` was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ChallengeRefusal {
    /// The key is not one of the built rotation's, which it names.
    #[error("not a challenge trvd runs; the rotation: {0}")]
    UnknownKey(String),
    /// The minutes are outside 1 to [`CHALLENGE_MINUTES_MAX`].
    #[error("minutes must be between 1 and {CHALLENGE_MINUTES_MAX}")]
    Minutes,
}

/// What a run's start changed of a [`Challenger`], for its own delta.
struct Began {
    /// The index of the status it reset or made, and the statuses' count after it.
    status: Option<(usize, usize)>,
    /// Whether its record was reset for the run, `seen` with it.
    reset: bool,
}

impl Challenger {
    /// Its day after `now`: when the day of its count has ended, one daily bonus on the day that
    /// ends next. Whether it started anew.
    fn roll_day(&mut self, now: i64) -> bool {
        if self.day_ends > now {
            return false;
        }
        let Some(ends) = libretrv_world::crafting::next_reset(wallet::DAILY, now) else {
            return false;
        };
        (self.day_ends, self.daily_left) = (ends, 1);
        true
    }

    /// Takes part in `run`, whose challenge has `levels` levels, with the bonus classes `bonus`:
    /// its record and the key's status reset for it unless they already are, then playing it unless
    /// its status is done.
    fn begin(&mut self, run: &Run, levels: usize, bonus: Vec<i64>) -> Began {
        let found =
            (self.statuses.iter()).position(|status| status.key.eq_ignore_ascii_case(&run.key));
        let stale = found.is_none_or(|at| self.statuses[at].run != run.starts_ms);
        let reset = self.run != run.starts_ms || stale;
        let mut changed = None;
        if stale {
            let at = found.unwrap_or_else(|| {
                let key = run.key.clone();
                self.statuses.push(Status {
                    key,
                    ..Status::default()
                });
                self.statuses.len() - 1
            });
            let count = self.statuses.len();
            let status = &mut self.statuses[at];
            if (status.progress, status.level) != (0, 1) || found.is_none() {
                changed = Some((at, count));
            }
            *status = Status {
                key: status.key.clone(),
                progress: 0,
                level: 1,
                run: run.starts_ms,
            };
        }
        if reset {
            self.seen.clear();
            self.run = run.starts_ms;
        }
        self.bonus = bonus;
        let highest = i64::try_from(levels).unwrap_or(i64::MAX);
        let done = (self.statuses.iter())
            .any(|s| s.key.eq_ignore_ascii_case(&run.key) && s.level > highest);
        self.key = if done { String::new() } else { run.key.clone() };
        Began {
            status: changed,
            reset,
        }
    }

    /// The end of the run of `key`, in memory: whether it played it, its f1, f3, f4 and f6 then
    /// cleared (FACT, `FUN_1406387b0`; OBSERVED the end also empties f1).
    fn end(&mut self, key: &str) -> bool {
        if self.key.is_empty() || !self.key.eq_ignore_ascii_case(key) {
            return false;
        }
        self.key.clear();
        self.bonus.clear();
        self.run = 0;
        self.seen.clear();
        true
    }

    fn status_shown(status: &Status) -> StatusShown {
        StatusShown {
            key: status.key.clone(),
            progress: status.progress,
            level: status.level,
        }
    }

    /// Its own 0x250.
    fn shown(&self) -> ChallengesShown {
        ChallengesShown {
            statuses: self.statuses.iter().map(Self::status_shown).collect(),
            bonus: self.bonus.clone(),
            key: self.key.clone(),
            run: self.run,
            daily_left: self.daily_left,
            seen: self.seen.clone(),
        }
    }

    /// The own update of the own entity `own` at a start `began`, f5 with it when the day
    /// `rolled` in the same tick.
    fn started(&self, own: u64, began: &Began, rolled: bool) -> Option<RawMessage> {
        let status = began.status.and_then(|(at, count)| {
            let shown = Self::status_shown(self.statuses.get(at)?);
            Some((at as u64, count as u64, shown))
        });
        let status = status
            .as_ref()
            .map(|(at, count, shown)| (*at, *count, shown));
        let seen = began.reset.then_some(self.seen.as_str());
        let daily = rolled.then_some(self.daily_left);
        let delta =
            protocol::challenges::started(&self.bonus, &self.key, self.run, seen, status, daily);
        let delta =
            delta.inspect_err(|error| warn!(%error, "a challenge's start could not be told"));
        Some(protocol::delta_update(own, &delta.ok()?))
    }
}

/// A tier of a challenge reached: the tier's level, its claim and its name key.
struct Reached {
    level: i64,
    claim: String,
    name: String,
}

impl Challenger {
    /// The next tier the status at `at` reaches by its progress, of the challenge of `levels`
    /// (FACT, `FUN_140635510`): when its progress reaches its level's goal, the goal is taken
    /// off and it goes up a level, to the highest + 1 (done), where its progress is 0.
    fn next_tier(
        &mut self,
        at: usize,
        levels: &[libretrv_content::tables::ChallengeLevel],
    ) -> Option<Reached> {
        let status = self.statuses.get_mut(at)?;
        let tier = levels.get(usize::try_from(status.level - 1).ok()?)?;
        // A goal below 1 is a file's mistake, taken as 1.
        let goal = tier.goal.max(1);
        if status.progress < goal {
            return None;
        }
        status.progress -= goal;
        let reached = Reached {
            level: status.level,
            claim: tier.claim.clone(),
            name: tier.name.clone(),
        };
        status.level += 1;
        if usize::try_from(status.level - 1).is_ok_and(|index| index >= levels.len()) {
            status.progress = 0;
        }
        Some(reached)
    }
}

/// What a world's players were last told of the hourly challenge.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Told {
    /// The run, `None` between runs.
    run: Option<Run>,
}

impl WorldHost {
    /// Runs the hourly challenges by `schedule` (trvd's is built once at the start and shared by
    /// every host; a host has none until given it).
    pub(crate) fn set_schedule(&mut self, schedule: Arc<Schedule>) {
        self.schedule = schedule;
    }

    /// Shares `cell`, the admin's hold on the schedule, with every other host given it.
    pub(crate) fn share_challenge_override(&mut self, cell: Arc<Mutex<Override>>) {
        self.challenge_override = cell;
    }

    /// The admin's hold; a poisoned cell is read as it was left, a plain value.
    fn held(&self) -> MutexGuard<'_, Override> {
        (self.challenge_override.lock()).unwrap_or_else(PoisonError::into_inner)
    }

    /// The run on at `wall` in `world` by the admin's hold, else the shared schedule: its tier's
    /// in an adventure world, the hub's in the hub and in a coin game's world (OBSERVED: the
    /// game's world shows the hub's run), none in any other (ours: the Shadow Tower's lobby and
    /// runs and the cornerstone worlds show the idle service).
    pub(super) fn run_in(&self, world: WorldId, wall: i64) -> Option<Run> {
        let world = self.registry.instance(world)?.world();
        let tier = match world.kind {
            WorldKind::Hub | WorldKind::Minigame => None,
            WorldKind::Adventure => world.tier.and_then(ZoneLevel::new),
            _ => return None,
        };
        self.schedule.run_with(&self.held(), wall, tier)
    }

    /// `run` as `world`'s 0x24E shows it at `now`: its start on the world's clock (negative when
    /// the world began after it; OBSERVED), how long it lasts, its key and id.
    fn run_shown(&self, world: WorldId, run: &Run, now: Instant) -> RunShown {
        let clock = self.clocks.get(&world).map_or(0.0, |clock| clock.at(now));
        let since = (self.registry.wall_ms(now) - run.starts_ms) as f64 / 1000.0;
        RunShown {
            start_world: clock - since,
            lasts_s: (run.ends_ms - run.starts_ms) as f32 / 1000.0,
            key: run.key.clone(),
            start_ms: run.starts_ms,
        }
    }

    /// The service update of `world`'s run `run`; `None` when the entry holds no
    /// `challengeservice`.
    fn service_update(
        &self,
        world: WorldId,
        run: Option<&Run>,
        now: Instant,
    ) -> Option<RawMessage> {
        let wire = protocol::challenges::CHALLENGE_SERVICE_COMPONENT;
        let service = self.entry.service_holding(wire)?;
        let shown = run.map(|run| self.run_shown(world, run, now));
        Some(protocol::challenges::service_update(
            service,
            shown.as_ref(),
        ))
    }

    /// The bonus classes `account`'s player draws for the run `run`: [`Schedule::bonus_classes`]
    /// distinct ones among the classes trvd serves, the same at each draw (ours; the exe
    /// draws among class ids 0 to 17 less a list not read).
    fn bonus_classes(&self, account: AccountId, run: &Run) -> Vec<i64> {
        let mut pool: Vec<i64> = self.classes.iter().map(|(wire, _)| wire).collect();
        pool.sort_unstable();
        let mut seed = account.0.cast_unsigned().rotate_left(32) ^ run.starts_ms.cast_unsigned();
        let mut drawn = Vec::new();
        while drawn.len() < self.schedule.bonus_classes(&run.key) && !pool.is_empty() {
            seed = splitmix64(seed);
            let at = usize::try_from(seed % pool.len() as u64).unwrap_or(0);
            drawn.push(pool.remove(at));
        }
        drawn
    }

    /// The levels of the challenge `key` in the install's table.
    fn levels_of(&self, key: &str) -> usize {
        let table = &self.registry.content().challenges;
        table.get(key).map_or(0, |challenge| challenge.levels.len())
    }

    /// `account`'s player of mastery level `mastery` begins `run`, its record `challenger`.
    fn begin(
        &self,
        challenger: &mut Challenger,
        account: AccountId,
        mastery: u32,
        run: &Run,
    ) -> Option<Began> {
        if mastery < self.schedule.min_mastery() {
            return None;
        }
        let bonus = self.bonus_classes(account, run);
        Some(challenger.begin(run, self.levels_of(&run.key), bonus))
    }

    /// `account`'s challenge record for its player of mastery level `mastery` entering `world`
    /// (module docs): read by the reading rules against the run `world`'s players were told,
    /// which the first join sets; `None` when the stored one does not read, its player then
    /// taking no part, and nothing written over it.
    pub(super) fn challenger_at_join(
        &mut self,
        store: &mut Store,
        account: AccountId,
        world: WorldId,
        mastery: u32,
    ) -> Option<Challenger> {
        let wall = self.registry.wall_ms(Instant::now());
        if !self.challenge_runs.contains_key(&world) {
            let told = Told {
                run: self.run_in(world, wall),
            };
            self.challenge_runs.insert(world, told);
        }
        let Some(mut challenger) = self.read_extra::<Challenger>(store, account, CHALLENGES_KEY)
        else {
            warn!("a player's challenges did not read; it takes no part in them");
            return None;
        };
        challenger.roll_day(wall);
        let run = self
            .challenge_runs
            .get(&world)
            .and_then(|told| told.run.clone());
        if let Some(run) = run {
            self.begin(&mut challenger, account, mastery, &run);
        }
        Some(challenger)
    }

    /// What `session`'s player's own 0x250 shows; `None` when its record did not read.
    pub(super) fn challenges_shown(&self, session: SessionId) -> Option<ChallengesShown> {
        let member = self.members.get(&session)?;
        Some(member.challenger.as_ref()?.shown())
    }

    /// The `challengeservice`'s 0x24E for `session`'s player entering its world now: the run its
    /// world's players were told, else the idle body.
    pub(crate) fn challenge_service(&self, session: SessionId) -> Option<Vec<u8>> {
        let world = self.registry.world_of(session)?;
        let told = self.challenge_runs.get(&world);
        let run = told.and_then(|told| told.run.as_ref());
        let shown = run.map(|run| self.run_shown(world, run, Instant::now()));
        Some(protocol::challenges::service_body(shown.as_ref()))
    }

    /// Each world's run against what its players were told (module docs): at a change, the old
    /// run's end and the new one's start for each of them, in memory, one frame each, its own
    /// delta first, then the service update; then each player whose game day ended gets its new
    /// daily bonus, told and not written. Nothing is stored.
    pub(super) fn follow_challenges(&mut self, now: Instant) {
        let wall = self.registry.wall_ms(now);
        let worlds: Vec<WorldId> = self.challenge_runs.keys().copied().collect();
        let mut rolled = Vec::new();
        for world in worlds {
            let run = self.run_in(world, wall);
            let Some(told) = self.challenge_runs.get(&world) else {
                continue;
            };
            if told.run == run {
                continue;
            }
            let before = told.run.clone();
            self.challenge_runs.insert(world, Told { run: run.clone() });
            let service = self.service_update(world, run.as_ref(), now);
            let sessions: Vec<SessionId> = (self.members.keys().copied())
                .filter(|session| self.registry.world_of(*session) == Some(world))
                .collect();
            for session in sessions {
                let mut frame = self.turn_run(session, before.as_ref(), run.as_ref(), wall);
                rolled.push(session);
                frame.extend(service.clone());
                if !frame.is_empty() {
                    self.deliver_frame(session, frame, Delivery::Reliable);
                }
            }
        }
        self.new_challenge_days(wall, &rolled);
    }

    /// `session`'s player's own deltas of a run's change from `before` to `after` at `wall`: the
    /// end of the one it played, then its start of the next, with the day it rolled.
    fn turn_run(
        &mut self,
        session: SessionId,
        before: Option<&Run>,
        after: Option<&Run>,
        wall: i64,
    ) -> Vec<RawMessage> {
        let Some(member) = self.members.get(&session) else {
            return Vec::new();
        };
        let (account, own, mastery) = (member.account, member.entity.0, member.mastery.level);
        let Some(mut challenger) = member.challenger.clone() else {
            return Vec::new();
        };
        let mut frame = Vec::new();
        if before.is_some_and(|run| challenger.end(&run.key)) {
            match protocol::challenges::ended() {
                Ok(delta) => frame.push(protocol::delta_update(own, &delta)),
                Err(error) => warn!(%error, "a challenge's end could not be told"),
            }
        }
        let rolled = challenger.roll_day(wall);
        let began = after.and_then(|run| self.begin(&mut challenger, account, mastery, run));
        let start = began
            .as_ref()
            .and_then(|began| challenger.started(own, began, rolled));
        match start {
            Some(start) => frame.push(start),
            None if rolled => frame.extend(daily_left_update(own, challenger.daily_left)),
            None => {}
        }
        if let Some(member) = self.members.get_mut(&session) {
            member.challenger = Some(challenger);
        }
        frame
    }

    /// The players whose game day ended, but those of `told` this tick, each with its new daily
    /// bonus, told as f5 and not written.
    fn new_challenge_days(&mut self, wall: i64, told: &[SessionId]) {
        let mut days = Vec::new();
        for (session, member) in &mut self.members {
            let Some(challenger) = member.challenger.as_mut() else {
                continue;
            };
            if !told.contains(session) && challenger.roll_day(wall) {
                days.extend(
                    daily_left_update(member.entity.0, challenger.daily_left)
                        .map(|m| (*session, m)),
                );
            }
        }
        for (session, message) in days {
            self.deliver_frame(session, vec![message], Delivery::Reliable);
        }
    }

    /// `session`'s player's client saw the challenge alert: while it plays a run whose
    /// alert it had not seen, f6 is the run's key, stored and told; otherwise nothing, and no
    /// error (OBSERVED: no answer while they were equal).
    pub(crate) fn challenge_alert_seen(&mut self, store: &mut Store, session: SessionId) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, own) = (member.account, member.entity.0);
        let Some(mut challenger) = member.challenger.clone() else {
            return;
        };
        if challenger.key.is_empty() || challenger.seen == challenger.key {
            return;
        }
        challenger.seen = challenger.key.clone();
        let record = serde_json::to_value(&challenger).unwrap_or_default();
        let stored = store
            .profile()
            .set_extras(account, &[(CHALLENGES_KEY, &record)]);
        if let Err(error) = stored {
            warn!(%error, "a player's challenge alert seen was not stored");
            return;
        }
        let told = protocol::challenges::seen(&challenger.seen);
        if let Some(member) = self.members.get_mut(&session) {
            member.challenger = Some(challenger);
        }
        match told {
            Ok(delta) => {
                let update = protocol::delta_update(own, &delta);
                self.deliver_frame(session, vec![update], Delivery::Reliable);
            }
            Err(error) => warn!(%error, "a challenge alert seen could not be told"),
        }
    }

    /// The hourly challenge's points of the dungeon chests broken: a chest of a role
    /// data/challenges.yaml counts, of one of the run's biomes, in a world running it,
    /// worth its tier's points, scores for each player it credits.
    pub(super) fn challenge_chests(&mut self, store: &mut Store, chests: &[BrokenChest]) {
        let wall = self.registry.wall_ms(Instant::now());
        for &(by, role, at, biome) in chests {
            if !self.schedule.counts(role) {
                continue;
            }
            let Some(world) = self.registry.world_of(by) else {
                continue;
            };
            let Some(run) = self.run_in(world, wall) else {
                continue;
            };
            let tier = self.registry.instance(world);
            let Some(tier) =
                tier.and_then(|instance| instance.world().tier.and_then(ZoneLevel::new))
            else {
                continue;
            };
            let in_biome = self.schedule.biomes(&run.key).is_some_and(|biomes| {
                biomes.is_empty() || biome.is_some_and(|biome| biomes.contains(&biome))
            });
            let points = self.schedule.points(tier);
            if !in_biome || points <= 0 {
                continue;
            }
            for session in self.registry.chest_credited(by, at) {
                self.score_challenge(store, session, &run, tier, points, wall);
            }
        }
    }

    /// `session`'s player scores `points` in `run` in a world of zone level `tier` at `wall`, times
    /// [`Schedule::bonus_factor`] in one of its bonus classes (FACT, `FUN_1406369b0`): when it
    /// plays the run, its status is not done and its level counts at the tier (FACT,
    /// `FUN_140635940`), as [`WorldHost::progress`] gains it.
    fn score_challenge(
        &mut self,
        store: &mut Store,
        session: SessionId,
        run: &Run,
        tier: ZoneLevel,
        points: i64,
        wall: i64,
    ) {
        let content = Arc::clone(self.registry.content());
        let Some(challenge) = content.challenges.get(&run.key) else {
            return;
        };
        let class = self.active_class(session);
        let class = class.and_then(|class| self.classes.wire(class));
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let Some(challenger) = member.challenger.clone() else {
            return;
        };
        let plays =
            challenger.run == run.starts_ms && challenger.key.eq_ignore_ascii_case(&run.key);
        let at = (challenger.statuses.iter())
            .position(|status| status.key.eq_ignore_ascii_case(&run.key));
        let Some(at) = at.filter(|_| plays) else {
            return;
        };
        let level = challenger.statuses[at].level;
        let open = usize::try_from(level - 1).is_ok_and(|index| index < challenge.levels.len());
        if !open || !self.schedule.gate_ok(level, tier) {
            return;
        }
        let bonus = class.is_some_and(|class| challenger.bonus.contains(&class));
        let points = if bonus {
            points.saturating_mul(self.schedule.bonus_factor())
        } else {
            points
        };
        let gain = Gain {
            points,
            wall,
            together: false,
        };
        self.progress(store, session, challenger, (at, &run.key), gain);
    }

    /// `session`'s player of the record `challenger` gains its points on its status at `at` of the
    /// challenge `key`: below a tier the gain is stored and told; each tier reached is paid
    /// ([`WorldHost::tiers_reached`]), in a frame of its own or, for a coin game's, all together.
    fn progress(
        &mut self,
        store: &mut Store,
        session: SessionId,
        mut challenger: Challenger,
        (at, key): (usize, &str),
        Gain {
            points,
            wall,
            together,
        }: Gain,
    ) {
        let content = Arc::clone(self.registry.content());
        let Some(challenge) = content.challenges.get(key) else {
            return;
        };
        let Some((account, own)) = (self.members.get(&session)).map(|m| (m.account, m.entity.0))
        else {
            return;
        };
        let rolled = challenger.roll_day(wall);
        let status = &mut challenger.statuses[at];
        status.progress = status.progress.saturating_add(points);
        let Some(mut tier) = challenger.next_tier(at, &challenge.levels) else {
            let record = serde_json::to_value(&challenger).unwrap_or_default();
            let stored = store
                .profile()
                .set_extras(account, &[(CHALLENGES_KEY, &record)]);
            if let Err(error) = stored {
                warn!(%error, "a player's challenge progress was not stored");
                return;
            }
            let daily = rolled.then_some(challenger.daily_left);
            let told = status_update(own, &challenger, at, daily);
            if let Some(member) = self.members.get_mut(&session) {
                member.challenger = Some(challenger);
            }
            if let Some(update) = told {
                self.deliver_frame(session, vec![update], Delivery::Reliable);
            }
            return;
        };
        if together {
            let mut tiers = vec![tier];
            tiers.extend(std::iter::from_fn(|| {
                challenger.next_tier(at, &challenge.levels)
            }));
            self.tiers_reached(store, session, challenger, (at, key), &tiers);
            return;
        }
        // Each tier commits with its claims, the record after it as their mark; a refused one
        // leaves the member's record as the last paid left it.
        while let Some(mut paid) = self.tiers_reached(
            store,
            session,
            challenger,
            (at, key),
            std::slice::from_ref(&tier),
        ) {
            match paid.next_tier(at, &challenge.levels) {
                Some(next) => (challenger, tier) = (paid, next),
                None => break,
            }
        }
    }

    /// A coin game of the run `run` ended for `session`'s player with `reached` of its levels'
    /// thresholds met: its status of the run's key gains a level for each one past those it
    /// holds, each paid at once ([`WorldHost::progress`]; FACT: a minigame level's goal is 1, its
    /// threshold in the goal; OBSERVED: the levels paid in one frame at the end). No zone level
    /// gates it (OBSERVED: levels 3 and 4 paid in the game's world, which has none), and a run
    /// that ended while the game ran still pays (OBSERVED once); a player who holds no status of
    /// the run gets one (ours). Only from TRV mastery [`Schedule::min_mastery`].
    pub(super) fn pay_minigame(
        &mut self,
        store: &mut Store,
        session: SessionId,
        run: &Run,
        reached: usize,
    ) {
        let wall = self.registry.wall_ms(Instant::now());
        let levels = self.levels_of(&run.key);
        let Some(member) = self.members.get(&session) else {
            return;
        };
        if member.mastery.level < self.schedule.min_mastery() {
            return;
        }
        let Some(mut challenger) = member.challenger.clone() else {
            return;
        };
        let of_run = |challenger: &Challenger| {
            (challenger.statuses.iter()).position(|status| {
                status.key.eq_ignore_ascii_case(&run.key) && status.run == run.starts_ms
            })
        };
        if of_run(&challenger).is_none() {
            challenger.begin(run, levels, Vec::new());
        }
        let Some(at) = of_run(&challenger) else {
            return;
        };
        let held = usize::try_from(challenger.statuses[at].level - 1).unwrap_or(0);
        let gain = reached.min(levels).saturating_sub(held);
        if gain == 0 {
            return;
        }
        let points = i64::try_from(gain).unwrap_or(0);
        let gain = Gain {
            points,
            wall,
            together: true,
        };
        self.progress(store, session, challenger, (at, &run.key), gain);
    }

    /// `session`'s player reached `tiers` of the challenge `key` (FACT, `FUN_1406392b0`), its
    /// record then `after`, the status at `at`, all paid in one frame: per tier `OnLevelCompleted
    /// (key, level)`, then `OnDailyBonusGranted ()` when the day's bonus claim was paid with it
    /// while one was left; the tiers' claims and bonuses each as many times as the day gives it
    /// ([`WorldHost::claim_copies`]), committed with `after` as their mark. One tier alone: then
    /// the goods, the receipts and the status with f5, and one `$ChallengeRewardFormat` line per
    /// claim (the order after the event ours). Several, a coin game's end: one own update, the
    /// status with f5 then the receipts, and no line (OBSERVED aw, coin.md section 6). Counts
    /// Challenges Completed per tier. A give refused for any reason but room commits nothing and
    /// gives `None`.
    fn tiers_reached(
        &mut self,
        store: &mut Store,
        session: SessionId,
        mut after: Challenger,
        (at, key): (usize, &str),
        tiers: &[Reached],
    ) -> Option<Challenger> {
        let content = Arc::clone(self.registry.content());
        let member = self.members.get(&session)?;
        let (account, own, patron) = (member.account, member.entity.0, member.patron.is_some());
        let daily = content.challenges.daily_claim(key).to_owned();
        let daily = content.claims.get(&daily).is_some().then_some(daily);
        let (mut keys, mut events) = (Vec::new(), Vec::new());
        for tier in tiers {
            events.push(protocol::challenges::level_completed(own, key, tier.level));
            let bonus = daily.as_ref().filter(|_| after.daily_left > 0);
            if bonus.is_some() {
                after.daily_left -= 1;
                events.push(protocol::challenges::daily_bonus_granted(own));
            }
            for claim in bonus.into_iter().chain([&tier.claim]) {
                let copies = self.claim_copies(claim, patron);
                keys.extend(std::iter::repeat_n(claim.clone(), copies));
            }
        }
        let record = serde_json::to_value(&after).unwrap_or_default();
        let marks = [(CHALLENGES_KEY, &record)];
        let gave = self.give_claim(store, account, &keys, Claiming::Items, &marks);
        let gave = gave
            .inspect_err(|error| warn!(?error, key, "a challenge tier's claims were not given"))
            .ok()?;
        let mut frame = events;
        let parked = gave.update.is_none() && gave.added.is_none();
        let status = status_delta(&after, at, Some(after.daily_left));
        match tiers {
            [tier] => {
                frame.extend(gave.update);
                frame.extend(gave.added.map(|added| protocol::delta_update(own, &added)));
                frame.extend(status.map(|status| protocol::delta_update(own, &status)));
                let extra = gave.doubled.as_ref().map(|doubled| doubled.extra.clone());
                frame.extend(reward_lines(&content, &keys, &tier.name, extra));
            }
            _ => {
                let mut update = UpdateBuilder::new();
                for delta in status.iter().chain(&gave.added) {
                    update.push_delta(delta);
                }
                frame.push(protocol::entity_update(own, &[update.bytes()]));
                frame.extend(gave.update);
            }
        }
        if let Some(member) = self.members.get_mut(&session) {
            // Nothing to tell: its claims wait hidden for the next chest.
            member.hidden |= parked;
            member.challenger = Some(after.clone());
        }
        for _ in tiers {
            self.count_challenge(session);
        }
        self.deliver_doubled(session, frame, gave.doubled.into_iter().collect());
        Some(after)
    }

    /// Forgets what `world`'s players were told, the world ended.
    pub(super) fn forget_challenge(&mut self, world: WorldId) {
        self.challenge_runs.remove(&world);
    }

    /// `challenge.show`: the runs on now, each with the hub and the zone levels it runs in, whether
    /// an admin's start or stop holds, the next scheduled start and the rotation.
    pub(crate) fn challenge_report(&self) -> ChallengeReport {
        let wall = self.registry.wall_ms(Instant::now());
        let held = self.held().clone();
        let mut runs: Vec<ChallengeRun> = Vec::new();
        let levels = (0..=ZoneLevel::MAX.get()).filter_map(ZoneLevel::new);
        for tier in std::iter::once(None).chain(levels.map(Some)) {
            let Some(run) = self.schedule.run_with(&held, wall, tier) else {
                continue;
            };
            let same = |shown: &ChallengeRun| shown.key == run.key && shown.starts == run.starts_ms;
            let at = runs.iter().position(same).unwrap_or_else(|| {
                runs.push(ChallengeRun {
                    key: run.key.clone(),
                    starts: run.starts_ms,
                    ends: run.ends_ms,
                    hub: false,
                    zone_levels: Vec::new(),
                });
                runs.len() - 1
            });
            match tier {
                None => runs[at].hub = true,
                Some(tier) => runs[at].zone_levels.push(tier.get()),
            }
        }
        ChallengeReport {
            runs,
            forced: matches!(&held, Override::Run(run) if wall < run.ends_ms),
            stopped_until: match held {
                Override::Stopped { until_ms } if wall < until_ms => Some(until_ms),
                _ => None,
            },
            next_start: self.schedule.next_start(wall),
            rotation: self.schedule.keys().map(str::to_owned).collect(),
        }
    }

    /// `challenge.start` by `actor`: the rotation's `key` runs from now for `minutes` (a scheduled
    /// run's length without them) in every hub and adventure world, a fresh run that resets each
    /// player's status of it; audited. One that ends inside a scheduled window hands back to the
    /// scheduled run, another run id, so a player's status of its key resets again and its tiers
    /// can pay a second time that hour (an admin's doing only).
    pub(crate) fn start_challenge(
        &mut self,
        store: &mut Store,
        actor: Actor,
        key: &str,
        minutes: Option<u32>,
    ) -> Result<ChallengeReport, ChallengeRefusal> {
        let Some(key) = self.schedule.key(key).map(str::to_owned) else {
            let rotation: Vec<&str> = self.schedule.keys().collect();
            return Err(ChallengeRefusal::UnknownKey(rotation.join(", ")));
        };
        let lasts_ms = match minutes {
            None => self.schedule.lasts_ms(),
            Some(minutes @ 1..=CHALLENGE_MINUTES_MAX) => i64::from(minutes) * 60_000,
            Some(_) => return Err(ChallengeRefusal::Minutes),
        };
        let wall = self.registry.wall_ms(Instant::now());
        let (target, note) = (
            format!("challenge:{key}"),
            format!("minutes:{}", lasts_ms / 60_000),
        );
        *self.held() = Override::Run(Run {
            key,
            starts_ms: wall,
            ends_ms: wall + lasts_ms,
        });
        audit_challenge(store, actor, "challenge.start", &target, &note);
        Ok(self.challenge_report())
    }

    /// `challenge.stop` by `actor`: an admin's run ended, and a scheduled run on now kept off until
    /// its own end; audited.
    pub(crate) fn stop_challenge(&mut self, store: &mut Store, actor: Actor) -> ChallengeReport {
        let wall = self.registry.wall_ms(Instant::now());
        *self.held() = match self.schedule.window_ends(wall) {
            Some(until_ms) => Override::Stopped { until_ms },
            None => Override::None,
        };
        audit_challenge(store, actor, "challenge.stop", "challenge", "");
        self.challenge_report()
    }
}

/// Writes the audit row of an admin's `action` on the challenge `target`, logging a failure.
fn audit_challenge(store: &mut Store, actor: Actor, action: &str, target: &str, note: &str) {
    if let Err(error) = crate::admin::audit(store, actor, action, target, note) {
        error!(%error, action, "the audit row of a challenge change could not be written");
    }
}

/// The own update of `challenger`'s status at `at` of the own entity `own`, f5 `daily` with it.
fn status_update(
    own: u64,
    challenger: &Challenger,
    at: usize,
    daily: Option<i64>,
) -> Option<RawMessage> {
    let delta = status_delta(challenger, at, daily)?;
    Some(protocol::delta_update(own, &delta))
}

/// The 0x250 delta of `challenger`'s status at `at`, f5 `daily` with it.
fn status_delta(challenger: &Challenger, at: usize, daily: Option<i64>) -> Option<Delta> {
    let status = Challenger::status_shown(challenger.statuses.get(at)?);
    let count = challenger.statuses.len() as u64;
    let delta = protocol::challenges::progressed(at as u64, count, &status, daily);
    delta
        .inspect_err(|error| warn!(%error, "a challenge's progress could not be told"))
        .ok()
}

/// A gain of challenge points at `wall`, its tiers paid `together` (a coin game's).
struct Gain {
    points: i64,
    wall: i64,
    together: bool,
}

/// The system lines of a tier's claims `keys` (each key once per copy) of the tier named by the
/// name key `tier`: per claim and item, `$ChallengeRewardFormat` with {0} the item's name, {1} its
/// count over the copies and {2} the challenge's name. The `extra` count of an item the Dragon
/// Coin Boosts added is shared over its lines by their counts, so they add up to what was paid.
fn reward_lines(
    content: &WorldContent,
    keys: &[String],
    tier: &str,
    extra: Option<BTreeMap<String, u32>>,
) -> Vec<RawMessage> {
    let text = |key: &str| {
        content
            .names
            .get(key)
            .cloned()
            .unwrap_or_else(|| key.to_owned())
    };
    let mut claims: Vec<(&str, u32)> = Vec::new();
    for key in keys {
        match claims.iter_mut().find(|(claim, _)| claim == key) {
            Some((_, copies)) => *copies += 1,
            None => claims.push((key, 1)),
        }
    }
    let format = text(CHALLENGE_REWARD);
    let challenge = text(tier);
    let items: Vec<(&String, u32)> = (claims.into_iter())
        .flat_map(|(key, copies)| {
            let claim = content.claims.get(key);
            let items = claim.map_or(&[][..], |claim| &claim.items[..]);
            items
                .iter()
                .map(move |(item, count)| (item, count.saturating_mul(copies)))
        })
        .collect();
    // An item's extra shared over its lines by their counts, the rest on its last.
    let extra = extra.unwrap_or_default();
    let mut left: BTreeMap<&str, (u32, u32)> = BTreeMap::new();
    for (item, count) in &items {
        let entry = left.entry(item.as_str()).or_default();
        entry.0 = entry.0.saturating_add(*count);
    }
    for (item, (_, added)) in &mut left {
        *added = extra.get(*item).copied().unwrap_or_default();
    }
    let items = items.into_iter().map(|(item, count)| {
        let Some((total, added)) = left.get_mut(item.as_str()) else {
            return (item, count);
        };
        let share = match *total {
            total if total <= count => *added,
            total => (u64::from(*added) * u64::from(count) / u64::from(total)) as u32,
        };
        (*total, *added) = (total.saturating_sub(count), *added - share);
        (item, count.saturating_add(share))
    });
    let lines = items.map(|(item, count)| {
        let name = content
            .items
            .get(item)
            .map_or_else(|| item.clone(), |item| text(&item.name_key));
        let line = format
            .replace("{0}", &name)
            .replace("{1}", &count.to_string());
        protocol::world_line(&line.replace("{2}", &challenge))
    });
    lines.collect()
}

/// The own update of the daily-bonus count `left` of the own entity `own`.
fn daily_left_update(own: u64, left: i64) -> Option<RawMessage> {
    let delta = protocol::challenges::daily_left(left);
    let delta = delta.inspect_err(|error| warn!(%error, "a challenge day could not be told"));
    Some(protocol::delta_update(own, &delta.ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two worlds running two keys under one hour's id (a `tiers` row): entering the second resets
    /// its key's status from an earlier run, and coming back keeps the first key's progress.
    #[test]
    fn a_second_key_in_the_same_hour_starts_from_nothing() {
        let run = |key: &str| Run {
            key: key.to_owned(),
            starts_ms: 14,
            ends_ms: 15,
        };
        let status = |key: &str, progress, run| Status {
            key: key.to_owned(),
            progress,
            level: 2,
            run,
        };
        let mut challenger = Challenger {
            statuses: vec![status("x_quest", 3, 0), status("y_quest", 9, 7)],
            ..Challenger::default()
        };
        challenger.begin(&run("x_quest"), 3, Vec::new());
        challenger.statuses[0].progress = 4;
        let began = challenger.begin(&run("y_quest"), 3, Vec::new());
        assert_eq!(began.status, Some((1, 2)));
        assert_eq!(
            (
                challenger.statuses[1].progress,
                challenger.statuses[1].level
            ),
            (0, 1)
        );
        let began = challenger.begin(&run("x_quest"), 3, Vec::new());
        assert_eq!(began.status, None);
        assert_eq!(challenger.statuses[0].progress, 4);
        assert_eq!(challenger.run, 14);
    }
}

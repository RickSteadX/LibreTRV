//! The threads in the worlds, the golden thread first (`libretrv_world::golden_thread`): each
//! player's steps are held in its adventures' record (`adventures`), given at its join, moved by
//! what it does and told in the same 0x23A deltas as its adventures.
//!
//! What moves a step, each fed as an [`Event`] to every objective the player holds:
//!
//! | Step type | Hook |
//! |---|---|
//! | `interacted` | a `BeginOrQueueInteraction` on a world entity, by its prefab ([`WorldHost::subject_prefab`]), before whatever else answers it |
//! | `activeUI` | `SendEventActiveUI (window)` on the own 0x23A ([`WorldHost::active_ui`]) |
//! | `requestWorld` | the first `MovementUpdate` of a world entry, its kind (a delve's `Delve`) and zone level ([`WorldHost::world_entered`]) |
//! | `craftingComplete`, `professionRank` | each step of a craft that made items, by its recipe and its station's prefab ([`WorldHost::station_prefab`]), and the profession ranks it reached ([`WorldHost::crafted_objectives`]) |
//! | `equipped` | an equip of gear, by the slot types it bound ([`WorldHost::equipped_objectives`]); a collectable chosen in the collections window, a style among them, by its `KCollectionType` |
//! | `itemconsumed` | a lockbox opened or a box used, by its prefab ([`WorldHost::consumed_objectives`]) |
//! | `mounttype` | a mount summoned (`WorldHost::ride`) |
//! | `cornerstoneClaimed` | a plot claimed (`plots`) |
//! | `itemacquired`, `quest`, `metric` | as adventures' (`adventures`, `tally`); a craft's results count as `itemacquired` |
//! | `starterclass` | the tutorial picker's `SetStarterClassSelected` once a class was picked (`starter`) |
//! | `statTotal` | the player's power rank at each change (`tally`), the one stat a step names |
//! | `classlevel`, `mastery` | the highest class level after each level change (`WorldHost::follow_level`), the TRV mastery level at each rise (`progress`); either held at the player's standing |
//! | `quest` | a quest chest's credit (`tally`), unnamed, at the world's zone level; a delve boss's death, its quest named ([`WorldHost::delve_quests_done`]) |
//! | `equipGem` | a gem socketed (`WorldHost::gem_request`) |
//! | `itemUpgrade`, `upgradematerial` | a forge's upgrade, by its `KItemUpgradeType` and the materials its cost took (`forge`) |
//! | `subclassequipped` | a subclass set (`subclass`) |
//! | `tomelevel` | a tome's fill at a quest chest (`star_bar`) |
//! | `collectionUnlock` | a collectable unlocked in play, by its type and key (`unlocks`) |
//! | `trigger` | an effect holding an objective trigger (0x392) on the player, by its key ([`WorldHost::objective_effect`]) |
//! | `jump`, `walk` | each `BeginJumpWithId`; the blocks moved, told each [`WALK_STEP`] |
//! | `challengeCompleted` | a level of an hourly challenge reached (`tally`) |
//! | `mount` (a set's part) | as `mounttype` |
//! | `tutorialstory`, `bomberroyale` | the tutorial popups' events ([`WorldHost::tutorial_popup_shown`]) |
//! | `classprestigelevel`, `clubMembership`, `emailoptinstatus` | the highest Paragon level (`tally`), the clubs' count at a badge change, `world.email_opt_in` at the join; each held at the player's standing (no install objective uses them) |
//! | `itemdeconstructed`, `deconstructlocked`, `quickslotmode` | the Loot Collector's take (`tally`) and lock (`deconstruct`), a `SetMode` (no install objective uses them) |
//!
//! The effect 0x854 (103-475, the welcome-back one) gives a thread trvd runs that names one of its
//! steps again from its first step and lets go of another thread's held steps it names, and 0x856
//! tracks the step it names ([`WorldHost::objective_effect`]). At a step's completion the
//! TitleService's titles whose rule is a `personalobjective` of it are granted (the expertise
//! threads' last steps; FACT, the service's rules), with no catch-up for steps done before.
//!
//! The begin on a `scriptable` NPC (a Qubesly), the Rally Blade or a hub board stands unanswered,
//! as the official server left it (OBSERVED, 3 of 3 Qubesly begins, the Rally Blade's and the
//! boards'; data/golden_thread.yaml `unanswered`): the step's completion is the answer.
//!
//! A step's completion is an adventure's (`adventures`), with its class experience told first
//! (OBSERVED: `GrantExperience` led the completion's frame; data/golden_thread.yaml
//! `experience`, divided by `xp.slowdown`) and the next step held and tracked in its own delta.
//!
//! At its join an account without a thread's state is given it: an account made under the
//! official new-account start ([`new_start`]) holds the start step with every step before it done,
//! or, when it begins in the tutorial (`world.tutorial`), the thread's first step, the starter
//! class's; any other has the whole thread done (ours: an account older than the guide gets no guide;
//! `trvctl goldenthread reset` gives it back). Its tutorial is pending until it completes the
//! hub's arrival ([`tutorial_pending`]), which a tutorial world's assignment reads.

use std::sync::Arc;
use std::time::Instant;

use libretrv_codec::RawMessage;
use serde::Deserialize;

use libretrv_content::tables::{Objective, ObjectiveChange, profession, recipe_item_type};
use libretrv_store::{AccountId, Actor, Store, WorldKind};
use libretrv_world::adventures::{Adventurer, Event};
use libretrv_world::golden_thread::{ThreadData, ThreadStart};
use libretrv_world::{EntityId, SessionId};
use tracing::{debug, info, warn};

use super::adventures::ADVENTURES_KEY;
use super::{Delivery, WorldHost};
use crate::protocol::{self, objectives};
use crate::world::content::{RECALL_OBJECTIVE, RECALL_OBJECTIVE_DONE_MS, spawn_prefab};
use libretrv_content::tables::Param;

/// Whether `account` was made under the official new-account start
/// ([`libretrv_world::new_start::is_new_start`]); an account whose profile does not read is no
/// new one.
pub(crate) fn new_start(store: &mut Store, account: AccountId) -> bool {
    libretrv_world::new_start::is_new_start(store, account).unwrap_or(false)
}

/// Whether `account`'s tutorial is pending: it has not completed data/golden_thread.yaml's
/// `tutorial_done` step (the hub's arrival), and, before its first join gave it the thread, it is
/// a new-start account ([`new_start`]); an account older than the thread never is (module docs).
pub(crate) fn tutorial_pending(store: &mut Store, account: AccountId) -> bool {
    let data = ThreadData::builtin();
    let profile = store.profile().load(account);
    let extra = profile.ok().and_then(|profile| profile.meta?.value.extra);
    let record = extra.as_ref().and_then(|extra| extra.get(ADVENTURES_KEY));
    let record = record.and_then(|value| Adventurer::deserialize(value).ok());
    match record.filter(|record| record.has_thread(&data.tracked)) {
        Some(record) => !record.reached(&data.tutorial_done),
        None => new_start(store, account),
    }
}

/// Whether `account`'s login goes to a tutorial world while trvd serves it (`world.tutorial`, which
/// rides on the new-account start): its tutorial is pending ([`tutorial_pending`]), or it is a
/// brand-new account that its first join puts on the new-account start, which has no marker
/// before that join ([`libretrv_world::new_start::is_fresh`]).
pub(crate) fn begins_in_tutorial(store: &mut Store, account: AccountId) -> bool {
    tutorial_pending(store, account)
        || libretrv_world::new_start::is_fresh(store, account).unwrap_or(false)
}

/// Whether the player of `member` completed the objective `id` (its adventures' record, the
/// golden thread's steps among them), which a `personalobjective` requirement tests.
pub(super) fn completed(member: &super::Member, id: &str) -> bool {
    (member.adventurer.as_ref()).is_some_and(|record| record.reached(id))
}

/// The host's own tests of the requirements trvd tests against the player of `member` at `wall`,
/// Unix ms (`libretrv_world::crafting::RequirementTests` but for what it lacks of the grants, each
/// caller's own, and `HostTest`): the objectives it completed ([`completed`]), the tags it holds
/// (`super::progression::holds_tag`) and a `personalobjective` with a mode or field 3
/// ([`objective_node`]). Every gate, craft, unlock and deconstruction takes them from here, so a
/// node is tested alike everywhere. They only borrow (`Copy`), so the borrows end at their last
/// use.
#[allow(clippy::type_complexity)] // three closures, which no type alias can name
pub(super) fn player_tests<'a>(
    member: &'a super::Member,
    content: &'a libretrv_world::WorldContent,
    wall: i64,
) -> (
    impl Fn(&str) -> bool + Copy + 'a,
    impl Fn(&str) -> bool + Copy + 'a,
    impl Fn(&libretrv_content::tables::Requirement) -> Option<bool> + Copy + 'a,
) {
    (
        move |id: &str| completed(member, id),
        move |tag: &str| super::progression::holds_tag(content, member, tag),
        move |node: &libretrv_content::tables::Requirement| {
            objective_node(member, &content.activities, node, wall)
        },
    )
}

/// Whether the player of `member` meets a `personalobjective` `node` whose mode (field 2) or field
/// 3 is set, at `wall`, Unix ms (`libretrv_world::requirements`), as the client tests it (FACT 475
/// `0x14087fdf0`, 457 `FUN_140859100`): mode 0 completed, and with field 3 set not available again;
/// mode 1 held and not done; mode 2 not completed, or available again. An objective `book` counts
/// repeating ([`libretrv_content::tables::Activity::repeats`]) is available again until its
/// completion within the game day, from 11:00 UTC (FACT `0x140755200` compares the completion with
/// its period's start; ours: the period is the game day); any other never is. `None` for any other
/// node or mode, which fails.
pub(super) fn objective_node(
    member: &super::Member,
    book: &libretrv_content::tables::Activities,
    node: &libretrv_content::tables::Requirement,
    wall: i64,
) -> Option<bool> {
    let int = |at| match node.param(at) {
        Some(Param::Int(value)) => *value,
        _ => 0,
    };
    let Some(Param::Text(id)) = node.param(0).filter(|_| node.kind == "personalobjective") else {
        return None;
    };
    let record = member.adventurer.as_ref();
    let day = libretrv_world::crafting::game_day;
    let completed = record.and_then(|record| {
        let mut all = record.completed.iter();
        all.find(|(done, _)| done.eq_ignore_ascii_case(id))
            .map(|(_, &at)| at)
    });
    let repeats = (book.get(id)).is_some_and(libretrv_content::tables::Activity::repeats);
    let again = repeats && completed.is_none_or(|at| day(at) < day(wall));
    let held = record.and_then(|record| record.get(id));
    match int(2) {
        0 => Some(completed.is_some() && !(int(3) != 0 && again)),
        1 => Some(held.is_some_and(|held| !held.done)),
        2 => Some(completed.is_none() || again),
        _ => None,
    }
}

/// What a player stands at toward an objective it is about to hold
/// (`libretrv_world::golden_thread::Standing`): its counters and its crafting skills now.
pub(super) struct Standing {
    metrics: Vec<i64>,
    skills: Option<[u32; libretrv_world::crafting::PROFESSIONS]>,
    /// Its stats' totals by stat type, while it is in a world.
    stats: Vec<i64>,
    /// Its highest class level, while it is in a world.
    level: i64,
    /// Its TRV mastery level.
    mastery: i64,
    /// Its highest class's Paragon level, while it is in a world.
    prestige: i64,
    /// The clubs it belongs to.
    clubs: i64,
    /// Whether it counts as opted in to the e-mails (`world.email_opt_in`).
    email: bool,
    content: Arc<libretrv_world::WorldContent>,
}

impl Standing {
    /// A `metric`'s counter, a `professionRank`'s rank in the first profession it names, a
    /// `statTotal`'s first stat, 0 for any other objective.
    pub(super) fn of(&self, objective: &Objective) -> i64 {
        match objective.kind_folded().as_str() {
            "metric" => {
                let at = objective.metric.and_then(|at| usize::try_from(at).ok());
                at.and_then(|at| self.metrics.get(at).copied()).unwrap_or(0)
            }
            "professionrank" => {
                let named = objective.targets.first().and_then(|name| {
                    let found = profession::ALL
                        .iter()
                        .find(|(_, of)| of.eq_ignore_ascii_case(name));
                    found.map(|(value, _)| *value)
                });
                let skill = named.and_then(|value| {
                    let at = usize::try_from(value).ok()?;
                    Some((value, self.skills?.get(at).copied()?))
                });
                skill.map_or(0, |(value, skill)| {
                    let level = self.content.professions.level(value, skill);
                    i64::try_from(level).unwrap_or(i64::MAX)
                })
            }
            "stattotal" => {
                let stat = objective
                    .stats
                    .first()
                    .and_then(|at| usize::try_from(*at).ok());
                stat.and_then(|at| self.stats.get(at).copied()).unwrap_or(0)
            }
            "classlevel" => self.level,
            "mastery" => self.mastery,
            "classprestigelevel" => self.prestige,
            "clubmembership" => self.clubs,
            "emailoptinstatus" => i64::from(self.email),
            _ => 0,
        }
    }
}

/// The completions trvd shows in f8 beside the record's: the recall's objective, which a record
/// given no thread holds done for the recall (`crate::world::content::RECALL_OBJECTIVE`); a record
/// with a thread tells its own.
pub(super) fn fixed_done(adventurer: &Adventurer) -> Vec<(&'static str, i64)> {
    let legacy = adventurer.threads.is_empty() && !adventurer.reached(RECALL_OBJECTIVE);
    legacy
        .then_some((RECALL_OBJECTIVE, RECALL_OBJECTIVE_DONE_MS))
        .into_iter()
        .collect()
}

/// How many completions f8 holds for `adventurer`: its own and [`fixed_done`].
pub(super) fn done_count(adventurer: &Adventurer) -> usize {
    adventurer.completed.len() + fixed_done(adventurer).len()
}

/// An admin's change of an account's golden thread (`trvctl goldenthread set|reset`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GoldenThreadChange<'a> {
    /// Done up to this step ([`step_named`]), the next held; the whole thread at its last.
    Past(&'a str),
    /// Back to the start step (data/golden_thread.yaml `start`), as a new account begins it.
    Reset,
}

/// Why an admin's change of a golden thread changed nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum GoldenThreadRefusal {
    /// The install holds no golden thread.
    #[error("the install has no golden thread")]
    NoThread,
    /// No step of that name.
    #[error("no step of the golden thread is named {0}")]
    NoStep(String),
    /// The record did not read.
    #[error("the player's adventures did not read")]
    NoRecord,
    /// The record was not stored.
    #[error("the record was not stored")]
    Store,
}

/// The step of `steps` that `name` names: its id, ASCII case ignored, or else the first whose id
/// is `golden_thread_<name>` or begins with `golden_thread_<name>_` (`09` names
/// `golden_thread_09_metric`, `19` the first of the five 19s).
fn step_named(steps: &[String], name: &str) -> Option<usize> {
    let exact = steps
        .iter()
        .position(|step| step.eq_ignore_ascii_case(name));
    let short = format!("golden_thread_{}", name.to_ascii_lowercase());
    let numbered = |step: &String| {
        let step = step.to_ascii_lowercase();
        step == short || step.starts_with(&format!("{short}_"))
    };
    exact.or_else(|| steps.iter().position(numbered))
}

/// The `requestWorld` name of a world of `kind` and the place it is (its f2); `None` for a kind no
/// thread step or adventure names. The Shadow Tower's lobby is an adventure world's
/// `shadowtower_lobby` (FACT, `expertise_gems_18` names it under `Adventure`); a delve's world is
/// `Delve` (FACT, `adv_daily_delve_enterdelve`); the geode hub a hub's `geode_hub` (INFERRED:
/// rundown_timer_geodianthread_06 asks for `Hub` at `geode_hub`).
pub(super) fn world_name(kind: WorldKind) -> Option<(&'static str, Option<&'static str>)> {
    match kind {
        WorldKind::Hub => Some(("Hub", None)),
        WorldKind::GeodeHub => Some(("Hub", Some("geode_hub"))),
        WorldKind::Adventure => Some(("Adventure", None)),
        WorldKind::TowerLobby => Some(("Adventure", Some("shadowtower_lobby"))),
        WorldKind::Delve => Some(("Delve", None)),
        _ => None,
    }
}

/// How many blocks a player walks between two `walk` events (ours).
pub(super) const WALK_STEP: f32 = 10.0;

impl WorldHost {
    /// What `account`'s player stands at, live when it is in a world, else as the store keeps its
    /// counters and crafting ([`Standing`]).
    fn standing_of(&self, store: &mut Store, account: AccountId) -> Standing {
        if let Some(session) = self.session_of_account(account) {
            return self.standing(session);
        }
        let at = (Instant::now(), self.registry.wall_ms(Instant::now()));
        let tally = super::tally::Tally::stored(store, account, at, &self.boards);
        Standing {
            metrics: tally
                .map(|tally| tally.values().to_vec())
                .unwrap_or_default(),
            skills: Some(self.stored_crafting(store, account).skills()),
            stats: Vec::new(),
            level: 0,
            mastery: i64::from(self.stored_mastery(store, account).level),
            prestige: 0,
            clubs: self.club_count(account),
            email: self.email_opt_in,
            content: Arc::clone(self.registry.content()),
        }
    }

    /// What `session`'s player stands at now ([`Standing`]).
    pub(super) fn standing(&self, session: SessionId) -> Standing {
        let member = self.members.get(&session);
        let tally = member.and_then(|member| member.tally.as_ref());
        Standing {
            metrics: tally
                .map(|tally| tally.values().to_vec())
                .unwrap_or_default(),
            skills: self
                .registry
                .crafting(session)
                .map(|crafting| crafting.skills()),
            stats: self.registry.stats(session).map_or_else(Vec::new, |stats| {
                (0..libretrv_world::stats::STAT_COUNT)
                    .map(|stat| stats.integer(stat))
                    .collect()
            }),
            level: self.highest_level(session),
            mastery: member.map_or(0, |member| i64::from(member.mastery.level)),
            prestige: self.highest_paragon(session),
            clubs: member.map_or(0, |member| self.club_count(member.account)),
            email: self.email_opt_in,
            content: Arc::clone(self.registry.content()),
        }
    }

    /// Gives `account`'s record `adventurer` at its join the state of each thread trvd runs that it
    /// lacks (module docs); whether it gave any.
    pub(super) fn threads_at_join(
        &self,
        store: &mut Store,
        account: AccountId,
        adventurer: &mut Adventurer,
    ) -> bool {
        let data = ThreadData::builtin();
        let book = Arc::clone(&self.registry.content().activities);
        // A thread an older account was once given whole that it now begins is given again.
        let lacks = |thread: &String| {
            !adventurer.has_thread(thread)
                || (!data.old_done(thread) && adventurer.given_whole(&book, thread, data.done_ms))
        };
        let missing: Vec<&String> = (data.threads.iter())
            .filter(|thread| book.threads.contains_key(*thread) && lacks(thread))
            .collect();
        if missing.is_empty() {
            return false;
        }
        let fresh = new_start(store, account);
        // A new account that begins in the tutorial holds each thread's first step, the starter
        // class's for the golden thread (OBSERVED: `select_starter_class` held at the entry).
        let tutorial = fresh && self.begins_in_tutorial(store, account);
        let now = self.registry.wall_ms(Instant::now());
        // Nothing is counted at a join: a metric step held now counts from 0 until its first
        // check, which the start step (the hub's arrival) never is.
        let none = |_: &Objective| 0;
        for thread in missing {
            let first = book.threads.get(thread).and_then(|steps| steps.first());
            let start = match (fresh, first) {
                (true, Some(first)) if tutorial => ThreadStart::At(first),
                (true, _)
                    if book
                        .thread_of(&data.start)
                        .is_some_and(|(of, _)| of == thread) =>
                {
                    ThreadStart::At(&data.start)
                }
                (true, Some(first)) => ThreadStart::At(first),
                // An older account begins every thread but the guide's (module docs).
                (false, Some(first)) if !data.old_done(thread) => ThreadStart::At(first),
                _ => ThreadStart::Done(data.done_ms),
            };
            let tracked = (thread.as_str(), data.tracked.as_str());
            let held = adventurer.give_thread(&book, tracked, start, now, &none);
            debug!(
                account = %account,
                thread,
                fresh,
                held = held.as_ref().map(|held| held.id.as_str()),
                "a thread's state given at the join"
            );
        }
        true
    }

    /// Holds in `adventurer` at its join at `now` each cyclic objective trvd holds
    /// (data/golden_thread.yaml `cyclic`) that it was not held in this cycle, the UTC year
    /// (INFERRED); whether it held any.
    pub(super) fn cycles_at_join(&self, adventurer: &mut Adventurer, now: i64) -> bool {
        let book = Arc::clone(&self.registry.content().activities);
        let cycle = crate::world::content::year_of(now);
        let mut held = false;
        for id in ThreadData::builtin().cyclic_on() {
            held |= adventurer.hold_cycle(&book, id, (cycle, now)).is_some();
        }
        held
    }

    /// The prefab of the world entity `subject` names in `session`'s player's world: a placed
    /// object's, a delve's device's or NPC's (`libretrv_world::delves`), else a spawn's of its
    /// world's entry ([`WorldHost::entry_spawn`], [`spawn_prefab`]).
    pub(super) fn subject_prefab(&self, session: SessionId, subject: i64) -> Option<String> {
        let id = u64::try_from(subject).ok()?;
        let instance = self.registry.instance(self.registry.world_of(session)?)?;
        let entity = EntityId(id);
        if let Some(object) = instance
            .objects()
            .find(|object| object.entity == Some(entity))
        {
            return Some(object.path.clone());
        }
        if let Some((device, _)) = instance.delve_device(entity) {
            return Some(device.prefab.clone());
        }
        if let Some(npc) = super::adventures::delve_npc(instance, entity) {
            return Some(npc.to_owned());
        }
        spawn_prefab(self.entry_spawn(session, id)?)
    }

    /// Whether a begin on an entity of `prefab` stands unanswered (module docs): a `scriptable`
    /// NPC, or one data/golden_thread.yaml lists.
    pub(super) fn leaves_unanswered(&self, prefab: &str) -> bool {
        let content = self.registry.content();
        let scriptable = content.npc_brains.brain(prefab) == Some("scriptable");
        let listed = (ThreadData::builtin().unanswered.iter())
            .any(|of| of.eq_ignore_ascii_case(prefab.trim_start_matches("prefabs/")));
        scriptable || listed
    }

    /// `session`'s player's `SendEventActiveUI (window)`: the window's `activeUI` objectives move.
    pub(crate) fn active_ui(&mut self, session: SessionId, window: &str) {
        self.adventure_event(session, &Event::ActiveUi { name: window });
    }

    /// `session`'s player entered its world (its client's first move there): the `requestWorld`
    /// objectives of the world's kind and zone level move (module docs).
    pub(super) fn world_entered(&mut self, session: SessionId) {
        let world = self.registry.world_of(session);
        let world = world.and_then(|world| self.registry.instance(world));
        let Some(world) = world.map(libretrv_world::Instance::world) else {
            return;
        };
        let Some((kind, place)) = world_name(world.kind) else {
            return;
        };
        let zone = world.tier.map_or(0, i64::from);
        self.adventure_event(session, &Event::Entered { kind, zone, place });
    }

    /// The highest level of `session`'s player's classes; 0 out of a world.
    pub(super) fn highest_level(&self, session: SessionId) -> i64 {
        let progress = self.registry.player_progress(session).unwrap_or_default();
        let levels = progress.values().map(|progress| i64::from(progress.level));
        levels.max().unwrap_or(0)
    }

    /// The highest Paragon level of `session`'s player's classes; 0 out of a world.
    fn highest_paragon(&self, session: SessionId) -> i64 {
        let progress = self.registry.player_progress(session).unwrap_or_default();
        let levels = progress
            .values()
            .map(|progress| i64::from(progress.paragon));
        levels.max().unwrap_or(0)
    }

    /// The clubs `account` belongs to ([`WorldHost::club_badge`]).
    fn club_count(&self, account: AccountId) -> i64 {
        i64::try_from(self.club_badge(account).order.len()).unwrap_or(i64::MAX)
    }

    /// `session`'s player's class levels changed: its `classlevel` steps move to its highest.
    pub(super) fn level_reached(&mut self, session: SessionId) {
        let level = self.highest_level(session);
        self.adventure_event(session, &Event::ClassLevel { level });
    }

    /// `session`'s player moved from `from` to `to`: every [`WALK_STEP`] blocks walked on the
    /// ground move its `walk` steps (ours; a leap of more than a step, a teleport, counts
    /// nothing).
    pub(super) fn walked(&mut self, session: SessionId, to: [f32; 3]) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let (from, carried) = member.walk.unwrap_or((to, 0.0));
        let [dx, dz] = [to[0] - from[0], to[2] - from[2]];
        let step = (dx * dx + dz * dz).sqrt();
        let carried = if step < WALK_STEP {
            carried + step
        } else {
            carried
        };
        let whole = (carried / WALK_STEP).floor();
        member.walk = Some((to, carried - whole * WALK_STEP));
        if whole >= 1.0 {
            let blocks = (whole * WALK_STEP) as i64;
            self.adventure_event(session, &Event::Walked { blocks });
        }
    }

    /// What an effect on `session`'s player asks of its objectives ([`ObjectiveChange`]): a
    /// `trigger` moved by its key, the threads an 0x854 names given again from their first step
    /// ([`WorldHost::remove_objectives`]), the step an 0x856 names tracked; each told in one own
    /// update. Its Welcome Back companion is then brought in line (`super::welcome_back`).
    pub(super) fn objective_effect(&mut self, session: SessionId, change: &ObjectiveChange) {
        match change {
            ObjectiveChange::Trigger(key) => {
                self.adventure_event(session, &Event::Triggered { key });
            }
            ObjectiveChange::Remove(ids) => self.remove_objectives(session, ids),
            ObjectiveChange::Track(id) => {
                let Some(member) = self.members.get_mut(&session) else {
                    return;
                };
                let own = member.entity.0;
                let Some(adventurer) = member.adventurer.as_mut() else {
                    return;
                };
                let held = adventurer.get(id).filter(|held| !held.done);
                let Some(id) = held.map(|held| held.id.clone()) else {
                    return;
                };
                if adventurer.tracked != id {
                    adventurer.tracked.clone_from(&id);
                    member.adventures_moved = true;
                    let frame = vec![objectives::tracked(own, &id)];
                    self.deliver_frame(session, frame, Delivery::Reliable);
                }
            }
        }
        self.keep_companion(session, Instant::now());
    }

    /// The steps an 0x854 names taken from `session`'s player (FACT: the install's one,
    /// welcome_back_removethread, names its thread's five, f1 and f2 set): a thread it runs that
    /// names one is given again from its first step, its steps held or completed before forgotten
    /// (INFERRED: the lapse effect's trigger 0.05 s on completes that first step, so it must be
    /// held again); a step of another thread is let go when held. Told in one own update.
    fn remove_objectives(&mut self, session: SessionId, ids: &[String]) {
        let data = ThreadData::builtin();
        let book = Arc::clone(&self.registry.content().activities);
        let standing = self.standing(session);
        let now = self.registry.wall_ms(Instant::now());
        let Some(before) = (self.members.get(&session)).and_then(|m| m.adventurer.clone()) else {
            return;
        };
        let mut after = before.clone();
        let mut again: Vec<&str> = Vec::new();
        for id in ids {
            match book.thread_of(id) {
                Some((thread, _)) if data.runs(thread) && after.has_thread(thread) => {
                    if !again.contains(&thread) {
                        again.push(thread);
                    }
                }
                _ => {
                    after.abandon(id);
                }
            }
        }
        for thread in again {
            let Some(first) = book.threads.get(thread).and_then(|steps| steps.first()) else {
                continue;
            };
            let tracked = (thread, data.tracked.as_str());
            let start = ThreadStart::At(first);
            after.give_thread(&book, tracked, start, now, &|o| standing.of(o));
        }
        let update = self.thread_changed(session, &before, &after);
        if let Some(member) = self.members.get_mut(&session) {
            member.adventurer = Some(after);
            member.adventures_moved = true;
        }
        if let Some(update) = update {
            self.deliver_frame(session, vec![update], Delivery::Reliable);
        }
    }

    /// Keeps a quest's end that `event` tells `to`'s world (a dungeon boss's, a Cursed Skulls', a
    /// Dark Heart's, at the end itself), once per world: its quest's cell and region shape, which
    /// 0xC6 f6 lists ([`WorldHost::quest_done_insert`]). A kill quest's cell is its own, a skulls'
    /// or a heart's the cell of its rewards (ours: their events name no other).
    pub(super) fn note_quest_end(&mut self, to: SessionId, event: &libretrv_world::WorldEvent) {
        use libretrv_world::WorldEvent;
        let cell = |at: [f32; 3]| at.map(|v| v.floor() as i32);
        let (quest, at, shape) = match event {
            WorldEvent::KillQuestEnded { quest, .. } => {
                (quest.quest, quest.at, protocol::kill_shape(quest.role))
            }
            WorldEvent::QuestChanged {
                quest,
                stage: libretrv_world::skulls::Stage::Ended { granted: Some(at) },
                ..
            } => (*quest, cell(*at), protocol::ASSAULT_SHAPE),
            WorldEvent::HeartChanged {
                quest,
                change:
                    libretrv_world::dark_hearts::HeartChange::Ended {
                        granted: Some(at), ..
                    },
                ..
            } => (*quest, cell(*at), protocol::HEART_QUEST_SHAPE),
            _ => return,
        };
        let Some(world) = self.registry.world_of(to) else {
            return;
        };
        let registry = &self.registry;
        self.quests_done
            .retain(|world, _| registry.instance(*world).is_some());
        let done = self.quests_done.entry(world).or_default();
        done.entry(quest.0).or_insert((at, shape));
    }

    /// The 0xC6 insert of the quest `quest`'s end in `to`'s world, kept by
    /// [`WorldHost::note_quest_end`]; `None` without the service or the end.
    pub(super) fn quest_done_insert(&self, to: SessionId, quest: u64) -> Option<RawMessage> {
        let service = self.entry.service_holding(protocol::WORLD_QUESTS)?;
        let done = self.quests_done.get(&self.registry.world_of(to)?)?;
        let &(at, shape) = done.get(&quest)?;
        Some(protocol::world_quests_done(
            service,
            done.len(),
            &[(quest, at, shape)],
        ))
    }

    /// Every quest ended in `session`'s world before its player came, inserted into its 0xC6 f6
    /// at its client's load: the entry's service lists none.
    pub(super) fn quests_done_at_load(&mut self, session: SessionId) {
        let Some(service) = self.entry.service_holding(protocol::WORLD_QUESTS) else {
            return;
        };
        let world = self.registry.world_of(session);
        let Some(done) = world.and_then(|world| self.quests_done.get(&world)) else {
            return;
        };
        let all: Vec<(u64, [i32; 3], i64)> = (done.iter())
            .map(|(quest, (at, shape))| (*quest, *at, *shape))
            .collect();
        let frame = vec![protocol::world_quests_done(service, all.len(), &all)];
        self.deliver_frame(session, frame, Delivery::Reliable);
    }

    /// The TitleService's titles whose rule is a `personalobjective` of `id`, granted to `account`
    /// at its completion (module docs).
    pub(super) fn objective_titles(&mut self, store: &mut Store, account: AccountId, id: &str) {
        let names =
            |param: &Param| matches!(param, Param::Text(key) if key.eq_ignore_ascii_case(id));
        let earned: Vec<String> = (self.titles.iter())
            .filter(|title| {
                title.requirement.as_ref().is_some_and(|rule| {
                    rule.kind == "personalobjective" && rule.fields.iter().any(|(_, p)| names(p))
                })
            })
            .map(|title| title.id.clone())
            .collect();
        if earned.is_empty() {
            return;
        }
        let now = self.registry.wall_ms(Instant::now());
        let granted = self.change_titles(store, account, |store| {
            for title in &earned {
                store.titles().grant(account, title, now)?;
            }
            Ok(())
        });
        match granted {
            Ok(()) => {
                info!(account = %account, objective = id, titles = earned.len(), "titles earned")
            }
            Err(error) => warn!(account = %account, %error, "an objective's titles not granted"),
        }
    }

    /// Grants `session`'s player the class experience of the completion of `step`, told before
    /// the completion (module docs): data/golden_thread.yaml `experience`'s amount where it names
    /// one, else data/adventures.yaml `experience`'s fixed amount per point of field 11 of a
    /// `per_unit` row that takes it (the Geodian Guild, the Geodian thread), else its lair clears
    /// at the zone level the player stands at ([`WorldHost::adventure_zone`]).
    pub(super) fn step_experience(&mut self, store: &mut Store, session: SessionId, step: &str) {
        let official = ThreadData::builtin().experience_of(step);
        let book = Arc::clone(&self.registry.content().activities);
        let rule = libretrv_world::adventures::AdventuresData::builtin();
        let fixed = book.get(step).and_then(|activity| {
            let thread = book.thread_of(step).map(|(thread, _)| thread);
            rule.fixed_of(activity, thread)
        });
        let events = if official > 0 {
            self.registry.grant_experience(session, f64::from(official))
        } else if let Some(fixed) = fixed {
            self.registry.grant_experience(session, fixed)
        } else {
            let clears = book.get(step).and_then(|activity| rule.clears_of(activity));
            let Some(clears) = clears else {
                return;
            };
            let zone = self.adventure_zone(session);
            self.registry.grant_lair_experience(session, zone, clears)
        };
        if events.is_empty() {
            warn!(step, "a step's experience went to no player");
        }
        self.route_gains(store, events);
    }

    /// The zone level `session`'s player's adventures pay experience at: its adventure world's,
    /// its delve's current tier's (`libretrv_world::delves::births::level`); `None` elsewhere.
    pub(super) fn adventure_zone(
        &self,
        session: SessionId,
    ) -> Option<libretrv_world::worlds::ZoneLevel> {
        let world = self.registry.world_of(session)?;
        let instance = self.registry.instance(world)?;
        if let Some(tier) = instance.world().tier {
            return Some(libretrv_world::worlds::ZoneLevel::clamped(i64::from(tier)));
        }
        let delve = self.registry.delve(world)?;
        let depth = u32::try_from(delve.depth()).ok()?;
        let level = libretrv_world::delves::births::level(depth);
        Some(libretrv_world::worlds::ZoneLevel::clamped(i64::from(level)))
    }

    /// An admin's look at `account`'s golden thread, labelled `label`: its player's live record when
    /// it is in a world, else the store's.
    pub(crate) fn golden_thread_report(
        &self,
        store: &mut Store,
        account: AccountId,
        label: libretrv_admin::results::AccountLabel,
    ) -> libretrv_admin::results::GoldenThreadReport {
        let thread = ThreadData::builtin().tracked.as_str();
        let book = Arc::clone(&self.registry.content().activities);
        let steps = book.threads.get(thread).cloned().unwrap_or_default();
        let live = self.session_of_account(account);
        let live = live.and_then(|session| self.members.get(&session)?.adventurer.clone());
        let adventurer = match &live {
            Some(adventurer) => adventurer.clone(),
            None => {
                (self.read_extra::<Adventurer>(store, account, ADVENTURES_KEY)).unwrap_or_default()
            }
        };
        let of_thread = |id: &str| steps.iter().any(|step| step.eq_ignore_ascii_case(id));
        let held = (adventurer.held.iter()).find(|held| !held.done && of_thread(&held.id));
        libretrv_admin::results::GoldenThreadReport {
            account: label,
            live: live.is_some(),
            given: adventurer.has_thread(thread),
            held: held.map(|held| held.id.clone()),
            done: steps.iter().filter(|step| adventurer.reached(step)).count(),
            steps: steps.len(),
            tutorial_pending: match &live {
                Some(adventurer) if adventurer.has_thread(thread) => {
                    !adventurer.reached(&ThreadData::builtin().tutorial_done)
                }
                _ => tutorial_pending(store, account),
            },
        }
    }

    /// An admin's `change` of `account`'s golden thread (audited): its player's live record, told
    /// in one own update ([`objectives::changed`]) after which a world step the player's world
    /// meets completes, else the stored record, which its next entry shows.
    ///
    /// # Errors
    ///
    /// [`GoldenThreadRefusal`]; nothing changed then.
    pub(crate) fn change_golden_thread(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        change: GoldenThreadChange<'_>,
    ) -> Result<(), GoldenThreadRefusal> {
        let data = ThreadData::builtin();
        let thread = data.tracked.as_str();
        let book = Arc::clone(&self.registry.content().activities);
        let steps = book
            .threads
            .get(thread)
            .ok_or(GoldenThreadRefusal::NoThread)?;
        let now = self.registry.wall_ms(Instant::now());
        let (start, action, note) = match change {
            GoldenThreadChange::Reset => {
                let start = step_named(steps, &data.start).ok_or(GoldenThreadRefusal::NoThread)?;
                (start, "goldenthread.reset", data.start.clone())
            }
            GoldenThreadChange::Past(name) => {
                let at = step_named(steps, name)
                    .ok_or_else(|| GoldenThreadRefusal::NoStep(name.to_owned()))?;
                (at + 1, "goldenthread.set", steps[at].clone())
            }
        };
        let start = match steps.get(start) {
            Some(step) => ThreadStart::At(step),
            None => ThreadStart::Done(now),
        };
        let standing = self.standing_of(store, account);
        let session = self.session_of_account(account);
        let live = session.and_then(|session| self.members.get(&session)?.adventurer.clone());
        let before = match &live {
            Some(adventurer) => adventurer.clone(),
            None => self
                .read_extra::<Adventurer>(store, account, ADVENTURES_KEY)
                .ok_or(GoldenThreadRefusal::NoRecord)?,
        };
        let mut after = before.clone();
        let tracked = (thread, data.tracked.as_str());
        after.give_thread(&book, tracked, start, now, &|o| standing.of(o));
        if self
            .store_extra(store, account, ADVENTURES_KEY, &after)
            .is_err()
        {
            return Err(GoldenThreadRefusal::Store);
        }
        info!(account = %account, action, step = note, "an admin changed a golden thread");
        super::progress::audit_progress(store, actor, action, account, &note);
        let Some(session) = session.filter(|_| live.is_some()) else {
            return Ok(());
        };
        let update = self.thread_changed(session, &before, &after);
        if let Some(member) = self.members.get_mut(&session) {
            member.adventurer = Some(after);
            member.adventures_moved = false;
        }
        if let Some(update) = update {
            self.deliver_frame(session, vec![update], Delivery::Reliable);
        }
        self.world_entered(session);
        Ok(())
    }

    /// The own update that tells `session`'s client its record went from `before` to `after`
    /// ([`objectives::changed`]); `None` for no player or no change.
    fn thread_changed(
        &self,
        session: SessionId,
        before: &Adventurer,
        after: &Adventurer,
    ) -> Option<RawMessage> {
        let own = self.members.get(&session)?.entity.0;
        let book = &self.registry.content().activities;
        let holds = |record: &Adventurer, id: &str| record.get(id).is_some();
        let held_out: Vec<&str> = (before.held.iter())
            .filter(|held| !holds(after, &held.id))
            .map(|held| held.id.as_str())
            .collect();
        let held_in: Vec<_> = (after.held.iter())
            .filter(|held| !holds(before, &held.id))
            .filter_map(|held| Some((held, super::adventures::definition(book, held)?)))
            .collect();
        let done_out: Vec<&str> = (before.completed.keys())
            .filter(|id| !after.completed.contains_key(*id))
            .map(String::as_str)
            .collect();
        let done_in: Vec<(&str, i64)> = (after.completed.iter())
            .filter(|(id, _)| !before.completed.contains_key(*id))
            .map(|(id, ms)| (id.as_str(), *ms))
            .collect();
        let tracked = (after.tracked != before.tracked).then_some(after.tracked.as_str());
        let change = objectives::Changed {
            held_count: after.held.len(),
            held_out,
            held_in,
            done_count: done_count(after),
            done_out,
            done_in,
            tracked,
        };
        let unchanged = change.held_out.is_empty()
            && change.held_in.is_empty()
            && change.done_out.is_empty()
            && change.done_in.is_empty()
            && change.tracked.is_none();
        (!unchanged).then(|| objectives::changed(own, &change))
    }

    /// The objectives `progress`, a step of `session`'s player's craft, moves: its recipe's
    /// `craftingComplete` by the items made at its station's prefab, its results' `itemacquired`
    /// (ours: the official's counts crafts, as claims; a result's count each item made), and each
    /// profession whose ranks it passed, at its rank now (module docs).
    pub(super) fn crafted_objectives(
        &mut self,
        session: SessionId,
        progress: &libretrv_world::crafting::CraftProgress,
    ) {
        if progress.made > 0 {
            let station = (progress.station)
                .and_then(|station| self.station_prefab(session, station))
                .unwrap_or_default();
            let event = Event::Crafted {
                recipe: &progress.recipe,
                station: &station,
                count: i64::from(progress.made),
            };
            self.adventure_event(session, &event);
            let content = Arc::clone(self.registry.content());
            let results = content
                .recipes
                .get(&progress.recipe)
                .map(|r| &r.results[..]);
            let items: Vec<(String, u32)> = (results.unwrap_or_default().iter())
                .filter(|result| result.kind == recipe_item_type::PREFAB)
                .filter(|result| !result.prefab.is_empty())
                .filter_map(|result| {
                    let each = u32::try_from(result.count).ok()?;
                    Some((result.prefab.clone(), each.saturating_mul(progress.made)))
                })
                .collect();
            self.items_acquired(session, &items);
        }
        let Some(skills) = progress.skills else {
            return;
        };
        let content = Arc::clone(self.registry.content());
        let mut passed = progress.tiers.clone();
        passed.dedup();
        for of in passed {
            let skill = usize::try_from(of)
                .ok()
                .and_then(|at| skills.get(at).copied());
            let (Some(skill), Some(name)) = (skill, profession::name(of)) else {
                continue;
            };
            let rank = i64::try_from(content.professions.level(of, skill)).unwrap_or(i64::MAX);
            let event = Event::ProfessionRank {
                profession: name,
                rank,
            };
            self.adventure_event(session, &event);
        }
    }

    /// The `equipped` objectives an equip of `session`'s player moves, by the slot types `events`
    /// bound to an item (module docs).
    pub(super) fn equipped_objectives(
        &mut self,
        session: SessionId,
        events: &[libretrv_world::Outgoing],
    ) {
        let Some(own) = self.members.get(&session).map(|member| member.entity) else {
            return;
        };
        let bound: Vec<i64> = (events.iter())
            .filter_map(|out| match &out.event {
                libretrv_world::WorldEvent::EquipmentChanged {
                    player, bindings, ..
                } if *player == own && out.to == session => Some(bindings),
                _ => None,
            })
            .flatten()
            .filter(|(_, slot)| *slot >= 0)
            .map(|(slot_type, _)| *slot_type)
            .collect();
        for slot in bound {
            self.adventure_event(session, &Event::Equipped { slot });
        }
    }

    /// The prefab of `session`'s player's item `item` where a use may take it, before the use.
    pub(super) fn usable_prefab(&self, session: SessionId, item: i64) -> Option<String> {
        let id = EntityId(u64::try_from(item).ok()?);
        let inventory = self.registry.inventory(session)?;
        Some(inventory.usable(id)?.2.item.prefab.clone())
    }

    /// The `itemconsumed` objectives `session`'s player's use of an item of `prefab` moves, and the
    /// `interacted` ones that name the item (INFERRED: every item an `interacted` names is one used,
    /// `adv_daily_delve_opencache` a Delver's Cache, FACT).
    pub(super) fn consumed_objectives(&mut self, session: SessionId, prefab: &str) {
        self.adventure_event(session, &Event::Interacted { prefab });
        let content = Arc::clone(self.registry.content());
        let tags = (content.items.get(prefab)).map_or_else(Vec::new, |item| item.tags.clone());
        self.adventure_event(
            session,
            &Event::Consumed {
                prefab,
                tags: &tags,
            },
        );
    }
}

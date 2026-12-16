//! The threads, the golden thread first: chains of personal objectives (the install's
//! `prefabs/meta/activity` f4, [`Activities::threads`]) of which a player holds one step at a time,
//! the next held as each one completes, as a pure model over [`Adventurer`]. trvd's world host
//! feeds it what the player does (the [`Event`](crate::adventures::Event)s of `adventures`) and
//! tells its client (libretrvd's `golden_thread`).
//!
//! The golden thread is the new player's guide: its first 19 steps the tutorial's, then the hub's
//! arrival and the Qubesly quests to `golden_thread_23_interact`. A step is held as an adventure
//! is (the 0x23A state of category 1, no giver, no end, OBSERVED), moved by the same events and
//! completed by the same rules; at its completion the next step of its thread is held, tracked
//! when its thread is the tracked one (OBSERVED: each new golden-thread step became f9, in the
//! completion's own delta, 14 of 14). A metric step counts from the counter at its hold (OBSERVED:
//! its own f2 the dungeons done so far), a profession rank from the rank at its hold, a stat total
//! from the stat at its hold (ours, as the rank).
//!
//! The steps of a hidden thread (data/golden_thread.yaml `hidden`, the tutorial's badge tips) are
//! held like any other but kept out of the client's Quests window and tracker: their states say
//! so (base f1, trvd's `protocol::objectives`), and the tracker never stays on one
//! ([`Adventurer::untrack_hidden`]).
//!
//! An account is given each thread's state once ([`Adventurer::give_thread`]): a new player holds
//! the start step with the steps before it done; an older account has the guide's threads
//! (`old_done`) done, so that no guide starts for it, and begins the others, the expertise threads
//! and tips, at their first step (ours); an admin may give either back. data/golden_thread.yaml
//! holds what no file says: the threads run, the start, the steps' experience and the steps that
//! complete as soon as held.
//!
//! An expertise thread opens with a nameless gate, an `adventurecompleted` of a golden-thread step;
//! a gate whose step was completed before is met at once ([`Adventurer::due`]), and a step of a
//! reached type (a class level, the mastery, a profession rank, a stat) is held at the player's
//! standing, so one already reached completes at once too.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use libretrv_content::tables::Activities;
use serde::Deserialize;

use crate::adventures::{Adventurer, Held};

const GOLDEN_THREAD_YAML: &str = include_str!("../../../data/golden_thread.yaml");

/// What data/golden_thread.yaml holds (its comments say what each is).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreadData {
    /// The thread the tracker follows.
    pub tracked: String,
    /// The threads trvd runs.
    pub threads: Vec<String>,
    /// The threads run whose steps the client neither lists nor tracks.
    pub hidden: Vec<String>,
    /// The threads an account older than the guide is given whole (the others it begins).
    pub old_done: Vec<String>,
    /// The step a new-start account begins holding.
    pub start: String,
    /// The step whose completion ends the tutorial.
    pub tutorial_done: String,
    /// When a thread given whole counts its steps done, Unix ms.
    pub done_ms: i64,
    /// Class experience per step before `xp.slowdown`.
    pub experience: BTreeMap<String, Experience>,
    /// Steps completed as soon as held.
    pub auto_complete: Vec<AutoStep>,
    /// The hub's quest NPCs.
    pub hub_npcs: Vec<HubNpc>,
    /// NPCs that take another's part in a step.
    #[serde(default)]
    pub stand_ins: Vec<StandIn>,
    /// The prefabs whose interaction stands unanswered.
    pub unanswered: Vec<String>,
    /// Threads the install gives no order, run from this file's order while on.
    #[serde(default)]
    pub made_threads: BTreeMap<String, MadeThread>,
    /// Objectives held once a cycle.
    #[serde(default)]
    pub cyclic: Vec<Cyclic>,
}

/// A row of `made_threads`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MadeThread {
    /// Whether trvd runs it.
    pub on: bool,
    /// Its steps in order.
    pub steps: Vec<String>,
    /// Its source mark.
    pub src: String,
}

/// A row of `cyclic`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cyclic {
    /// The objective.
    pub id: String,
    /// Whether trvd holds it.
    pub on: bool,
    /// Its source mark.
    pub src: String,
}

/// A row of `experience`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Experience {
    /// The official amount.
    pub xp: u32,
    /// Its source mark.
    pub src: String,
}

/// A row of `auto_complete`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutoStep {
    /// The step.
    pub step: String,
    /// What it waits for.
    pub waits: Waits,
    /// Its source mark.
    pub src: String,
}

/// What an `auto_complete` step waits for (data/golden_thread.yaml's comment on the list).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Waits {
    /// What it asks for is one data/adventures.yaml `blocked` states no trvd system moves.
    #[serde(rename = "blocked")]
    Blocked,
    /// What it asks for moves, but nothing a player reaches serves it (the row's `src` says why).
    #[serde(rename = "unreached")]
    Unreached,
    /// A world `Switch` serves: the step completes at once only while the switch is off.
    #[serde(untagged)]
    Switch(Switch),
}

/// A config switch that serves a world some quests need, by its config key: while it is off,
/// those quests' givers, targets or worlds stand nowhere (libretrvd's `reach`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
pub enum Switch {
    /// `world.geode_hub`: the geode hub, its Guild aides and its stations.
    #[serde(rename = "world.geode_hub")]
    GeodeHub,
    /// `world.dungeons`: the Shadow Tower, its lobby and the lobby's Shadowy Market.
    #[serde(rename = "world.dungeons")]
    Dungeons,
    /// `world.everdark`: the Shores of the Everdark, its Colosseum and its vault.
    #[serde(rename = "world.everdark")]
    Everdark,
    /// `world.drowned`: the Drowned World, its spawn pad and its outposts.
    #[serde(rename = "world.drowned")]
    Drowned,
    /// `world.skylands`: the Cursed Skylands and its spawn pads.
    #[serde(rename = "world.skylands")]
    Skylands,
}

impl Switch {
    /// Every switch.
    pub const ALL: [Self; 5] = [
        Self::GeodeHub,
        Self::Dungeons,
        Self::Everdark,
        Self::Drowned,
        Self::Skylands,
    ];

    /// Its config key.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::GeodeHub => "world.geode_hub",
            Self::Dungeons => "world.dungeons",
            Self::Everdark => "world.everdark",
            Self::Drowned => "world.drowned",
            Self::Skylands => "world.skylands",
        }
    }
}

/// A row of `stand_ins`: while a player holds `step`, `npc` is shown to it and its talk with `npc`
/// counts as one with `of`, the step's own NPC.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StandIn {
    /// The step.
    pub step: String,
    /// The NPC that takes the part, its prefab.
    pub npc: String,
    /// The step's own NPC, its prefab.
    pub of: String,
    /// Its source mark.
    pub src: String,
}

impl ThreadData {
    /// The stand-in row of `npc` whose step `holds` says the player holds.
    pub fn stand_in(&self, npc: &str, holds: impl Fn(&str) -> bool) -> Option<&StandIn> {
        (self.stand_ins.iter()).find(|row| row.npc.eq_ignore_ascii_case(npc) && holds(&row.step))
    }
}

/// A row of `hub_npcs`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubNpc {
    /// Its prefab, `prefabs/` and `.binfab` left out.
    pub prefab: String,
    /// Where it stands, its feet.
    pub at: [f32; 3],
    /// Its yaw, radians.
    pub yaw: f32,
    /// The captured NPCs of its family, the first of which the hub entry holds it is spawned as,
    /// as the official server spawned it (libretrvd's `HubEntry::with_npcs`); its prefab alone
    /// without one.
    #[serde(default)]
    pub like: Vec<String>,
    /// Its source mark.
    pub src: String,
}

impl ThreadData {
    /// The built-in file.
    ///
    /// # Panics
    ///
    /// When data/golden_thread.yaml does not read, which its test catches.
    #[must_use]
    pub fn builtin() -> &'static Self {
        static DATA: LazyLock<ThreadData> = LazyLock::new(|| {
            let mut data: ThreadData =
                serde_norway::from_str(GOLDEN_THREAD_YAML).expect("data/golden_thread.yaml");
            // A made thread that is on runs as a listed one does.
            let made = data.made_threads.iter().filter(|(_, made)| made.on);
            let made: Vec<String> = made.map(|(name, _)| name.clone()).collect();
            for name in made {
                if !data.runs(&name) {
                    data.threads.push(name);
                }
            }
            data
        });
        &DATA
    }

    /// `book` with this file's made threads that are on among its threads, each whose steps the
    /// book holds all of (`made_threads`); a thread the install orders itself keeps its order.
    #[must_use]
    pub fn with_made_threads(&self, mut book: Activities) -> Activities {
        for (name, made) in &self.made_threads {
            let known = made.steps.iter().all(|step| book.get(step).is_some());
            if made.on && known && !book.threads.contains_key(name) {
                book.threads.insert(name.clone(), made.steps.clone());
            }
        }
        book
    }

    /// The cyclic objectives trvd holds (`cyclic`).
    pub fn cyclic_on(&self) -> impl Iterator<Item = &str> {
        let on = self.cyclic.iter().filter(|row| row.on);
        on.map(|row| row.id.as_str())
    }

    /// The official class experience of `step`'s completion; 0 for none.
    #[must_use]
    pub fn experience_of(&self, step: &str) -> u32 {
        let row = self.experience.iter();
        let mut row = row.filter(|(of, _)| of.eq_ignore_ascii_case(step));
        row.next().map_or(0, |(_, row)| row.xp)
    }

    /// Whether `step` completes as soon as it is held, `on` the switches on: a row that waits
    /// for a switch's world completes it only while that switch is off.
    #[must_use]
    pub fn completes_at_once(&self, step: &str, on: impl Fn(Switch) -> bool) -> bool {
        let mut rows = self.auto_complete.iter();
        rows.any(|row| {
            row.step.eq_ignore_ascii_case(step)
                && match row.waits {
                    Waits::Switch(switch) => !on(switch),
                    Waits::Blocked | Waits::Unreached => true,
                }
        })
    }

    /// Whether an account older than the guide is given `thread` whole.
    #[must_use]
    pub fn old_done(&self, thread: &str) -> bool {
        (self.old_done.iter()).any(|of| of.eq_ignore_ascii_case(thread))
    }

    /// Whether trvd runs `thread`.
    #[must_use]
    pub fn runs(&self, thread: &str) -> bool {
        self.threads
            .iter()
            .any(|of| of.eq_ignore_ascii_case(thread))
    }

    /// Whether the objective `id` is a step the client neither lists nor tracks: a step of a
    /// `hidden` thread (module docs), or another thread's than the tracked one with no name (ours:
    /// the expertise threads open with one, `expertise_fishing_00_adventurecompleted` waiting for
    /// `golden_thread_22_quest`, which would show as a card with no title).
    #[must_use]
    pub fn hides(&self, book: &Activities, id: &str) -> bool {
        let Some((thread, _)) = book.thread_of(id) else {
            return false;
        };
        let gate = !thread.eq_ignore_ascii_case(&self.tracked);
        let nameless = gate && book.get(id).is_some_and(|step| step.name.is_empty());
        nameless || self.hidden.iter().any(|of| of.eq_ignore_ascii_case(thread))
    }
}

/// Where [`Adventurer::give_thread`] puts a thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadStart<'a> {
    /// Every step done at this Unix ms, none held.
    Done(i64),
    /// This step held, the steps before it done.
    At(&'a str),
}

pub use crate::adventures::Standing;

impl Adventurer {
    /// Whether it was given a state of `thread`.
    #[must_use]
    pub fn has_thread(&self, thread: &str) -> bool {
        self.threads.contains(thread)
    }

    /// Whether it holds `thread` only as an older account was once given it whole, every step done
    /// at `done_ms` and none held: what trvd gave before the thread was begun instead (`old_done`).
    #[must_use]
    pub fn given_whole(&self, book: &Activities, thread: &str, done_ms: i64) -> bool {
        let Some(steps) = book.threads.get(thread) else {
            return false;
        };
        let done = |step: &String| {
            (self.completed.iter()).any(|(id, at)| id.eq_ignore_ascii_case(step) && *at == done_ms)
        };
        let held = |step: &String| self.get(step).is_some();
        self.has_thread(thread) && steps.iter().all(done) && !steps.iter().any(held)
    }

    /// Whether it completed the objective `id`.
    #[must_use]
    pub fn reached(&self, id: &str) -> bool {
        self.completed
            .keys()
            .any(|done| done.eq_ignore_ascii_case(id))
    }

    /// Holds the step `id` at `now` from no giver, with no end, by the one rule of every hold
    /// ([`Adventurer::hold`]; module docs); `None` when the book lacks it.
    fn hold_step(
        &mut self,
        book: &Activities,
        id: &str,
        now: i64,
        standing: Standing<'_>,
    ) -> Option<Held> {
        let activity = book.get(id)?;
        Some(self.hold(activity, (0, false), now, standing).0)
    }

    /// Gives it `thread`'s state `start` at `now` (module docs): its steps held or done before are
    /// forgotten, then those before the start done and the start held, tracked when `tracked`
    /// names the thread. The step held, if any; `None` too for a thread or start step the book
    /// lacks, which changes nothing.
    pub fn give_thread(
        &mut self,
        book: &Activities,
        (thread, tracked): (&str, &str),
        start: ThreadStart<'_>,
        now: i64,
        standing: Standing<'_>,
    ) -> Option<Held> {
        let steps = book.threads.get(thread)?;
        let first_held = match start {
            ThreadStart::Done(_) => steps.len(),
            ThreadStart::At(step) => steps.iter().position(|of| of.eq_ignore_ascii_case(step))?,
        };
        let done_at = match start {
            ThreadStart::Done(ms) => ms,
            ThreadStart::At(_) => now,
        };
        let of_thread = |id: &str| steps.iter().any(|step| step.eq_ignore_ascii_case(id));
        self.held.retain(|held| !of_thread(&held.id));
        self.completed.retain(|id, _| !of_thread(id));
        if of_thread(&self.tracked) {
            self.tracked.clear();
        }
        for step in &steps[..first_held] {
            self.completed.insert(step.clone(), done_at);
        }
        self.threads.insert(thread.to_owned());
        let step = steps.get(first_held)?.clone();
        let held = self.hold_step(book, &step, now, standing)?;
        if thread.eq_ignore_ascii_case(tracked) {
            self.tracked.clone_from(&held.id);
        }
        Some(held)
    }

    /// After its completion of `done` at `now`: the next step of `done`'s thread held when it runs
    /// that thread (`data`), tracked when the thread is the tracked one (module docs); a step
    /// after it completed before, or one the book lacks, is passed over for the first one after it
    /// that is neither (ours: an admin's completion of a later step, a patch that drops one). The
    /// step held; `None` for an objective of no thread it runs, the thread's last step, or a next
    /// step it already holds.
    pub fn advance(
        &mut self,
        book: &Activities,
        data: &ThreadData,
        done: &str,
        now: i64,
        standing: Standing<'_>,
    ) -> Option<Held> {
        let (thread, at) = book.thread_of(done)?;
        if !data.runs(thread) || !self.has_thread(thread) {
            return None;
        }
        let next = self.next_step(book, thread, at + 1)?;
        if self.get(&next).is_some() {
            return None;
        }
        let tracked = thread.eq_ignore_ascii_case(&data.tracked);
        let held = self.hold_step(book, &next, now, standing)?;
        if tracked {
            self.tracked.clone_from(&held.id);
        }
        Some(held)
    }

    /// The first step of `thread` from its index `from` on that the book defines and it did not
    /// complete; `None` past its last.
    fn next_step(&self, book: &Activities, thread: &str, from: usize) -> Option<String> {
        let steps = book.threads.get(thread)?;
        let open = |step: &&String| book.get(step).is_some() && !self.reached(step);
        steps.get(from..)?.iter().find(open).cloned()
    }

    /// Repairs at a join at `now` what each thread `data` runs holds (ours; module docs): of a
    /// thread it was given, either its last step is completed or exactly one step the book defines
    /// is held, the first open one after the last it completed ([`Adventurer::advance`]'s), at
    /// `standing`; a held id the book lacks goes, as does a step of a thread it was given that trvd
    /// runs no more; a second held step of a thread goes, and so does the completion of a step after
    /// the one held, which no play reaches before it (a record an older trvd left; the NPCs' gates
    /// read it, FACT 0x1DE: Qubesly 04 hid while `golden_thread_19_equipped` stood done before 17).
    /// Whether it changed anything.
    pub fn repair_threads(
        &mut self,
        book: &Activities,
        data: &ThreadData,
        now: i64,
        standing: Standing<'_>,
    ) -> bool {
        let before = self.held.len();
        // A held id the book lacks can be neither shown nor met.
        self.held.retain(|held| book.get(&held.id).is_some());
        let mut changed = self.held.len() != before;
        let given: Vec<String> = self.threads.iter().cloned().collect();
        for thread in &given {
            let Some(steps) = book.threads.get(thread.as_str()) else {
                continue;
            };
            let of_thread = |id: &str| steps.iter().any(|step| step.eq_ignore_ascii_case(id));
            let held: Vec<String> = (self.held.iter())
                .filter(|held| !held.done && of_thread(&held.id))
                .map(|held| held.id.clone())
                .collect();
            if !data.runs(thread) {
                // A thread trvd ran once and runs no more lets its step go.
                for id in &held {
                    self.abandon(id);
                }
                changed |= !held.is_empty();
                continue;
            }
            // One step at a time: the first held stays.
            for id in held.iter().skip(1) {
                self.abandon(id);
                changed = true;
            }
            if let Some(first) = held.first() {
                let at = steps
                    .iter()
                    .position(|step| step.eq_ignore_ascii_case(first));
                let after = at.map_or(&[][..], |at| &steps[at + 1..]);
                let later = |id: &String| after.iter().any(|step| step.eq_ignore_ascii_case(id));
                let before = self.completed.len();
                self.completed.retain(|id, _| !later(id));
                changed |= self.completed.len() != before;
                continue;
            }
            let last = steps.iter().rposition(|step| self.reached(step));
            let from = last.map_or(0, |at| at + 1);
            let Some(next) = self.next_step(book, thread, from) else {
                continue;
            };
            if self.hold_step(book, &next, now, standing).is_some() {
                if thread.eq_ignore_ascii_case(&data.tracked) {
                    self.tracked.clone_from(&next);
                }
                changed = true;
            }
        }
        changed
    }

    /// Holds the cyclic objective `id` for `cycle` at `now` from no giver (`cyclic`), the player at
    /// `standing`: unless it was held in that cycle already, its completion of an earlier cycle is
    /// forgotten and it is held anew, its cycle kept (0x23A f13). The objective held; `None` when
    /// it was held in `cycle` or the book lacks it.
    pub fn hold_cycle(
        &mut self,
        book: &Activities,
        id: &str,
        (cycle, now): (i64, i64),
        standing: Standing<'_>,
    ) -> Option<Held> {
        if self.cycles.get(id) == Some(&cycle) || book.get(id).is_none() {
            return None;
        }
        self.completed
            .retain(|done, _| !done.eq_ignore_ascii_case(id));
        let held = self.hold_step(book, id, now, standing)?;
        self.cycles.insert(id.to_owned(), cycle);
        Some(held)
    }

    /// Moves the tracker off a step of a hidden thread, which the client cannot track (FACT
    /// `FUN_1402dd740`, `FUN_140723760`): to the tracked thread's held step, else to none. Whether
    /// it moved.
    pub fn untrack_hidden(&mut self, book: &Activities, data: &ThreadData) -> bool {
        if !self.hidden(book, data, &self.tracked) {
            return false;
        }
        let of_tracked = |id: &str| {
            let thread = book.thread_of(id).map(|(thread, _)| thread);
            thread.is_some_and(|thread| thread.eq_ignore_ascii_case(&data.tracked))
        };
        let shown = |held: &&Held| !held.done && !self.hidden(book, data, &held.id);
        let step = (self.held.iter()).find(|held| shown(held) && of_tracked(&held.id));
        self.tracked = step.map(|held| held.id.clone()).unwrap_or_default();
        true
    }

    /// Whether its held state `id` is hidden (base f1): as the player's `SetHidden` last set it,
    /// else as `data` hides its thread ([`ThreadData::hides`]).
    #[must_use]
    pub fn hidden(&self, book: &Activities, data: &ThreadData, id: &str) -> bool {
        let set = self.get(id).and_then(|held| held.hidden);
        set.unwrap_or_else(|| data.hides(book, id))
    }

    /// The held steps `data` completes as soon as held, `on` the switches on, not yet completed.
    #[must_use]
    pub fn due_at_once(&self, data: &ThreadData, on: impl Fn(Switch) -> bool) -> Vec<String> {
        let held = self.held.iter().filter(|held| !held.done);
        let due = held.filter(|held| data.completes_at_once(&held.id, &on));
        due.map(|held| held.id.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adventures::Event;
    use libretrv_content::tables::{Activity, Objective};

    const NOON: i64 = 1_792_000_800_000;
    const HUB: &str = "golden_thread_adventureworld_hub";
    const QUBESLY: &str = "golden_thread_00_interact";
    const HIGHLANDS: &str = "golden_thread_01_requestworld";
    const DUNGEON: &str = "golden_thread_02_metric";
    const AGAIN: &str = "golden_thread_03_metric";
    const TALK: &str = "golden_thread_04_interact";
    const QUESTS: i64 = 7;

    fn step(id: &str, kind: &str, claim: &str, objective: Objective) -> Activity {
        Activity {
            id: id.into(),
            category: 1,
            claim: claim.into(),
            objective: Objective {
                kind: kind.into(),
                count: objective.count.max(1),
                ..objective
            },
            ..Activity::default()
        }
    }

    /// The golden thread's hub part as the install writes it: the tutorial's last step, the hub,
    /// Qubesly 01, the Highlands world, two dungeons, Qubesly 02.
    fn book() -> Activities {
        let world = |name: &str, zone| Objective {
            world: Some(name.into()),
            zone: Some(zone),
            ..Objective::default()
        };
        let talk = |prefab: &str| Objective {
            targets: vec![prefab.into()],
            ..Objective::default()
        };
        let dungeons = |count| Objective {
            metric: Some(QUESTS),
            count,
            ..Objective::default()
        };
        let style = "golden_thread_adventureworld_apply_style";
        let mut book = Activities::default();
        for activity in [
            step(style, "equipped", style, Objective::default()),
            step(HUB, "requestWorld", HUB, world("Hub", -1)),
            step(
                QUBESLY,
                "interacted",
                "",
                talk("npc/hub/qubesly_scriptable_01"),
            ),
            step(HIGHLANDS, "requestWorld", "flux", world("Adventure", 0)),
            step(DUNGEON, "metric", "bombs", dungeons(1)),
            step(AGAIN, "metric", "chaos", dungeons(1)),
            step(
                TALK,
                "interacted",
                "flux",
                talk("npc/hub/qubesly_scriptable_02"),
            ),
        ] {
            book.by_id
                .insert(activity.id.to_ascii_lowercase(), activity);
        }
        let order = [style, HUB, QUBESLY, HIGHLANDS, DUNGEON, AGAIN, TALK];
        let order = order.iter().map(|id| (*id).to_owned()).collect();
        book.threads.insert("golden_thread".into(), order);
        book
    }

    /// F12: every hold starts at the player's standing, by one rule: a thread given at a join, its
    /// next step, a repair, a cycle and an accept alike. A reached kind and a collection unlock at
    /// the standing (met at once when it meets the count), a metric from its counter then.
    #[test]
    fn every_hold_starts_at_the_standing() {
        const LEVEL: &str = "qf2_level";
        const UNLOCKS: &str = "qf2_unlocks";
        const COUNTER: &str = "qf2_counter";
        let mut book = Activities::default();
        let unlocks = Objective {
            count: 3,
            ..Objective::default()
        };
        let counter = Objective {
            metric: Some(QUESTS),
            count: 2,
            ..Objective::default()
        };
        let level = Objective {
            count: 5,
            ..Objective::default()
        };
        for activity in [
            step(LEVEL, "classLevel", "", level),
            step(UNLOCKS, "collectionUnlock", "", unlocks),
            step(COUNTER, "metric", "", counter),
        ] {
            book.by_id.insert(activity.id.clone(), activity);
        }
        let order = [LEVEL, UNLOCKS, COUNTER].map(str::to_owned).to_vec();
        book.threads.insert("golden_thread".into(), order);
        let standing = |objective: &Objective| match objective.kind_folded().as_str() {
            "classlevel" => 3,
            "collectionunlock" => 9,
            "metric" => 40,
            _ => 0,
        };
        let data = ThreadData::builtin();
        let mut me = Adventurer::new(NOON);
        let start = ThreadStart::At(LEVEL);
        let held = me.give_thread(&book, ("golden_thread", ""), start, NOON, &standing);
        assert_eq!(held.map(|held| held.progress), Some(3), "a join's thread");
        me.abandon(LEVEL);
        assert!(me.repair_threads(&book, data, NOON, &standing));
        assert_eq!(me.get(LEVEL).map(|held| held.progress), Some(3), "a repair");
        me.complete(&book, LEVEL, NOON);
        let next = me.advance(&book, data, LEVEL, NOON, &standing);
        assert_eq!(
            next.map(|held| held.progress),
            Some(3),
            "a next step, met at once"
        );
        assert_eq!(me.due(&book, |_| 40), [UNLOCKS]);
        let cycled = me.hold_cycle(&book, COUNTER, (1, NOON), &standing).unwrap();
        assert_eq!((cycled.progress, cycled.baseline), (0, 40), "a cycle");
        assert!(!me.due(&book, |_| 41).contains(&COUNTER.to_owned()));
        assert!(me.due(&book, |_| 42).contains(&COUNTER.to_owned()));
        let mut other = Adventurer::new(NOON);
        let accepted = other.accept(&book, &book.by_id[LEVEL], (0, true), NOON, &standing);
        assert_eq!(accepted.map(|(held, _)| held.progress), Ok(3), "an accept");
    }

    /// Completes whatever is met with `quests` dungeons done, holding each next step; the ids
    /// completed in order.
    fn settle(me: &mut Adventurer, book: &Activities, quests: i64, now: i64) -> Vec<String> {
        let data = ThreadData::builtin();
        let standing = |objective: &Objective| match objective.metric {
            Some(QUESTS) => quests,
            _ => 0,
        };
        let mut done = Vec::new();
        loop {
            let due = me.due(book, |_| quests);
            let Some(id) = due.first() else {
                return done;
            };
            let completion = me.complete(book, id, now).unwrap();
            me.advance(book, data, &completion.id, now, &standing);
            done.push(completion.id);
        }
    }

    /// A new player from the hub step to Qubesly 02: entering the hub completes the hub step and
    /// holds Qubesly 01 tracked; its interaction holds the Highlands world; entering a Novice world
    /// holds the dungeon step with the dungeons done so far as its baseline, and two dungeons later
    /// Qubesly 02 is held and tracked. Today's Quests count rises once per step with a claim.
    #[test]
    fn a_new_player_walks_the_golden_thread_from_the_hub_to_the_second_qubesly() {
        let (book, data) = (book(), ThreadData::builtin());
        let mut me = Adventurer::new(NOON);
        let none = |_: &Objective| 0;
        let at = (data.tracked.as_str(), data.tracked.as_str());
        let held = me.give_thread(&book, at, ThreadStart::At(HUB), NOON, &none);
        assert_eq!(held.map(|held| held.id), Some(HUB.to_owned()));
        assert_eq!(me.tracked, HUB);
        assert!(me.reached("golden_thread_adventureworld_apply_style"));
        assert!(me.has_thread("golden_thread"));

        // The hub: its step done, Qubesly 01 held and tracked.
        let hub = Event::Entered {
            kind: "Hub",
            zone: 0,
            place: None,
        };
        assert_eq!(me.progress(&book, &hub, &[]), [(HUB.to_owned(), 1)]);
        assert_eq!(settle(&mut me, &book, 3, NOON + 1), [HUB]);
        assert_eq!((me.tracked.as_str(), me.count(1)), (QUBESLY, 1));

        // Another Qubesly moves nothing; Qubesly 01 holds the Highlands world, its step no claim.
        let other = Event::Interacted {
            prefab: "npc/hub/qubesly_scriptable_02",
        };
        assert!(me.progress(&book, &other, &[]).is_empty());
        let qubesly = Event::Interacted {
            prefab: "npc/hub/qubesly_scriptable_01",
        };
        me.progress(&book, &qubesly, &[]);
        assert_eq!(settle(&mut me, &book, 3, NOON + 2), [QUBESLY]);
        assert_eq!((me.tracked.as_str(), me.count(1)), (HIGHLANDS, 1));

        // A Novice world: the dungeon step held from the 3 dungeons done so far.
        let novice = Event::Entered {
            kind: "Adventure",
            zone: 0,
            place: None,
        };
        me.progress(&book, &novice, &["highlands"]);
        assert_eq!(settle(&mut me, &book, 3, NOON + 3), [HIGHLANDS]);
        assert_eq!(me.get(DUNGEON).map(|held| held.baseline), Some(3));
        assert!(settle(&mut me, &book, 3, NOON + 4).is_empty());
        assert_eq!(settle(&mut me, &book, 4, NOON + 5), [DUNGEON]);
        assert_eq!(settle(&mut me, &book, 5, NOON + 6), [AGAIN]);
        assert_eq!((me.tracked.as_str(), me.count(1)), (TALK, 4));
        assert_eq!(me.held.iter().filter(|held| !held.done).count(), 1);
    }

    /// An older account is given the whole thread done, holding nothing; an admin's start gives it
    /// back at a step with every one before done and those after it forgotten.
    #[test]
    fn a_thread_given_whole_holds_nothing_and_a_start_gives_it_back() {
        let (book, data) = (book(), ThreadData::builtin());
        let mut me = Adventurer::new(NOON);
        let none = |_: &Objective| 0;
        let at = ("golden_thread", data.tracked.as_str());
        let done = ThreadStart::Done(data.done_ms);
        assert!(me.give_thread(&book, at, done, NOON, &none).is_none());
        assert_eq!(me.completed.len(), 7);
        assert!(me.held.is_empty() && me.tracked.is_empty());
        assert!(me.advance(&book, data, TALK, NOON, &none).is_none());

        let held = me.give_thread(&book, at, ThreadStart::At(DUNGEON), NOON, &none);
        assert_eq!(held.map(|held| held.id), Some(DUNGEON.to_owned()));
        assert!(me.reached(HIGHLANDS) && !me.reached(DUNGEON) && !me.reached(TALK));
        assert_eq!(me.tracked, DUNGEON);
        let (all, none) = (|_| true, |_| false);
        assert!(data.completes_at_once("expertise_fluxion_03", all));
        for served in [
            "golden_thread_21_interact",
            "golden_thread_22_quest",
            "welcome_back_delve",
        ] {
            assert!(!data.completes_at_once(served, none), "{served}");
        }
        // The Everdark's steps wait for its world: at once only while `world.everdark` is off.
        let everdark = |switch| switch == Switch::Everdark;
        assert!(!data.completes_at_once("expertise_gems_42", everdark));
        assert!(data.completes_at_once("expertise_gems_42", none));
        // The Drowned World's step waits for `world.drowned` (notes/gems/build.md C6).
        let drowned = |switch| switch == Switch::Drowned;
        assert!(!data.completes_at_once("expertise_gems_13", drowned));
        assert!(data.completes_at_once("expertise_gems_13", everdark));
        assert_eq!(data.experience_of(QUBESLY), 204);
        assert!(!data.hub_npcs.is_empty());
    }

    /// The tutorial's part of the thread as the install writes it, by type: the starter class,
    /// two interactions, a harvest, a craft, a mount, a claim, an equip and a style, then the hub.
    fn tutorial() -> (Activities, Vec<&'static str>) {
        let tutorial = |step: &str| format!("golden_thread_adventureworld_{step}");
        let named = |list: &[&str]| list.iter().map(|of| (*of).to_owned()).collect();
        let steps: [(&str, &str, Objective); 10] = [
            ("select_starter_class", "starterclass", Objective::default()),
            (
                "interact_qubesly",
                "interacted",
                Objective {
                    targets: named(&["npc/tutorial/startingzone_qubesly_scriptable_01"]),
                    ..Objective::default()
                },
            ),
            (
                "interact_feedtrough",
                "interacted",
                Objective {
                    targets: named(&[
                        "placeable/crafting/tutorial_startingzone_feedtrough_interactive",
                    ]),
                    ..Objective::default()
                },
            ),
            (
                "harvest_feed",
                "itemacquired",
                Objective {
                    targets: named(&["item/crafting/bulb_sun"]),
                    count: 3,
                    ..Objective::default()
                },
            ),
            (
                "craft_feed",
                "craftingComplete",
                Objective {
                    recipes: named(&["recipe_item_consumable_tutorial_startingzone_refill_trough"]),
                    ..Objective::default()
                },
            ),
            ("mount", "mounttype", Objective::default()),
            ("cornerstone", "cornerstoneClaimed", Objective::default()),
            (
                "equip_gear",
                "equipped",
                Objective {
                    slots: vec![0, 4, 5, 6],
                    ..Objective::default()
                },
            ),
            (
                "apply_style",
                "equipped",
                Objective {
                    collections: vec![0],
                    ..Objective::default()
                },
            ),
            (
                "hub",
                "requestWorld",
                Objective {
                    world: Some("Hub".into()),
                    zone: Some(-1),
                    ..Objective::default()
                },
            ),
        ];
        let mut book = Activities::default();
        let mut order = Vec::new();
        for (name, kind, objective) in steps {
            let id = tutorial(name);
            let claim = if name == "interact_qubesly" {
                id.clone()
            } else {
                String::new()
            };
            book.by_id
                .insert(id.clone(), step(&id, kind, &claim, objective));
            order.push(id);
        }
        book.threads.insert("golden_thread".into(), order);
        let ids = [
            "select_starter_class",
            "interact_qubesly",
            "interact_feedtrough",
            "harvest_feed",
            "craft_feed",
            "mount",
            "cornerstone",
            "equip_gear",
            "apply_style",
            "hub",
        ];
        (book, ids.to_vec())
    }

    /// The tutorial's steps on the same engine: a player at the starter class who picks one,
    /// talks to the village Qubesly (owed that step's claim, the install's five Origin Portal
    /// Potions), works the trough, harvests three bulbs, crafts the feed, mounts, claims a plot,
    /// equips a piece of gear and chooses a style holds the hub step, tracked; a wrong recipe or a
    /// second bulb short of three moves nothing on.
    #[test]
    fn the_tutorials_steps_run_on_the_thread_from_the_starter_class_to_the_hub() {
        let (book, ids) = tutorial();
        let id = |at: usize| format!("golden_thread_adventureworld_{}", ids[at]);
        let data = ThreadData::builtin();
        let mut me = Adventurer::new(NOON);
        let none = |_: &Objective| 0;
        let at = ("golden_thread", data.tracked.as_str());
        let first = id(0);
        me.give_thread(&book, at, ThreadStart::At(&first), NOON, &none);
        let act = |me: &mut Adventurer, event: Event<'_>| {
            me.progress(&book, &event, &["peacefulhills"]);
            settle(me, &book, 0, NOON)
        };
        assert_eq!(act(&mut me, Event::StarterClassChosen), [id(0)]);

        let qubesly = Event::Interacted {
            prefab: "npc/tutorial/startingzone_qubesly_scriptable_01",
        };
        me.progress(&book, &qubesly, &[]);
        let done = me.complete(&book, &id(1), NOON).unwrap();
        assert_eq!(done.claim, id(1));
        me.advance(&book, data, &done.id, NOON, &none);
        assert_eq!(me.tracked, id(2));

        let trough = Event::Interacted {
            prefab: "placeable/crafting/tutorial_startingzone_feedtrough_interactive",
        };
        assert_eq!(act(&mut me, trough), [id(2)]);
        let bulbs = |count| Event::Gained {
            prefab: "item/crafting/bulb_sun",
            count,
            tags: &[],
            looted: true,
        };
        assert!(act(&mut me, bulbs(2)).is_empty());
        assert_eq!(act(&mut me, bulbs(1)), [id(3)]);
        let craft = |recipe| Event::Crafted {
            recipe,
            station: "",
            count: 1,
        };
        assert!(act(&mut me, craft("recipe_barbershop")).is_empty());
        let feed = "recipe_item_consumable_tutorial_startingzone_refill_trough";
        assert_eq!(act(&mut me, craft(feed)), [id(4)]);
        assert_eq!(act(&mut me, Event::Mounted), [id(5)]);
        assert_eq!(act(&mut me, Event::CornerstoneClaimed), [id(6)]);
        assert_eq!(act(&mut me, Event::Equipped { slot: 4 }), [id(7)]);
        assert_eq!(act(&mut me, Event::Chose { kind: 0 }), [id(8)]);
        assert_eq!(me.tracked, id(9));
    }

    /// Steps 18 to 23 as the install writes them, from the ring's rank to the hub's last
    /// Qubesly-chosen NPC, the Delve's two among them.
    fn crafters_corner() -> Activities {
        let named = |list: &[&str]| list.iter().map(|of| (*of).to_owned()).collect::<Vec<_>>();
        let talk = |prefab: &str| Objective {
            targets: named(&[prefab]),
            ..Objective::default()
        };
        let steps = [
            (
                "golden_thread_18_professionRank",
                "professionRank",
                Objective {
                    targets: named(&["Ringcrafting"]),
                    ..Objective::default()
                },
            ),
            (
                "golden_thread_19_equipped",
                "equipped",
                Objective {
                    slots: vec![6],
                    ..Objective::default()
                },
            ),
            (
                "golden_thread_19_gearcraft_interact_bench",
                "interacted",
                talk("placeable/crafting/workbench_gearcrafting_interactive"),
            ),
            (
                "golden_thread_19_gearcraft_interact_npc",
                "interacted",
                talk("npc/hub/merchant_gearcrafting"),
            ),
            (
                "golden_thread_19_gearcraft_craft",
                "craftingComplete",
                Objective {
                    recipes: named(&["recipe_gearcrafting_hat_00", "recipe_gearcrafting_face_00"]),
                    ..Objective::default()
                },
            ),
            (
                "golden_thread_19_gearcraft_openlootbox",
                "itemconsumed",
                talk("item/lootbox/gearcrafting"),
            ),
            (
                "golden_thread_20_interact",
                "interacted",
                talk("npc/hub/qubesly_scriptable_05"),
            ),
            (
                "golden_thread_21_interact",
                "interacted",
                talk("placeable/matchmaker_delve_public_interactive"),
            ),
            (
                "golden_thread_22_quest",
                "quest",
                Objective {
                    zones: named(&["Delve Objective"]),
                    ..Objective::default()
                },
            ),
            (
                "golden_thread_23_interact",
                "interacted",
                talk("npc/hub/pizza_scriptable_01"),
            ),
        ];
        let mut book = Activities::default();
        let mut order = Vec::new();
        for (id, kind, objective) in steps {
            book.by_id
                .insert(id.to_ascii_lowercase(), step(id, kind, "flux", objective));
            order.push(id.to_owned());
        }
        book.threads.insert("golden_thread".into(), order);
        book
    }

    /// A completion of a step after the one held, left by an older trvd, goes at the repair: the
    /// held step stays, and the gate of its NPC (Qubesly 04: 16 done, 19 not) passes again.
    #[test]
    fn the_repair_drops_a_completion_after_the_held_step() {
        let book = crafters_corner();
        let mut me = Adventurer::new(NOON);
        let at = ("golden_thread", ThreadData::builtin().tracked.as_str());
        let start = ThreadStart::At("golden_thread_18_professionRank");
        me.give_thread(&book, at, start, NOON, &|_| 0).unwrap();
        me.completed
            .insert("golden_thread_19_equipped".into(), NOON);
        me.completed
            .insert("golden_thread_20_interact".into(), NOON);
        let data = ThreadData::builtin();
        assert!(me.repair_threads(&book, data, NOON, &|_| 0));
        assert!(!me.reached("golden_thread_19_equipped"));
        assert!(!me.reached("golden_thread_20_interact"));
        let held = me.get("golden_thread_18_professionRank").unwrap();
        assert!(!held.done);
        assert!(!me.repair_threads(&book, data, NOON, &|_| 0));
    }

    /// Steps 18 to 23 from play: a ring rank already held completes the rank step at its hold,
    /// a ring equipped the equip step (a hat moves nothing), the forge, Guillermo, a Novice
    /// gearcrafting recipe and the vault box opened the four after it, Qubesly 05 step 20, the
    /// hub's Public Delve Queue sign step 21 (nothing is due before it), and step 22 waits for a
    /// quest in a delve's zone (a dungeon's in the hub's moves nothing), leaving 23 held.
    #[test]
    fn steps_18_to_23_complete_from_play_and_the_delve_floor_in_a_delve() {
        let (book, data) = (crafters_corner(), ThreadData::builtin());
        let mut me = Adventurer::new(NOON);
        let ranked = |objective: &Objective| i64::from(objective.kind_folded() == "professionrank");
        let at = ("golden_thread", data.tracked.as_str());
        let start = ThreadStart::At("golden_thread_18_professionRank");
        let held = me.give_thread(&book, at, start, NOON, &ranked).unwrap();
        assert_eq!(held.progress, 1);
        let act = |me: &mut Adventurer, event: Event<'_>| {
            me.progress(&book, &event, &["hub"]);
            settle(me, &book, 0, NOON)
        };
        assert_eq!(
            settle(&mut me, &book, 0, NOON),
            ["golden_thread_18_professionRank"]
        );
        assert!(act(&mut me, Event::Equipped { slot: 4 }).is_empty());
        assert_eq!(
            act(&mut me, Event::Equipped { slot: 6 }),
            ["golden_thread_19_equipped"]
        );
        assert_eq!(me.tracked, "golden_thread_19_gearcraft_interact_bench");
        let interacted = |prefab| Event::Interacted { prefab };
        let bench = interacted("placeable/crafting/workbench_gearcrafting_interactive");
        act(&mut me, bench);
        act(&mut me, interacted("npc/hub/merchant_gearcrafting"));
        let craft = Event::Crafted {
            recipe: "recipe_gearcrafting_hat_00",
            station: "placeable/crafting/workbench_gearcrafting_interactive",
            count: 1,
        };
        act(&mut me, craft);
        let opened = Event::Consumed {
            prefab: "item/lootbox/gearcrafting",
            tags: &[],
            count: 1,
        };
        assert_eq!(
            act(&mut me, opened),
            ["golden_thread_19_gearcraft_openlootbox"]
        );
        act(&mut me, interacted("npc/hub/qubesly_scriptable_05"));
        assert_eq!(me.tracked, "golden_thread_21_interact");

        // The queue sign's interaction completes step 21; nothing was due before it.
        assert!(me.due_at_once(data, |_| true).is_empty());
        let sign = interacted("placeable/matchmaker_delve_public_interactive");
        assert_eq!(act(&mut me, sign), ["golden_thread_21_interact"]);
        // Step 22 is no longer due at once: a quest elsewhere leaves it, a delve's completes it
        // (data/adventures.yaml: `Delve Objective` names the zone `delve`).
        assert!(me.due_at_once(data, |_| true).is_empty());
        let quest = |name| Event::Quest { name, zone: 12 };
        assert!(act(&mut me, quest(None)).is_empty());
        me.progress(&book, &quest(Some("delve_boss_prophet")), &["delve"]);
        assert_eq!(settle(&mut me, &book, 0, NOON), ["golden_thread_22_quest"]);
        assert_eq!(me.tracked, "golden_thread_23_interact");
    }

    /// The two hidden threads trvd runs beside the golden thread hold their one step each, untracked:
    /// the horseshoes' craft completes the craft step and holds nothing after it; the power rank
    /// step counts the rank told, completing at its total, and a player already past it at the
    /// hold completes at once.
    #[test]
    fn the_hidden_golden_threads_run_one_step_at_a_time() {
        const SHOES: &str = "golden_thread_hidden_craft_shoes";
        const RANK: &str = "golden_thread_hidden_power_rank";
        let data = ThreadData::builtin();
        assert!(data.runs(SHOES) && data.runs(RANK));
        let mut book = book();
        let shoes = Objective {
            recipes: vec![
                "recipe_magrider_starter".into(),
                "recipe_item_consumable_tutorial_startingzone_horseshoes".into(),
            ],
            ..Objective::default()
        };
        let rank = Objective {
            count: 60,
            stats: vec![crate::stats::POWER_RANK as i64],
            ..Objective::default()
        };
        for (id, kind, objective) in [
            (SHOES, "craftingComplete", shoes),
            (RANK, "statTotal", rank),
        ] {
            book.by_id.insert(id.into(), step(id, kind, id, objective));
            book.threads.insert(id.into(), vec![id.into()]);
        }
        let none = |_: &Objective| 0;
        let mut me = Adventurer::new(NOON);
        let golden = (data.tracked.as_str(), data.tracked.as_str());
        me.give_thread(&book, golden, ThreadStart::At(HUB), NOON, &none);
        for thread in [SHOES, RANK] {
            let held = me.give_thread(
                &book,
                (thread, &data.tracked),
                ThreadStart::At(thread),
                NOON,
                &none,
            );
            assert_eq!(held.map(|held| held.id), Some(thread.to_owned()));
        }
        assert_eq!(me.tracked, HUB, "a hidden step is never tracked");

        // Another craft moves nothing; the horseshoes complete the craft step and hold no next.
        let craft = |recipe| Event::Crafted {
            recipe,
            station: "",
            count: 1,
        };
        assert!(
            me.progress(&book, &craft("recipe_refill_trough"), &[])
                .is_empty()
        );
        let made = craft("recipe_item_consumable_tutorial_startingzone_horseshoes");
        assert_eq!(me.progress(&book, &made, &[]), [(SHOES.to_owned(), 1)]);
        assert_eq!(me.due(&book, |_| 0), [SHOES]);
        let done = me.complete(&book, SHOES, NOON + 1).unwrap();
        assert!((done.counted, done.claim.as_str()) == (true, SHOES));
        assert!(me.advance(&book, data, SHOES, NOON + 1, &none).is_none());

        // The power rank counts what it reaches, the step done at 60.
        let rank = |total| Event::StatTotal {
            stat: crate::stats::POWER_RANK as i64,
            total,
        };
        let other = Event::StatTotal {
            stat: 2,
            total: 900,
        };
        assert!(me.progress(&book, &other, &[]).is_empty());
        assert_eq!(me.progress(&book, &rank(45), &[]), [(RANK.to_owned(), 45)]);
        assert!(me.progress(&book, &rank(30), &[]).is_empty());
        assert!(me.due(&book, |_| 0).is_empty());
        assert_eq!(me.progress(&book, &rank(75), &[]), [(RANK.to_owned(), 60)]);
        assert_eq!(me.due(&book, |_| 0), [RANK]);
        assert_eq!(me.tracked, HUB);

        // A player at power rank 75 when the step is given holds it met.
        let mut strong = Adventurer::new(NOON);
        let at_75 = |objective: &Objective| if objective.stats.is_empty() { 0 } else { 75 };
        strong.give_thread(
            &book,
            (RANK, &data.tracked),
            ThreadStart::At(RANK),
            NOON,
            &at_75,
        );
        assert_eq!(strong.due(&book, |_| 0), [RANK]);
    }

    /// The fishing expertise thread runs beside the golden thread (data/golden_thread.yaml): its
    /// nameless gate is hidden and its named steps shown; its pool step counts only a catch whose
    /// fish carries the pool tag it asks (FACT: `pools_<liquid>_<rarity>` on the pool fish).
    #[test]
    fn the_fishing_expertise_thread_hides_its_gate_and_counts_pool_fish_by_tag() {
        const GATE: &str = "expertise_fishing_00_adventurecompleted";
        const POOLS: &str = "expertise_fishing_14_itemfished";
        const THREAD: &str = "expertise_fishing";
        let data = ThreadData::builtin();
        assert!(data.runs(THREAD));
        let mut book = book();
        let gate = step(GATE, "adventureCompleted", "", Objective::default());
        let pools = Objective {
            tags: vec!["pools_water_common".into()],
            ..Objective::default()
        };
        let named = Activity {
            name: "$prefabs_meta_activities_expertise_fishing_14_name".into(),
            ..step(POOLS, "itemFished", THREAD, pools)
        };
        book.by_id.insert(GATE.into(), gate);
        book.by_id.insert(POOLS.into(), named);
        book.threads
            .insert(THREAD.into(), vec![GATE.into(), POOLS.into()]);
        assert!(data.hides(&book, GATE) && !data.hides(&book, POOLS));
        let mut me = Adventurer::new(NOON);
        let none = |_: &Objective| 0;
        let at = (THREAD, data.tracked.as_str());
        me.give_thread(&book, at, ThreadStart::At(POOLS), NOON, &none)
            .unwrap();
        let open = ["common_01".to_owned(), "pool_coral".to_owned()];
        let pooled = ["common_03".to_owned(), "pools_water_common".to_owned()];
        let caught = Event::Fished {
            prefab: "item/fish/water/common_01",
            tags: &open,
        };
        assert!(me.progress(&book, &caught, &[]).is_empty());
        let caught = Event::Fished {
            prefab: "item/fish/water/common_03",
            tags: &pooled,
        };
        assert_eq!(me.progress(&book, &caught, &[]), [(POOLS.to_owned(), 1)]);
    }

    /// A Geodian thread step (category 6) that waits for `golden_thread_22_quest` is met at once
    /// by an account that completed that step before it held the thread, as a Quests step is.
    #[test]
    fn a_threads_step_on_an_objective_done_before_is_met_at_once() {
        const DONE: &str = "golden_thread_22_quest";
        const NEG: &str = "geodianthread_neg01_adventurecompleted";
        const THREAD: &str = "geodian_thread";
        let mut book = book();
        let waits = Objective {
            targets: vec![DONE.into()],
            ..Objective::default()
        };
        let neg = Activity {
            category: 6,
            ..step(NEG, "adventureCompleted", "", waits)
        };
        book.by_id.insert(NEG.into(), neg);
        book.threads.insert(THREAD.into(), vec![NEG.into()]);
        let mut me = Adventurer::new(NOON);
        me.completed.insert(DONE.into(), NOON - 1);
        let none = |_: &Objective| 0;
        me.give_thread(
            &book,
            (THREAD, "golden_thread"),
            ThreadStart::At(NEG),
            NOON,
            &none,
        )
        .unwrap();
        assert_eq!(me.due(&book, |_| 0), [NEG]);
    }
}

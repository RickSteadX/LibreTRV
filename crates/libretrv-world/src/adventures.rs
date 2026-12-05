//! A player's adventures (the daily objectives the Adventures window lists), as a pure model: what
//! it holds, the accept rules, progress by what it does, completion, the day's counters and the
//! end of an adventure's time. trvd's world host keeps one per player and tells its client
//! (libretrvd's `adventures`); the definitions are the install's ([`Activities`]).
//!
//! The accept rules are the client's own (FACT, `FUN_140723630`, which shows the refusal's text
//! and sends nothing), checked again here with the server's own: the adventure exists, its giver
//! offers it ([`libretrv_content::tables::AdventureSource::offers`]). Refusals, the client's codes:
//! 1 completed in its period (`$DailyActivityCompleted`), 2 to 4 the active limit of the club,
//! the Agency or the Geodian Guild, 5 already held, 6 another category's limit; a category with
//! limit 0 refuses, one not listed has none (FACT, `prefabs/meta/activity` f3). A day's completions
//! past the category's cap (f5) refuse a non-club adventure and pay nothing (FACT the client's
//! rule, `FUN_1403c19b0`; INFERRED the server pays nothing); a club adventure may still be taken,
//! as the client asks `$AcceptClubActivityLimit`, and pays nothing.
//!
//! An adventure runs from its accept for its definition's seconds (the state's f8, OBSERVED: f9 +
//! 64,800 s), then ends unpaid (INFERRED). The day's counters (0x23A f11, one per category,
//! OBSERVED 12) start anew at 11:00 UTC (ours: the game day of trvd's other dailies; OBSERVED a
//! whole f11 of zeros at a login), and an adventure completed since the day's start counts as done
//! for the day (INFERRED, the client's "done today" test reads f8, `FUN_140722d60`). A completion
//! counts there only when its objective pays a claim (OBSERVED 16 of 16 golden-thread completions
//! with a claim added one, and a step and a gate without one none, the new-account capture).
//!
//! The threads' steps (the golden thread's Qubesly quests and tutorial) are held here too, one
//! step per thread, by [`crate::golden_thread`].

use std::collections::BTreeMap;
use std::sync::LazyLock;

use libretrv_content::tables::{Activities, Activity, Objective, activity_category};
use serde::{Deserialize, Serialize};

const ADVENTURES_YAML: &str = include_str!("../../../data/adventures.yaml");

/// What data/adventures.yaml holds.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdventuresData {
    /// The currency AdventurineGainBoost raises.
    pub adventurine: String,
    /// The stat's base: the claim pays count × (base + stat) / 100.
    pub boost_base: i64,
    /// Zone tags that name a biome by another word.
    pub zone_aliases: BTreeMap<String, String>,
    /// The objective types trvd moves, with their hook.
    pub progress: BTreeMap<String, ProgressRow>,
    /// The auto-use items of the claims, by prefab, with the pick trvd rolls for each.
    pub bonus: BTreeMap<String, Bonus>,
}

/// A row of `bonus`: an auto-use item's pick.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bonus {
    /// The pick's odds, one in this many; none for no roll.
    #[serde(default)]
    pub one_in: Option<u64>,
    /// What the pick gives.
    #[serde(default)]
    pub gives: Option<String>,
    /// Its source mark.
    pub src: String,
}

/// A row of `progress`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgressRow {
    /// The hook that moves it.
    pub hook: String,
    /// Its source mark.
    pub src: String,
}

impl AdventuresData {
    /// The built-in file.
    ///
    /// # Panics
    ///
    /// When data/adventures.yaml does not read, which its test catches.
    #[must_use]
    pub fn builtin() -> &'static Self {
        static DATA: LazyLock<AdventuresData> = LazyLock::new(|| {
            serde_norway::from_str(ADVENTURES_YAML).expect("data/adventures.yaml")
        });
        &DATA
    }

    /// The Adventurine `count` pays with AdventurineGainBoost `boost`.
    #[must_use]
    pub fn boosted(&self, count: u32, boost: f32) -> u32 {
        let factor = (self.boost_base as f32 + boost).max(0.0) / 100.0;
        (count as f32 * factor).floor() as u32
    }

    /// Whether `item` is an auto-use item of the claims ([`AdventuresData::bonus`]), and what its
    /// pick gives for the roll `roll` (any number; the pick holds when it is 0 modulo the odds).
    #[must_use]
    pub fn bonus_of(&self, item: &str, roll: u64) -> Option<Option<&str>> {
        let (_, bonus) = self
            .bonus
            .iter()
            .find(|(of, _)| of.eq_ignore_ascii_case(item))?;
        let picked = bonus
            .one_in
            .is_some_and(|odds| odds > 0 && roll.is_multiple_of(odds));
        Some(bonus.gives.as_deref().filter(|_| picked))
    }

    /// Whether the requirement's zone tag `tag` names the biome `biome` ([`crate::worlds::Biome::name`]).
    #[must_use]
    pub fn zone_names(&self, tag: &str, biome: &str) -> bool {
        let alias = self
            .zone_aliases
            .iter()
            .find(|(of, _)| of.eq_ignore_ascii_case(tag));
        alias
            .map_or(tag, |(_, to)| to.as_str())
            .eq_ignore_ascii_case(biome)
    }
}

/// The milliseconds of a day.
const DAY_MS: i64 = 24 * 3_600_000;

/// One adventure a player holds (0x23A f6's state, OBSERVED fields).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Held {
    /// Its id (base f0).
    pub id: String,
    /// Its category (base f7).
    pub category: i64,
    /// The giver's entity id (base f6); 0 for none.
    pub source: i64,
    /// When it was taken, Unix ms (base f9).
    pub started: i64,
    /// When it ends, Unix ms (base f8); `None` for never.
    pub ends: Option<i64>,
    /// Its progress toward its count.
    pub progress: i64,
    /// A `metric`'s counter at the accept (its own f2, OBSERVED).
    pub baseline: i64,
    /// An `objectivesetany`'s parts' progress, by name.
    pub parts: BTreeMap<String, i64>,
    /// Whether it was completed (base f2 = 1, OBSERVED); kept until the next entry.
    pub done: bool,
    /// The club whose world a club adventure was taken in, which its completion raises
    /// (`crate::clubs` module `xp`); 0 for none (ours, kept with the record).
    pub club: i64,
}

/// A player's adventures: those it holds, its completions, the one tracked and the day's counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Adventurer {
    /// Those it holds, in accept order (f6).
    pub held: Vec<Held>,
    /// Its completions, id to Unix ms (f8, beside trvd's fixed ones).
    pub completed: BTreeMap<String, i64>,
    /// The tracked one (f9); empty for none.
    pub tracked: String,
    /// Today's completions by category (f11).
    pub today: Vec<i64>,
    /// When today's counts end, Unix ms.
    pub day_ends: i64,
    /// The threads it was given a state of ([`crate::golden_thread`]): their steps before the one
    /// held, or all of them, count done.
    pub threads: std::collections::BTreeSet<String>,
}

/// Why an accept was refused; [`Refusal::code`] the client's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// No such adventure.
    Unknown,
    /// The giver does not offer it, or is no giver.
    NotOffered,
    /// Completed since the day's start (1).
    DoneToday,
    /// The club's active limit (2).
    ClubLimit,
    /// The Agency's (3).
    AgencyLimit,
    /// The Geodian Guild's (4).
    GeodianLimit,
    /// Already held (5).
    Active,
    /// Another category's limit (6).
    TooMany,
    /// The category's daily cap, for a non-club adventure.
    DailyCap,
}

impl Refusal {
    /// The client's code of the refusal, `None` for the server's own.
    #[must_use]
    pub fn code(self) -> Option<i64> {
        match self {
            Self::DoneToday => Some(1),
            Self::ClubLimit => Some(2),
            Self::AgencyLimit => Some(3),
            Self::GeodianLimit => Some(4),
            Self::Active => Some(5),
            Self::TooMany => Some(6),
            Self::Unknown | Self::NotOffered | Self::DailyCap => None,
        }
    }
}

/// Something a player did that may move an adventure or a thread's step. `zones` in
/// [`Adventurer::progress`] gives where it stood. Each moves the objective types its variant names
/// (FACT, the types' fields; how each moves INFERRED unless the variant says).
#[derive(Debug, Clone, Copy)]
pub enum Event<'a> {
    /// It killed a mob of this prefab and these tags.
    Killed {
        /// The mob's prefab.
        prefab: &'a str,
        /// The mob's tags.
        tags: &'a [String],
    },
    /// A quest (a dungeon's or a lair's chest) credited it.
    Quest,
    /// Items of a drop or a credit reached its bag.
    Gained {
        /// The item.
        prefab: &'a str,
        /// How many.
        count: i64,
        /// The item's tags.
        tags: &'a [String],
    },
    /// It landed a catch.
    Fished {
        /// The catch.
        prefab: &'a str,
    },
    /// Another objective was completed: `adventurecompleted`, by its objective ids where it names
    /// some (FACT, the tiny-quest gate names `golden_thread_09_metric`), else by its categories.
    Completed {
        /// The objective.
        id: &'a str,
        /// Its category.
        category: i64,
    },
    /// It interacted with a world entity of this prefab: `interacted` (OBSERVED, the Qubesly's
    /// begin completed its step).
    Interacted {
        /// The entity's prefab.
        prefab: &'a str,
    },
    /// Its client said it opened this window, `SendEventActiveUI`: `activeUI` (OBSERVED).
    ActiveUi {
        /// The window's name (`ClaimsUI`, `StoreUI`, ...).
        name: &'a str,
    },
    /// It entered a world of this kind (the `requestWorld` names: `Hub`, `Adventure`, ...) and zone
    /// level: `requestWorld`, at the kind and the step's least zone level or above (OBSERVED 3 of 3
    /// at zone levels 0, 1, 2).
    Entered {
        /// The world kind's name.
        kind: &'a str,
        /// Its zone level; 0 for a world of none.
        zone: i64,
    },
    /// A craft made `count` items of `recipe` at a station of `station`'s prefab:
    /// `craftingComplete`, by its recipes and stations where it names some.
    Crafted {
        /// The recipe.
        recipe: &'a str,
        /// The station's prefab; empty for none.
        station: &'a str,
        /// How many it made.
        count: i64,
    },
    /// It used up one item of this prefab and these tags (a lootbox opened): `itemconsumed`.
    Consumed {
        /// The item.
        prefab: &'a str,
        /// Its tags.
        tags: &'a [String],
    },
    /// It equipped an item in a slot of this type: `equipped`'s slot types.
    Equipped {
        /// The slot type.
        slot: i64,
    },
    /// It chose a collectable of this `KCollectionType` in its collections window (0 a style
    /// over its gear): `equipped`'s collection types.
    Chose {
        /// The collection type.
        kind: i64,
    },
    /// It reached this rank of a profession: `professionRank`, at its rank or above.
    ProfessionRank {
        /// The profession's name (`Ringcrafting`).
        profession: &'a str,
        /// The rank now.
        rank: i64,
    },
    /// It placed a block of this prefab: `blockplaced`, by its prefabs where it names some.
    BlockPlaced {
        /// The block's prefab.
        prefab: &'a str,
    },
    /// It summoned a mount: `mounttype`.
    Mounted,
    /// It claimed a cornerstone plot: `cornerstoneClaimed`.
    CornerstoneClaimed,
    /// It chose its starter class: `starterclass`.
    StarterClassChosen,
    /// One of its stats reached this total: `statTotal`, at its total or above (the hidden power
    /// rank step names the power rank, 25).
    StatTotal {
        /// The client's stat type.
        stat: i64,
        /// Its total now.
        total: i64,
    },
}

/// What [`Adventurer::complete`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    /// The adventure.
    pub id: String,
    /// Its claim.
    pub claim: String,
    /// Its category.
    pub category: i64,
    /// Whether it pays: within its category's daily cap.
    pub paid: bool,
    /// Whether today's count of its category took it: it has a claim (module docs).
    pub counted: bool,
    /// The category's count today after it.
    pub count: i64,
    /// The club it was taken for ([`Held::club`]); 0 for none.
    pub club: i64,
    /// Its experience (the activity's field 11, whole).
    pub experience: i64,
}

/// Whether `name` is `list`'s, ASCII case ignored.
fn listed(list: &[String], name: &str) -> bool {
    list.iter().any(|of| of.eq_ignore_ascii_case(name))
}

/// Whether a target of these `targets` and `tags` takes a thing of `prefab` and `own` tags: any
/// thing when both are empty.
fn takes(objective: &Objective, prefab: &str, own: &[String]) -> bool {
    let (targets, tags) = (&objective.targets, &objective.tags);
    (targets.is_empty() && tags.is_empty())
        || listed(targets, prefab)
        || own.iter().any(|tag| listed(tags, tag))
}

/// The progress `event` gives an objective of `progress` where the player stands in `zones` (the
/// biome names); `None` when it does not move it. A `professionRank` reaches the rank told; every
/// other type adds.
fn advanced(
    objective: &Objective,
    event: &Event<'_>,
    zones: &[&str],
    progress: i64,
) -> Option<i64> {
    let data = AdventuresData::builtin();
    let zoned = objective.zones.is_empty()
        || (objective.zones.iter())
            .any(|tag| zones.iter().any(|biome| data.zone_names(tag, biome)));
    if !zoned {
        return None;
    }
    let either = |list: &[String], name: &str| list.is_empty() || listed(list, name);
    let added = match (objective.kind_folded().as_str(), event) {
        ("npckilled", Event::Killed { prefab, tags }) => i64::from(takes(objective, prefab, tags)),
        // The quest names are the kinds left out (INFERRED: the assaults, swarms and Delve bosses
        // of the Cursed Vale's list); a dungeon's or a lair's chest names none.
        ("quest", Event::Quest) => 1,
        (
            "itemacquired" | "itemlooted",
            Event::Gained {
                prefab,
                count,
                tags,
            },
        ) if takes(objective, prefab, tags) => *count,
        ("itemfished", Event::Fished { prefab }) => i64::from(takes(objective, prefab, &[])),
        ("adventurecompleted", Event::Completed { id, category }) => {
            if objective.targets.is_empty() {
                let any = objective.categories.is_empty();
                i64::from(any || objective.categories.contains(category))
            } else {
                i64::from(listed(&objective.targets, id))
            }
        }
        ("interacted", Event::Interacted { prefab })
        | ("blockplaced", Event::BlockPlaced { prefab }) => {
            i64::from(takes(objective, prefab, &[]))
        }
        ("activeui", Event::ActiveUi { name }) => {
            let ui = objective.ui.as_deref().unwrap_or_default();
            i64::from(ui.eq_ignore_ascii_case(name))
        }
        ("requestworld", Event::Entered { kind, zone }) => {
            let world = objective.world.as_deref().unwrap_or_default();
            let least = objective.zone.unwrap_or(-1);
            i64::from(world.eq_ignore_ascii_case(kind) && (least < 0 || *zone >= least))
        }
        (
            "craftingcomplete",
            Event::Crafted {
                recipe,
                station,
                count,
            },
        ) if either(&objective.recipes, recipe) && either(&objective.targets, station) => *count,
        ("itemconsumed", Event::Consumed { prefab, tags }) => {
            i64::from(takes(objective, prefab, tags))
        }
        ("equipped", Event::Equipped { slot }) => i64::from(objective.slots.contains(slot)),
        ("equipped", Event::Chose { kind }) => i64::from(objective.collections.contains(kind)),
        ("professionrank", Event::ProfessionRank { profession, rank }) => {
            return (either(&objective.targets, profession) && *rank > progress).then_some(*rank);
        }
        ("stattotal", Event::StatTotal { stat, total }) => {
            return (objective.stats.contains(stat) && *total > progress).then_some(*total);
        }
        ("mounttype", Event::Mounted)
        | ("cornerstoneclaimed", Event::CornerstoneClaimed)
        | ("starterclass", Event::StarterClassChosen) => 1,
        _ => 0,
    };
    (added > 0).then(|| progress.saturating_add(added))
}

impl Adventurer {
    /// A player's adventures with today's counts at `now`.
    #[must_use]
    pub fn new(now: i64) -> Self {
        let mut adventurer = Self::default();
        adventurer.roll_day(now);
        adventurer
    }

    /// Its day after `now`: once the day of its counts has ended, every count 0 on the day that
    /// ends next. Whether it started anew.
    pub fn roll_day(&mut self, now: i64) -> bool {
        self.today.resize(activity_category::COUNT, 0);
        if self.day_ends > now {
            return false;
        }
        let Some(ends) = crate::crafting::next_reset(1, now) else {
            return false;
        };
        self.day_ends = ends;
        self.today.iter_mut().for_each(|count| *count = 0);
        true
    }

    /// The held adventure of `id`.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Held> {
        self.held
            .iter()
            .find(|held| held.id.eq_ignore_ascii_case(id))
    }

    fn get_mut(&mut self, id: &str) -> Option<&mut Held> {
        (self.held.iter_mut()).find(|held| held.id.eq_ignore_ascii_case(id))
    }

    /// How many active adventures it holds of `category` (both club categories count together).
    fn active_in(&self, category: i64) -> i64 {
        let club = |c: i64| matches!(c, activity_category::CLUB | activity_category::CLUB_GUEST);
        let same = |c: i64| c == category || (club(c) && club(category));
        let count = self
            .held
            .iter()
            .filter(|h| !h.done && same(h.category))
            .count();
        i64::try_from(count).unwrap_or(i64::MAX)
    }

    /// Today's count of `category`.
    #[must_use]
    pub fn count(&self, category: i64) -> i64 {
        let at = usize::try_from(category).ok();
        at.and_then(|at| self.today.get(at)).copied().unwrap_or(0)
    }

    /// Whether `activity` may be taken at `now` (module docs); `offered` whether its giver offers it.
    ///
    /// # Errors
    ///
    /// The [`Refusal`].
    pub fn may_accept(
        &self,
        book: &Activities,
        activity: &Activity,
        offered: bool,
        now: i64,
    ) -> Result<(), Refusal> {
        if !offered {
            return Err(Refusal::NotOffered);
        }
        if self.get(&activity.id).is_some_and(|held| !held.done) {
            return Err(Refusal::Active);
        }
        let day_start = self.day_ends - DAY_MS;
        let done = self
            .completed
            .iter()
            .find(|(id, _)| id.eq_ignore_ascii_case(&activity.id));
        if done.is_some_and(|(_, at)| *at >= day_start && *at <= now) {
            return Err(Refusal::DoneToday);
        }
        let category = activity.category;
        let limit_of = if category == activity_category::CLUB_GUEST {
            activity_category::CLUB
        } else {
            category
        };
        if let Some(limit) = book.active_limits.get(&limit_of)
            && self.active_in(category) >= *limit
        {
            return Err(match limit_of {
                activity_category::CLUB => Refusal::ClubLimit,
                activity_category::AGENCY => Refusal::AgencyLimit,
                activity_category::GEODIAN => Refusal::GeodianLimit,
                _ => Refusal::TooMany,
            });
        }
        let club = matches!(
            category,
            activity_category::CLUB | activity_category::CLUB_GUEST
        );
        let capped = book.daily_caps.get(&limit_of);
        if !club && capped.is_some_and(|cap| self.count(category) >= *cap) {
            return Err(Refusal::DailyCap);
        }
        Ok(())
    }

    /// Takes `activity` from the giver `source` at `now`, a `metric`'s counter `metric` then
    /// (module docs); the held state, and whether it was completed before (its completion goes,
    /// OBSERVED f8 op 3).
    ///
    /// # Errors
    ///
    /// The [`Refusal`]; nothing changed then.
    pub fn accept(
        &mut self,
        book: &Activities,
        activity: &Activity,
        (source, offered): (i64, bool),
        now: i64,
        metric: i64,
    ) -> Result<(Held, bool), Refusal> {
        self.roll_day(now);
        self.may_accept(book, activity, offered, now)?;
        let ends =
            (activity.duration > 0.0).then(|| now + (f64::from(activity.duration) * 1000.0) as i64);
        let held = Held {
            id: activity.id.clone(),
            category: activity.category,
            source,
            started: now,
            ends,
            baseline: if activity.objective.metric.is_some() {
                metric
            } else {
                0
            },
            ..Held::default()
        };
        self.held
            .retain(|old| !old.id.eq_ignore_ascii_case(&activity.id));
        self.held.push(held.clone());
        let before = self
            .completed
            .keys()
            .find(|id| id.eq_ignore_ascii_case(&activity.id))
            .cloned();
        if let Some(before) = &before {
            self.completed.remove(before);
        }
        Ok((held, before.is_some()))
    }

    /// `TrackObjective (id)` (FACT, the server branch of `FUN_140726ba0`): the tracked one is
    /// `id` when it holds it active, else none. Whether it changed.
    pub fn track(&mut self, id: &str) -> bool {
        let tracked = match self.get(id) {
            Some(held) if !held.done => held.id.clone(),
            _ => String::new(),
        };
        let changed = tracked != self.tracked;
        self.tracked = tracked;
        changed
    }

    /// `RemoveObjective (id)`: it gives up the active adventure `id`, untracked with it.
    pub fn abandon(&mut self, id: &str) -> Option<Held> {
        let at = self
            .held
            .iter()
            .position(|held| held.id.eq_ignore_ascii_case(id) && !held.done)?;
        let held = self.held.remove(at);
        if self.tracked.eq_ignore_ascii_case(id) {
            self.tracked.clear();
        }
        Some(held)
    }

    /// The active adventures `event` moves where the player stands in the biomes `zones`: their
    /// ids, with their progress now.
    pub fn progress(
        &mut self,
        book: &Activities,
        event: &Event<'_>,
        zones: &[&str],
    ) -> Vec<(String, i64)> {
        let mut moved = Vec::new();
        for held in self.held.iter_mut().filter(|held| !held.done) {
            let Some(activity) = book.get(&held.id) else {
                continue;
            };
            let objective = &activity.objective;
            if objective.kind_folded() == "objectivesetany" {
                let mut any = false;
                for (name, part) in &objective.any {
                    let got = held.parts.entry(name.clone()).or_default();
                    if let Some(now) = advanced(part, event, zones, *got) {
                        *got = now;
                        any = true;
                    }
                }
                let best = (objective.any.iter())
                    .map(|(name, part)| {
                        let got = held.parts.get(name).copied().unwrap_or(0);
                        got * 100 / part.count.max(1)
                    })
                    .max();
                if any {
                    held.progress = best.unwrap_or(0).min(100) * objective.count / 100;
                    moved.push((held.id.clone(), held.progress));
                }
                continue;
            }
            if let Some(now) = advanced(objective, event, zones, held.progress) {
                held.progress = now.min(objective.count);
                moved.push((held.id.clone(), held.progress));
            }
        }
        moved
    }

    /// The active adventures whose goal is met, a `metric`'s by its counter `metric(id)` now.
    #[must_use]
    pub fn due(&self, book: &Activities, metric: impl Fn(i64) -> i64) -> Vec<String> {
        let met = |held: &Held| {
            let Some(activity) = book.get(&held.id) else {
                return false;
            };
            let objective = &activity.objective;
            match (objective.kind_folded().as_str(), objective.metric) {
                ("metric", Some(counter)) => metric(counter) - held.baseline >= objective.count,
                ("objectivesetany", _) => objective
                    .any
                    .iter()
                    .any(|(name, part)| held.parts.get(name).copied().unwrap_or(0) >= part.count),
                _ => held.progress >= objective.count,
            }
        };
        let due = self.held.iter().filter(|held| !held.done && met(held));
        due.map(|held| held.id.clone()).collect()
    }

    /// Completes the active adventure `id` at `now`: done, its completion kept, today's count of
    /// its category one more when it has a claim, untracked; whether it pays, within its category's
    /// cap (module docs).
    pub fn complete(&mut self, book: &Activities, id: &str, now: i64) -> Option<Completion> {
        self.roll_day(now);
        let activity = book.get(id)?;
        let held = self.get_mut(id).filter(|held| !held.done)?;
        held.done = true;
        let (category, club) = (held.category, held.club);
        let id = held.id.clone();
        let limit_of = if category == activity_category::CLUB_GUEST {
            activity_category::CLUB
        } else {
            category
        };
        let cap = book.daily_caps.get(&limit_of).copied();
        let before = self.count(category);
        let counted = !activity.claim.is_empty();
        if let Some(count) = usize::try_from(category)
            .ok()
            .and_then(|at| self.today.get_mut(at))
            .filter(|_| counted)
        {
            *count += 1;
        }
        self.completed.insert(id.clone(), now);
        if self.tracked.eq_ignore_ascii_case(&id) {
            self.tracked.clear();
        }
        Some(Completion {
            id,
            claim: activity.claim.clone(),
            category,
            paid: cap.is_none_or(|cap| before < cap),
            counted,
            count: self.count(category),
            club,
            experience: activity.experience.max(0.0) as i64,
        })
    }

    /// The active adventures whose time ended by `now`, taken away (INFERRED, module docs).
    pub fn expire(&mut self, now: i64) -> Vec<Held> {
        let (gone, kept) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|held: &Held| !held.done && held.ends.is_some_and(|end| end <= now));
        self.held = kept;
        for held in &gone {
            if self.tracked.eq_ignore_ascii_case(&held.id) {
                self.tracked.clear();
            }
        }
        gone
    }

    /// The completed ones taken out of those held: at an entry they are told by their completion
    /// alone.
    pub fn forget_done(&mut self) {
        self.held.retain(|held| !held.done);
    }
}

/// The adventure an adventure item of `source` offers, drawn from the item's id `item`
/// ([`libretrv_content::tables::AdventureSource::drawn`]): the same in its bag's body and at its
/// use (ours: an offer that stays with the item; every crystal of 103-457 has one in its pool).
#[must_use]
pub fn item_offer(source: &libretrv_content::tables::AdventureSource, item: i64) -> Option<&str> {
    source.drawn(crate::worldgen::mix(item.cast_unsigned()))
}

impl crate::Registry {
    /// The adventure `session`'s player's item `item` gives at its use, an adventure crystal's
    /// ([`libretrv_content::tables::ItemDef::adventure`]): its offer, drawn from the item's id;
    /// `None` for no such item in its bags or one that gives none.
    #[must_use]
    pub fn adventure_item(&self, session: crate::SessionId, item: i64) -> Option<String> {
        let def = self.kept_item_def(session, item)?;
        Some(item_offer(def.adventure.as_ref()?, item)?.to_owned())
    }

    /// Takes `session`'s player's adventure item `item` after its adventure was accepted: one of
    /// its stack, a quick slot naming its emptied slot cleared, told as a consumable's use.
    ///
    /// # Errors
    ///
    /// [`crate::InventoryError`] for no such item or a player in no world; nothing changes then.
    pub fn use_adventure_item(
        &mut self,
        session: crate::SessionId,
        item: i64,
    ) -> Result<Vec<crate::Outgoing>, crate::InventoryError> {
        use crate::{InventoryError, InventoryRefusal, Outgoing, WorldEvent};
        self.adventure_item(session, item)
            .ok_or(InventoryRefusal::NoItem)?;
        let player = self.player(session).ok_or(InventoryError::NotInWorld)?;
        let used = crate::EntityId(u64::try_from(item).unwrap_or_default());
        let (bag, at, slot) = (player.inventory.usable(used)).ok_or(InventoryRefusal::NoItem)?;
        let path = slot.item.prefab.clone();
        let mut tried = player.inventory.clone();
        let update = tried.take(bag, at, 1)?;
        let (entity, account) = (player.entity, player.account);
        let instance = (self.located_mut(session)).map_err(|_| InventoryError::NotInWorld)?;
        let others = instance.sessions().filter(|&to| to != session).collect();
        let player = instance
            .player_mut(session)
            .ok_or(InventoryError::NotInWorld)?;
        player.inventory = tried;
        let quick = self.quick_slots_of(session, &update);
        self.note_inventory(account, &update, quick);
        let consumed = WorldEvent::ConsumableUsed {
            player: entity,
            container: bag.index(),
            item: used,
            path,
            update: update.clone(),
        };
        let mut events = crate::moves::inventory_events(session, entity, update, others);
        match events.first_mut() {
            Some(first) => first.event = consumed,
            None => events.push(Outgoing::new(session, consumed)),
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use libretrv_content::tables::Objective;

    const NOON: i64 = 1_792_000_800_000; // a day at 12:00 UTC: 11:00 is an hour before.

    fn activity(id: &str, category: i64, kind: &str, count: i64, tags: &[&str]) -> Activity {
        Activity {
            id: id.into(),
            category,
            claim: format!("{id}_claim"),
            duration: 64_800.0,
            objective: Objective {
                kind: kind.into(),
                count,
                tags: tags.iter().map(|t| (*t).to_owned()).collect(),
                ..Objective::default()
            },
            ..Activity::default()
        }
    }

    fn book() -> Activities {
        let mut book = Activities::default();
        for a in [
            activity("gabbro", 6, "npckilled", 3, &["cavecritter"]),
            activity("thlan", 6, "itemacquired", 5, &["geode_organic"]),
            activity("agent", 5, "quest", 1, &[]),
            activity("club", 2, "quest", 1, &[]),
        ] {
            book.by_id.insert(a.id.clone(), a);
        }
        book.active_limits = BTreeMap::from([(2, 5), (5, 3), (6, 1), (7, 0)]);
        book.daily_caps = BTreeMap::from([(2, 1), (5, 20), (6, 1)]);
        book
    }

    /// The Geodian Guild holds one at a time and pays one a day: a second is refused while the
    /// first runs, kills of the tag finish the first, it pays, and the next day's accept is taken
    /// again with its old completion gone.
    #[test]
    fn a_geodian_adventure_runs_from_accept_to_its_daily_cap_and_the_next_day() {
        let book = book();
        let mut me = Adventurer::new(NOON);
        let take = |me: &mut Adventurer, id: &str, now| {
            me.accept(&book, book.get(id).unwrap(), (44, true), now, 0)
        };
        let (held, again) = take(&mut me, "gabbro", NOON).unwrap();
        assert_eq!((held.ends, again), (Some(NOON + 64_800_000), false));
        assert_eq!(take(&mut me, "thlan", NOON), Err(Refusal::GeodianLimit));
        assert_eq!(take(&mut me, "gabbro", NOON), Err(Refusal::Active));
        assert!(me.track("gabbro"));

        let critter = ["cavecritter".to_owned()];
        let other = ["robot".to_owned()];
        let kill = |prefab, tags| Event::Killed { prefab, tags };
        assert!(me.progress(&book, &kill("npc/bat", &other), &[]).is_empty());
        for _ in 0..3 {
            me.progress(&book, &kill("npc/critter", &critter), &[]);
        }
        assert_eq!(me.due(&book, |_| 0), ["gabbro"]);
        let done = me.complete(&book, "gabbro", NOON + 10).unwrap();
        assert!(done.paid);
        assert_eq!((done.count, me.tracked.as_str()), (1, ""));
        // The cap of 1 reached: the Guild refuses for the day, the done one too.
        assert_eq!(take(&mut me, "thlan", NOON + 20), Err(Refusal::DailyCap));
        assert_eq!(take(&mut me, "gabbro", NOON + 20), Err(Refusal::DoneToday));

        // The next game day: counts back to 0, the old completion goes with the new accept.
        let tomorrow = NOON + DAY_MS;
        let (_, again) = take(&mut me, "gabbro", tomorrow).unwrap();
        assert!(again);
        assert_eq!(me.count(6), 0);
    }

    /// A club adventure past the club's cap is still taken and pays nothing; an adventure past
    /// its time ends unpaid; a giver that does not offer it is refused.
    #[test]
    fn a_club_adventure_past_the_cap_pays_nothing_and_time_ends_an_adventure() {
        let book = book();
        let mut me = Adventurer::new(NOON);
        let club = book.get("club").unwrap();
        me.accept(&book, club, (1, true), NOON, 0).unwrap();
        me.progress(&book, &Event::Quest, &["highlands"]);
        assert!(me.complete(&book, "club", NOON + 1).unwrap().paid);
        let tomorrow_same_day = NOON + 2;
        me.completed.clear();
        me.accept(&book, club, (1, true), tomorrow_same_day, 0)
            .unwrap();
        assert!(!me.complete(&book, "club", NOON + 3).unwrap().paid);

        let agent = book.get("agent").unwrap();
        assert_eq!(
            me.accept(&book, agent, (1, false), NOON, 0),
            Err(Refusal::NotOffered)
        );
        me.accept(&book, agent, (1, true), NOON, 0).unwrap();
        assert!(me.expire(NOON + 64_799_999).is_empty());
        assert_eq!(me.expire(NOON + 64_800_000).len(), 1);
        assert!(me.get("agent").is_none());
        assert!(AdventuresData::builtin().zone_names("Jurassic Jungle", "dino"));
        assert_eq!(AdventuresData::builtin().boosted(75, 33.0), 99);
    }
}

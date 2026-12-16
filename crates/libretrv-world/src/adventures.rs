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
//!
//! While a yearly event runs its gates, the personal objectives its daily givers' visibility asks
//! for, count among the completions ([`Adventurer::set_gates`]), and a game day's first entry holds
//! that weekday's 24-hour adventure from its crystal, used on grant ([`Adventurer::crystal_due`],
//! [`Adventurer::hold_granted`]; data/adventures.yaml `events`, `login_crystal`).

use std::collections::{BTreeMap, BTreeSet};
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
    /// What no trvd system raises, so that the objectives asking for it never progress in play.
    pub blocked: Blocked,
    /// The auto-use items of the claims and the recipes, by prefab, with the pick trvd rolls for
    /// each.
    pub bonus: BTreeMap<String, Bonus>,
    /// The yearly events' daily givers and gates, by data/events.yaml key.
    pub events: BTreeMap<String, EventAdventures>,
    /// The day's 24-hour adventure and its crystal's claim, by weekday, Monday first.
    pub login_crystal: Vec<LoginCrystal>,
    /// The class experience an adventure pays at its completion.
    pub experience: ExperienceRule,
    /// NPCs made givers of another prefab's adventures, by their prefab.
    #[serde(default)]
    pub giver_as: BTreeMap<String, GiverAs>,
    /// How the Geode caves' events name what the objectives ask for.
    pub caves: CaveNames,
    /// The line a refused `RequestAdventure` shows its player, by refusal ([`Refusal`]'s name);
    /// `other` for the rest.
    pub refusals: BTreeMap<String, RefusalLine>,
}

/// `refusals`: one refusal's line.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefusalLine {
    /// The line: a `$` key of the client's language files, else the text itself.
    pub line: String,
    /// Its source.
    pub src: String,
}

/// `caves`: the names the Geode caves' events move objectives by (libretrvd's `adventures`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaveNames {
    /// The prefab folder and stem of a critter, its species appended.
    pub critters: String,
    /// Its source mark.
    pub src: String,
}

impl CaveNames {
    /// The critter prefab of `species` (`CaveEvent::CritterDied`'s).
    #[must_use]
    pub fn critter(&self, species: &str) -> String {
        format!("{}{species}", self.critters)
    }
}

/// A row of `experience.per_unit`: a fixed class experience per point of field 11.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerUnit {
    /// The experience one point pays.
    pub xp: f64,
    /// The categories it pays in.
    #[serde(default)]
    pub categories: Vec<i64>,
    /// The threads whose steps it pays.
    #[serde(default)]
    pub threads: Vec<String>,
    /// Its source mark.
    pub src: String,
}

/// A row of `giver_as`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GiverAs {
    /// The giver prefab whose adventures it gives.
    pub giver: String,
    /// Its source mark.
    pub src: String,
}

/// `experience`: an adventure's class experience, `clears` × its field 11 lair clears, in
/// `categories`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExperienceRule {
    /// The lair clears one point of field 11 pays.
    pub clears: f64,
    /// The categories it pays in.
    pub categories: Vec<i64>,
    /// The fixed rows, taken before the clears.
    #[serde(default)]
    pub per_unit: Vec<PerUnit>,
}

/// A row of `events`: a yearly event's daily givers and the gates their visibility asks for.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventAdventures {
    /// The personal objectives every player's completions hold while it runs.
    #[serde(default)]
    pub gates: Vec<String>,
    /// Its givers.
    pub givers: Vec<EventGiver>,
}

/// A giver of [`EventAdventures`].
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventGiver {
    /// Its NPC prefab, `prefabs/` and `.binfab` left out.
    pub prefab: String,
    /// Its cell in the hub, its height the hub's ground there.
    pub at: [i32; 3],
    /// Its source mark.
    pub src: String,
}

/// `blocked`: each thing an objective may ask for that no trvd system raises, with why.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blocked {
    /// Objective types, ASCII case folded.
    pub types: BTreeMap<String, String>,
    /// Counters, by their `PlayerMetric` names.
    pub metrics: BTreeMap<String, String>,
    /// `requestWorld` worlds, `<world>` for any place of it or `<world> <place>`.
    pub worlds: BTreeMap<String, String>,
}

/// A row of `login_crystal`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginCrystal {
    /// Its weekday.
    pub day: String,
    /// The 24-hour adventure held.
    pub adventure: String,
    /// The claim paid beside it, its crystal.
    pub claim: String,
    /// Its source mark.
    pub src: String,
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
    /// How many of it; one when unset.
    #[serde(default)]
    pub count: Option<u32>,
    /// The piñata the pick also births at the player, as theirs ([`crate::Registry::give_pinata`]).
    #[serde(default)]
    pub spawns: Option<String>,
    /// The world types (`crate::converters::world_type`) where the pick gives nothing, as its
    /// effects' `WorldType` never.
    #[serde(default)]
    pub never_in: Vec<i64>,
    /// Its source mark.
    pub src: String,
}

impl Bonus {
    /// How many of [`Bonus::gives`] the pick gives.
    #[must_use]
    pub fn count(&self) -> u32 {
        self.count.unwrap_or(1)
    }

    /// Whether the pick gives in a world of type `world`.
    #[must_use]
    pub fn gives_in(&self, world: i64) -> bool {
        !self.never_in.contains(&world)
    }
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

    /// The lair clears `activity`'s completion pays as class experience (`experience`); `None` in a
    /// category it does not pay in, or for no field 11.
    #[must_use]
    pub fn clears_of(&self, activity: &Activity) -> Option<f64> {
        let rule = &self.experience;
        let paid = rule.categories.contains(&activity.category) && activity.experience > 0.0;
        paid.then(|| rule.clears * f64::from(activity.experience))
    }

    /// The fixed class experience `activity`'s completion pays (`experience.per_unit`), a step of
    /// `thread` or none; `None` when no row takes it, or for no field 11.
    #[must_use]
    pub fn fixed_of(&self, activity: &Activity, thread: Option<&str>) -> Option<f64> {
        let takes = |row: &&PerUnit| {
            row.categories.contains(&activity.category)
                || thread.is_some_and(|thread| listed(&row.threads, thread))
        };
        let row = self.experience.per_unit.iter().find(takes)?;
        (activity.experience > 0.0).then(|| row.xp * f64::from(activity.experience))
    }

    /// The giver prefab whose 0x336 the NPC `prefab` gives adventures by (`giver_as`): another's
    /// where a row names one (ASCII case ignored), else its own.
    #[must_use]
    pub fn giver_of<'a>(&'a self, prefab: &'a str) -> &'a str {
        let mut rows = self.giver_as.iter();
        let row = rows.find(|(of, _)| of.eq_ignore_ascii_case(prefab));
        row.map_or(prefab, |(_, row)| row.giver.as_str())
    }

    /// The Adventurine `count` pays with AdventurineGainBoost `boost`.
    #[must_use]
    pub fn boosted(&self, count: u32, boost: f32) -> u32 {
        let factor = (self.boost_base as f32 + boost).max(0.0) / 100.0;
        (count as f32 * factor).floor() as u32
    }

    /// Whether `item` is an auto-use item of the claims or the recipes ([`AdventuresData::bonus`]),
    /// and its pick when the roll `roll` takes it and it gives something (any number; the pick
    /// holds when it is 0 modulo the odds).
    #[must_use]
    pub fn bonus_of(&self, item: &str, roll: u64) -> Option<Option<&Bonus>> {
        let bonus = self.picks(item)?;
        let picked = bonus
            .one_in
            .is_some_and(|odds| odds > 0 && roll.is_multiple_of(odds));
        Some(Some(bonus).filter(|bonus| picked && bonus.gives.is_some()))
    }

    /// The row of the auto-use item `item` (ASCII case ignored) that rolls a pick.
    #[must_use]
    pub fn picks(&self, item: &str) -> Option<&Bonus> {
        let mut rows = self.bonus.iter();
        rows.find(|(of, _)| of.eq_ignore_ascii_case(item))
            .map(|(_, bonus)| bonus)
    }

    /// The gates of the yearly events `on` (data/events.yaml keys).
    #[must_use]
    pub fn gates_of(&self, on: &[String]) -> BTreeSet<String> {
        let rows = on.iter().filter_map(|key| self.events.get(key));
        rows.flat_map(|row| row.gates.iter().cloned()).collect()
    }

    /// The key of the yearly event whose daily giver `prefab` is (ASCII case ignored).
    #[must_use]
    pub fn event_of_giver(&self, prefab: &str) -> Option<&str> {
        let prefab = prefab.trim_start_matches("prefabs/");
        let gives = |row: &EventAdventures| {
            (row.givers.iter()).any(|giver| giver.prefab.eq_ignore_ascii_case(prefab))
        };
        let mut rows = self.events.iter();
        rows.find(|(_, row)| gives(row))
            .map(|(key, _)| key.as_str())
    }

    /// The login crystal of the game day that starts at `start` (Unix ms), by its weekday.
    #[must_use]
    pub fn login_crystal_of(&self, start: i64) -> Option<&LoginCrystal> {
        // 1970-01-01 was a Thursday, the fourth day from Monday.
        let weekday = (start.div_euclid(DAY_MS) + 3).rem_euclid(7);
        self.login_crystal.get(usize::try_from(weekday).ok()?)
    }

    /// The line the refusal named `name` shows its player (`refusals`; `other` for one not
    /// listed, "" for neither).
    #[must_use]
    pub fn refusal_line(&self, name: &str) -> &str {
        let row = self
            .refusals
            .get(name)
            .or_else(|| self.refusals.get("other"));
        row.map_or("", |row| row.line.as_str())
    }

    /// Whether the requirement's zone tag `tag` names the biome `biome`
    /// ([`crate::worlds::Biome::name`]), or `delve`, a delve's world (data/adventures.yaml
    /// `zone_aliases`).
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
    /// A set's `metric` parts' counters at the hold, by name (ours: each its own; a record
    /// written before them falls back to [`Held::baseline`]).
    pub bases: BTreeMap<String, i64>,
    /// Whether it was completed (base f2 = 1, OBSERVED); kept until the next entry.
    pub done: bool,
    /// The club whose world a club adventure was taken in, which its completion raises
    /// (`crate::clubs` module `xp`); 0 for none (ours, kept with the record).
    pub club: i64,
    /// Its base f1 as the player's `SetHidden` last set it (FACT, the authority's branch of
    /// `FUN_1407268a0` writes the state's f1); `None` for its definition's ([`Adventurer::hidden`]).
    pub hidden: Option<bool>,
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
    pub threads: BTreeSet<String>,
    /// The event gates trvd put among its completions ([`Adventurer::set_gates`]).
    pub gates: BTreeSet<String>,
    /// When the game day whose login crystal it was given ends, Unix ms
    /// ([`Adventurer::crystal_due`]).
    pub crystal_day: i64,
    /// The cyclic objectives it was held, each with the cycle it was held in (f13;
    /// [`Adventurer::hold_cycle`]).
    pub cycles: BTreeMap<String, i64>,
    /// The claims of completions neither paid nor yet waiting in the Claims window, by template
    /// key: the store refused both, and the record carries them until the window takes them
    /// (ours: a payment never holds a step).
    pub owed: Vec<String>,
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
    /// A quest (a dungeon's or a lair's chest, a delve boss's death) credited it: `quest`, by its
    /// name where the step names some, at the step's least zone level or above.
    Quest {
        /// The quest's name; `None` for one of a dungeon or a lair, which name none; a delve
        /// tier's `delve_boss_<boss>`.
        name: Option<&'a str>,
        /// The world's zone level; 0 for a world of none.
        zone: i64,
    },
    /// Items reached its bag: `itemacquired` takes loot, a claim, a purchase and a craft's
    /// results (OBSERVED, a claim's: module docs of libretrvd's `adventures`), `itemLooted` loot
    /// alone (ours).
    Gained {
        /// The item.
        prefab: &'a str,
        /// How many.
        count: i64,
        /// The item's tags.
        tags: &'a [String],
        /// Whether it was loot: a drop or a chest's.
        looted: bool,
    },
    /// It landed a catch.
    Fished {
        /// The catch.
        prefab: &'a str,
        /// Its tags (a pool fish's `pools_<liquid>_<rarity>`, which the fishing tutorial's step 14
        /// and Freshwater Fran's orders name; FACT the install).
        tags: &'a [String],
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
        /// The place within it, a `requestWorld`'s f2 (`shadowtower_lobby`); `None` for none.
        place: Option<&'a str>,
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
    /// It used up items of this prefab and these tags (a lootbox opened, a block placed, a bomb
    /// thrown, a key a box took): `itemconsumed`.
    Consumed {
        /// The item.
        prefab: &'a str,
        /// Its tags.
        tags: &'a [String],
        /// How many.
        count: i64,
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
    /// It summoned a mount: `mounttype`, `mount`.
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
    /// One of its classes reached this level: `classlevel`, at its level or above.
    ClassLevel {
        /// The level.
        level: i64,
    },
    /// Its mastery reached this level: `mastery`, at its level or above.
    Mastery {
        /// The level.
        level: i64,
    },
    /// It socketed a gem: `equipGem`.
    GemEquipped,
    /// An upgrade of this `KItemUpgradeType` at a forge, which spent these materials:
    /// `itemUpgrade` by its types, `upgradematerial` by its materials.
    Upgraded {
        /// The upgrade's type.
        kind: i64,
        /// The prefabs it spent.
        materials: &'a [String],
    },
    /// It set a subclass: `subclassequipped`.
    Subclass,
    /// One of its tomes filled: `tomelevel`.
    TomeCharged,
    /// It unlocked a collectable of this `KCollectionType` and key: `collectionUnlock`.
    CollectionUnlocked {
        /// The collection type.
        kind: i64,
        /// The collectable's key, its prefab's path.
        key: &'a str,
    },
    /// An effect whose objective trigger (0x392) names this key landed on it: `trigger`.
    Triggered {
        /// The key.
        key: &'a str,
    },
    /// It jumped: `jump`.
    Jumped,
    /// It walked this many blocks: `walk`.
    Walked {
        /// How many.
        blocks: i64,
    },
    /// It reached a level of an hourly challenge: `challengeCompleted`.
    ChallengeCompleted,
    /// Its client showed a `bomberroyale` step without the Bomber Royale how-to and said so,
    /// `SendTutorialBomberRoyaleShown`: `bomberroyale` (FACT: the authority's handler, shared slot
    /// 29 `FUN_140726560`, raises the type's objective event through `FUN_140725660`).
    BomberRoyaleShown,
    /// Its client showed the tutorial's story popup, `SendTutorialStoryPopupShown`: `tutorialstory`
    /// (FACT: shared slot 30 `FUN_140726650`, as slot 29).
    TutorialStoryShown,
    /// Its highest Paragon level is now this: `classprestigelevel`, at its level or above.
    Prestige {
        /// The level.
        level: i64,
    },
    /// The clubs it belongs to are now this many: `clubMembership`, at its count or above.
    Clubs {
        /// How many.
        count: i64,
    },
    /// Its e-mail opt-in, trvd's `world.email_opt_in` (ours: no account holds an address):
    /// `emailoptinstatus`, met while opted in.
    EmailOptIn {
        /// Whether it is opted in.
        opted: bool,
    },
    /// The Loot Collector took items of this prefab and these tags: `itemdeconstructed`.
    Deconstructed {
        /// The item.
        prefab: &'a str,
        /// How many.
        count: i64,
        /// Its tags.
        tags: &'a [String],
    },
    /// It locked or unlocked an item for the Loot Collector: `deconstructlocked`.
    DeconstructLocked,
    /// It switched its quick-slot mode (`SetMode`): `quickslotmode`.
    QuickSlotMode,
    /// An upgrade at a Geode station left the item holding these upgrade nodes: `upgradepath`,
    /// met by any node it names (ours: held, not only the one just taken).
    UpgradePath {
        /// The item's nodes now.
        nodes: &'a [String],
    },
}

/// An [`Event`] kept to be applied later: one raised while its player's record is in a change,
/// which the record's owner applies after the change (libretrvd's `quest_ledger`). Each variant
/// is its event's, owned.
#[allow(missing_docs)] // the fields are the event's, documented there
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Raised {
    Killed {
        prefab: String,
        tags: Vec<String>,
    },
    Quest {
        name: Option<String>,
        zone: i64,
    },
    Gained {
        prefab: String,
        count: i64,
        tags: Vec<String>,
        looted: bool,
    },
    Fished {
        prefab: String,
        tags: Vec<String>,
    },
    Completed {
        id: String,
        category: i64,
    },
    Interacted {
        prefab: String,
    },
    ActiveUi {
        name: String,
    },
    Entered {
        kind: String,
        zone: i64,
        place: Option<String>,
    },
    Crafted {
        recipe: String,
        station: String,
        count: i64,
    },
    Consumed {
        prefab: String,
        tags: Vec<String>,
        count: i64,
    },
    Equipped {
        slot: i64,
    },
    Chose {
        kind: i64,
    },
    ProfessionRank {
        profession: String,
        rank: i64,
    },
    BlockPlaced {
        prefab: String,
    },
    Mounted,
    CornerstoneClaimed,
    StarterClassChosen,
    StatTotal {
        stat: i64,
        total: i64,
    },
    ClassLevel {
        level: i64,
    },
    Mastery {
        level: i64,
    },
    GemEquipped,
    Upgraded {
        kind: i64,
        materials: Vec<String>,
    },
    Subclass,
    TomeCharged,
    CollectionUnlocked {
        kind: i64,
        key: String,
    },
    Triggered {
        key: String,
    },
    Jumped,
    Walked {
        blocks: i64,
    },
    ChallengeCompleted,
    BomberRoyaleShown,
    TutorialStoryShown,
    Prestige {
        level: i64,
    },
    Clubs {
        count: i64,
    },
    EmailOptIn {
        opted: bool,
    },
    Deconstructed {
        prefab: String,
        count: i64,
        tags: Vec<String>,
    },
    DeconstructLocked,
    QuickSlotMode,
    UpgradePath {
        nodes: Vec<String>,
    },
}

impl From<&Event<'_>> for Raised {
    fn from(event: &Event<'_>) -> Self {
        let text = |s: &str| s.to_owned();
        let list = |l: &[String]| l.to_vec();
        match *event {
            Event::Killed { prefab, tags } => Self::Killed {
                prefab: text(prefab),
                tags: list(tags),
            },
            Event::Quest { name, zone } => Self::Quest {
                name: name.map(text),
                zone,
            },
            Event::Gained {
                prefab,
                count,
                tags,
                looted,
            } => Self::Gained {
                prefab: text(prefab),
                count,
                tags: list(tags),
                looted,
            },
            Event::Fished { prefab, tags } => Self::Fished {
                prefab: text(prefab),
                tags: list(tags),
            },
            Event::Completed { id, category } => Self::Completed {
                id: text(id),
                category,
            },
            Event::Interacted { prefab } => Self::Interacted {
                prefab: text(prefab),
            },
            Event::ActiveUi { name } => Self::ActiveUi { name: text(name) },
            Event::Entered { kind, zone, place } => Self::Entered {
                kind: text(kind),
                zone,
                place: place.map(text),
            },
            Event::Crafted {
                recipe,
                station,
                count,
            } => Self::Crafted {
                recipe: text(recipe),
                station: text(station),
                count,
            },
            Event::Consumed {
                prefab,
                tags,
                count,
            } => Self::Consumed {
                prefab: text(prefab),
                tags: list(tags),
                count,
            },
            Event::Equipped { slot } => Self::Equipped { slot },
            Event::Chose { kind } => Self::Chose { kind },
            Event::ProfessionRank { profession, rank } => Self::ProfessionRank {
                profession: text(profession),
                rank,
            },
            Event::BlockPlaced { prefab } => Self::BlockPlaced {
                prefab: text(prefab),
            },
            Event::Mounted => Self::Mounted,
            Event::CornerstoneClaimed => Self::CornerstoneClaimed,
            Event::StarterClassChosen => Self::StarterClassChosen,
            Event::StatTotal { stat, total } => Self::StatTotal { stat, total },
            Event::ClassLevel { level } => Self::ClassLevel { level },
            Event::Mastery { level } => Self::Mastery { level },
            Event::GemEquipped => Self::GemEquipped,
            Event::Upgraded { kind, materials } => Self::Upgraded {
                kind,
                materials: list(materials),
            },
            Event::Subclass => Self::Subclass,
            Event::TomeCharged => Self::TomeCharged,
            Event::CollectionUnlocked { kind, key } => Self::CollectionUnlocked {
                kind,
                key: text(key),
            },
            Event::Triggered { key } => Self::Triggered { key: text(key) },
            Event::Jumped => Self::Jumped,
            Event::Walked { blocks } => Self::Walked { blocks },
            Event::ChallengeCompleted => Self::ChallengeCompleted,
            Event::BomberRoyaleShown => Self::BomberRoyaleShown,
            Event::TutorialStoryShown => Self::TutorialStoryShown,
            Event::Prestige { level } => Self::Prestige { level },
            Event::Clubs { count } => Self::Clubs { count },
            Event::EmailOptIn { opted } => Self::EmailOptIn { opted },
            Event::Deconstructed {
                prefab,
                count,
                tags,
            } => Self::Deconstructed {
                prefab: text(prefab),
                count,
                tags: list(tags),
            },
            Event::DeconstructLocked => Self::DeconstructLocked,
            Event::QuickSlotMode => Self::QuickSlotMode,
            Event::UpgradePath { nodes } => Self::UpgradePath { nodes: list(nodes) },
        }
    }
}

impl Raised {
    /// The event it keeps.
    #[must_use]
    pub fn event(&self) -> Event<'_> {
        match self {
            Self::Killed { prefab, tags } => Event::Killed { prefab, tags },
            Self::Quest { name, zone } => Event::Quest {
                name: name.as_deref(),
                zone: *zone,
            },
            Self::Gained {
                prefab,
                count,
                tags,
                looted,
            } => Event::Gained {
                prefab,
                count: *count,
                tags,
                looted: *looted,
            },
            Self::Fished { prefab, tags } => Event::Fished { prefab, tags },
            Self::Completed { id, category } => Event::Completed {
                id,
                category: *category,
            },
            Self::Interacted { prefab } => Event::Interacted { prefab },
            Self::ActiveUi { name } => Event::ActiveUi { name },
            Self::Entered { kind, zone, place } => Event::Entered {
                kind,
                zone: *zone,
                place: place.as_deref(),
            },
            Self::Crafted {
                recipe,
                station,
                count,
            } => Event::Crafted {
                recipe,
                station,
                count: *count,
            },
            Self::Consumed {
                prefab,
                tags,
                count,
            } => Event::Consumed {
                prefab,
                tags,
                count: *count,
            },
            Self::Equipped { slot } => Event::Equipped { slot: *slot },
            Self::Chose { kind } => Event::Chose { kind: *kind },
            Self::ProfessionRank { profession, rank } => Event::ProfessionRank {
                profession,
                rank: *rank,
            },
            Self::BlockPlaced { prefab } => Event::BlockPlaced { prefab },
            Self::Mounted => Event::Mounted,
            Self::CornerstoneClaimed => Event::CornerstoneClaimed,
            Self::StarterClassChosen => Event::StarterClassChosen,
            Self::StatTotal { stat, total } => Event::StatTotal {
                stat: *stat,
                total: *total,
            },
            Self::ClassLevel { level } => Event::ClassLevel { level: *level },
            Self::Mastery { level } => Event::Mastery { level: *level },
            Self::GemEquipped => Event::GemEquipped,
            Self::Upgraded { kind, materials } => Event::Upgraded {
                kind: *kind,
                materials,
            },
            Self::Subclass => Event::Subclass,
            Self::TomeCharged => Event::TomeCharged,
            Self::CollectionUnlocked { kind, key } => {
                Event::CollectionUnlocked { kind: *kind, key }
            }
            Self::Triggered { key } => Event::Triggered { key },
            Self::Jumped => Event::Jumped,
            Self::Walked { blocks } => Event::Walked { blocks: *blocks },
            Self::ChallengeCompleted => Event::ChallengeCompleted,
            Self::BomberRoyaleShown => Event::BomberRoyaleShown,
            Self::TutorialStoryShown => Event::TutorialStoryShown,
            Self::Prestige { level } => Event::Prestige { level: *level },
            Self::Clubs { count } => Event::Clubs { count: *count },
            Self::EmailOptIn { opted } => Event::EmailOptIn { opted: *opted },
            Self::Deconstructed {
                prefab,
                count,
                tags,
            } => Event::Deconstructed {
                prefab,
                count: *count,
                tags,
            },
            Self::DeconstructLocked => Event::DeconstructLocked,
            Self::QuickSlotMode => Event::QuickSlotMode,
            Self::UpgradePath { nodes } => Event::UpgradePath { nodes },
        }
    }
}

/// The target an `adventurecompleted` names for any objective of its categories (FACT, the
/// install: `expertise_gems_22`).
const ANY_OBJECTIVE: &str = "any_objective_id";

/// The objective ids an `adventurecompleted` names, [`ANY_OBJECTIVE`] left out.
fn named_ids(objective: &Objective) -> impl Iterator<Item = &String> {
    let targets = objective.targets.iter();
    targets.filter(|id| !id.eq_ignore_ascii_case(ANY_OBJECTIVE))
}

/// The types whose progress is a standing reached, not a count added.
pub(crate) const REACHED: [&str; 7] = [
    "professionrank",
    "stattotal",
    "classlevel",
    "mastery",
    "classprestigelevel",
    "clubmembership",
    "emailoptinstatus",
];

/// What a player stands at now toward an objective it is about to hold: a `metric`'s counter, a
/// reached type's level, rank or total (`REACHED`), the unlocks a `collectionUnlock` asks for
/// that it holds; 0 for the others (libretrvd's `golden_thread::Standing`).
pub type Standing<'s> = &'s dyn Fn(&Objective) -> i64;

/// The count `objective` asks for: its count, a count of 0 counting as 1 (ours: the install's
/// `adv_daily_delve_memento` part counts 0, FACT, and nothing is met before it is done).
#[must_use]
pub fn goal(objective: &Objective) -> i64 {
    objective.count.max(1)
}

/// Where an objective held now starts, by the one rule of every hold (an accept, a thread's step,
/// a cycle, a join; ours): a `metric` counts from its counter now (its baseline, OBSERVED its own
/// f2), a reached type or a `collectionUnlock` from the player's standing now, any other from 0.
/// Its `(progress, baseline)`.
fn start_of(objective: &Objective, standing: Standing<'_>) -> (i64, i64) {
    let kind = objective.kind_folded();
    match kind.as_str() {
        "metric" => (0, standing(objective)),
        _ if REACHED.contains(&kind.as_str()) || kind == "collectionunlock" => {
            (standing(objective).clamp(0, goal(objective)), 0)
        }
        _ => (0, 0),
    }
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

/// A set's progress toward its count: its best part's share of that part's goal (INFERRED).
fn set_progress(objective: &Objective, parts: &BTreeMap<String, i64>) -> i64 {
    let best = (objective.any.iter())
        .map(|(name, part)| parts.get(name).copied().unwrap_or(0) * 100 / goal(part))
        .max();
    best.unwrap_or(0).clamp(0, 100) * goal(objective) / 100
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
        // A step that names quests takes those alone (`quest_invasion_shadow`); a dungeon's or a
        // lair's chest names none.
        ("quest", Event::Quest { name, zone }) => {
            let named = (objective.targets.is_empty())
                || name.is_some_and(|name| listed(&objective.targets, name));
            let high = objective.least_zone.is_none_or(|least| *zone >= least);
            i64::from(named && high)
        }
        (
            "itemacquired",
            Event::Gained {
                prefab,
                count,
                tags,
                ..
            },
        )
        | (
            "itemlooted",
            Event::Gained {
                prefab,
                count,
                tags,
                looted: true,
            },
        ) if takes(objective, prefab, tags) => *count,
        ("itemfished", Event::Fished { prefab, tags }) => i64::from(takes(objective, prefab, tags)),
        ("adventurecompleted", Event::Completed { id, category }) => {
            if named_ids(objective).next().is_none() {
                let any = objective.categories.is_empty();
                i64::from(any || objective.categories.contains(category))
            } else {
                i64::from(named_ids(objective).any(|named| named.eq_ignore_ascii_case(id)))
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
        ("requestworld", Event::Entered { kind, zone, place }) => {
            let world = objective.world.as_deref().unwrap_or_default();
            let least = objective.zone.unwrap_or(-1);
            let placed = (objective.place.as_deref())
                .is_none_or(|want| place.is_some_and(|place| place.eq_ignore_ascii_case(want)));
            i64::from(world.eq_ignore_ascii_case(kind) && (least < 0 || *zone >= least) && placed)
        }
        (
            "craftingcomplete",
            Event::Crafted {
                recipe,
                station,
                count,
            },
        ) if either(&objective.recipes, recipe) && either(&objective.targets, station) => *count,
        (
            "itemconsumed",
            Event::Consumed {
                prefab,
                tags,
                count,
            },
        ) if takes(objective, prefab, tags) => *count,
        ("equipped", Event::Equipped { slot }) => i64::from(objective.slots.contains(slot)),
        ("equipped", Event::Chose { kind }) => i64::from(objective.collections.contains(kind)),
        ("professionrank", Event::ProfessionRank { profession, rank }) => {
            return (either(&objective.targets, profession) && *rank > progress).then_some(*rank);
        }
        ("stattotal", Event::StatTotal { stat, total }) => {
            return (objective.stats.contains(stat) && *total > progress).then_some(*total);
        }
        ("classlevel", Event::ClassLevel { level })
        | ("mastery", Event::Mastery { level })
        | ("classprestigelevel", Event::Prestige { level })
        | ("clubmembership", Event::Clubs { count: level }) => {
            return (*level > progress).then_some(*level);
        }
        ("emailoptinstatus", Event::EmailOptIn { opted }) => {
            return (*opted && progress < 1).then_some(1);
        }
        (
            "itemdeconstructed",
            Event::Deconstructed {
                prefab,
                count,
                tags,
            },
        ) if takes(objective, prefab, tags) => *count,
        // The exe's `craft`, which no install objective uses: as `craftingComplete` (ours).
        (
            "craft",
            Event::Crafted {
                recipe,
                station,
                count,
            },
        ) if either(&objective.recipes, recipe) && either(&objective.targets, station) => *count,
        ("itemupgrade", Event::Upgraded { kind, .. }) => {
            i64::from(objective.upgrades.is_empty() || objective.upgrades.contains(kind))
        }
        ("upgradematerial", Event::Upgraded { materials, .. }) => {
            i64::from(materials.iter().any(|spent| takes(objective, spent, &[])))
        }
        ("collectionunlock", Event::CollectionUnlocked { kind, key }) => {
            let typed = objective.collections.is_empty() || objective.collections.contains(kind);
            i64::from(typed && either(&objective.targets, key))
        }
        ("trigger", Event::Triggered { key }) => i64::from(listed(&objective.targets, key)),
        ("upgradepath", Event::UpgradePath { nodes }) => {
            i64::from(nodes.iter().any(|node| listed(&objective.targets, node)))
        }
        ("walk", Event::Walked { blocks }) => *blocks,
        ("mounttype" | "mount", Event::Mounted)
        | ("cornerstoneclaimed", Event::CornerstoneClaimed)
        | ("starterclass", Event::StarterClassChosen)
        | ("equipgem", Event::GemEquipped)
        | ("subclassequipped", Event::Subclass)
        | ("tomelevel", Event::TomeCharged)
        | ("jump", Event::Jumped)
        | ("challengecompleted", Event::ChallengeCompleted)
        | ("bomberroyale", Event::BomberRoyaleShown)
        | ("tutorialstory", Event::TutorialStoryShown)
        | ("deconstructlocked", Event::DeconstructLocked)
        | ("quickslotmode", Event::QuickSlotMode) => 1,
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

    /// Takes `activity` from the giver `source` at `now`, the player at `standing` then (module
    /// docs); the held state, and whether it was completed before (its completion goes, OBSERVED
    /// f8 op 3).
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
        standing: Standing<'_>,
    ) -> Result<(Held, bool), Refusal> {
        self.roll_day(now);
        self.may_accept(book, activity, offered, now)?;
        Ok(self.hold(activity, (source, true), now, standing))
    }

    /// Holds `activity` at `now` in place of one held of its id, its completion gone: from the
    /// giver `source` (0 for none), ending after its definition's seconds when `timed` (an
    /// adventure's; a thread's step never ends), started as [`start_of`] says of the player at
    /// `standing`, each part of a set alike. The one hold of every path (ours). Its state and
    /// whether it was completed.
    pub(crate) fn hold(
        &mut self,
        activity: &Activity,
        (source, timed): (i64, bool),
        now: i64,
        standing: Standing<'_>,
    ) -> (Held, bool) {
        let ends = (timed && activity.duration > 0.0)
            .then(|| now + (f64::from(activity.duration) * 1000.0) as i64);
        let objective = &activity.objective;
        let (progress, baseline) = start_of(objective, standing);
        let mut held = Held {
            id: activity.id.clone(),
            category: activity.category,
            source,
            started: now,
            ends,
            baseline,
            progress,
            ..Held::default()
        };
        for (name, part) in &objective.any {
            let (progress, base) = start_of(part, standing);
            if part.kind_folded() == "metric" {
                held.bases.insert(name.clone(), base);
            } else if progress > 0 {
                held.parts.insert(name.clone(), progress);
            }
        }
        if !objective.any.is_empty() {
            held.progress = set_progress(objective, &held.parts);
        }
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
        (held, before.is_some())
    }

    /// Whether the day's login crystal is due at `now`, which it marks given: the game day's first
    /// entry (OBSERVED, its claim with the 24-hour adventure, `crate::used_on_grant`). False when
    /// the day had one.
    pub fn crystal_due(&mut self, now: i64) -> bool {
        self.roll_day(now);
        if self.crystal_day == self.day_ends {
            return false;
        }
        self.crystal_day = self.day_ends;
        true
    }

    /// Holds `activity` from `now` from no giver, the player at `standing` then: an adventure
    /// crystal used on grant (`crate::used_on_grant`; OBSERVED the login crystal's, the adventure
    /// for its 24 hours, its completion gone). Its state and whether it was completed.
    pub fn hold_granted(
        &mut self,
        activity: &Activity,
        now: i64,
        standing: Standing<'_>,
    ) -> (Held, bool) {
        self.roll_day(now);
        self.hold(activity, (0, true), now, standing)
    }

    /// Its completions hold the event gates `wanted` from `now` (module docs): each it lacks put
    /// in, each put in before that is not wanted taken out, one it completed itself left alone.
    /// Those put in and those taken out.
    pub fn set_gates(&mut self, wanted: &BTreeSet<String>, now: i64) -> (Vec<String>, Vec<String>) {
        let gone: Vec<String> = self.gates.difference(wanted).cloned().collect();
        for gate in &gone {
            self.gates.remove(gate);
            self.completed.remove(gate);
        }
        let mut put = Vec::new();
        for gate in wanted {
            if !self
                .completed
                .keys()
                .any(|id| id.eq_ignore_ascii_case(gate))
            {
                self.completed.insert(gate.clone(), now);
                self.gates.insert(gate.clone());
                put.push(gate.clone());
            }
        }
        (put, gone)
    }

    /// `TrackObjective (id)` (FACT, the server branch of `FUN_140726ba0`: f9 the id of a state
    /// that is active, not completed and not hidden, else ""; OBSERVED the reject's ""): the
    /// tracked one is `id` when it holds it uncompleted and it is not `hidden`, else none. Whether
    /// it changed.
    pub fn track(&mut self, id: &str, hidden: bool) -> bool {
        let tracked = match self.get(id) {
            Some(held) if !held.done && !hidden => held.id.clone(),
            _ => String::new(),
        };
        let changed = tracked != self.tracked;
        self.tracked = tracked;
        changed
    }

    /// `SetHidden (id, hidden)`: its held state `id`, completed or not, is `hidden` (base f1;
    /// FACT `FUN_1407268a0`, which changes nothing else, the tracked one aside). Whether it holds
    /// `id`.
    pub fn set_hidden(&mut self, id: &str, hidden: bool) -> bool {
        let held = self.get_mut(id);
        held.map(|held| held.hidden = Some(hidden)).is_some()
    }

    /// `RemoveObjective (id, "PlayerRemoved")`, the YES of the Adventures window's Remove (FACT
    /// `FUN_1401ae3a0`): it gives up the active adventure `id`, untracked with it (ours: no capture
    /// holds one).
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
            if matches!(
                objective.kind_folded().as_str(),
                "objectivesetany" | "objectivesetall"
            ) {
                let mut any = false;
                for (name, part) in &objective.any {
                    let got = held.parts.entry(name.clone()).or_default();
                    if let Some(now) = advanced(part, event, zones, *got) {
                        *got = now;
                        any = true;
                    }
                }
                if any {
                    held.progress = set_progress(objective, &held.parts);
                    moved.push((held.id.clone(), held.progress));
                }
                continue;
            }
            if let Some(now) = advanced(objective, event, zones, held.progress) {
                held.progress = now.min(goal(objective));
                moved.push((held.id.clone(), held.progress));
            }
        }
        moved
    }

    /// The active adventures whose goal is met, a `metric`'s by its counter `metric(id)` now. A
    /// step that waits for objectives it completed before is met at once when it is a thread's
    /// step or of category Quests, which never repeat (ours: an `expertise_*` gate on
    /// `golden_thread_22_quest` held after it, and the Geodian thread's `neg01` on the same step
    /// for an account given the thread after it).
    #[must_use]
    pub fn due(&self, book: &Activities, metric: impl Fn(i64) -> i64) -> Vec<String> {
        let reached = |id: &String| {
            self.completed
                .keys()
                .any(|done| done.eq_ignore_ascii_case(id))
        };
        let met_one = |held: &Held, objective: &Objective, (progress, baseline): (i64, i64)| match (
            objective.kind_folded().as_str(),
            objective.metric,
        ) {
            ("metric", Some(counter)) => metric(counter) - baseline >= goal(objective),
            ("adventurecompleted", _)
                if (held.category == activity_category::QUESTS
                    || book.thread_of(&held.id).is_some())
                    && named_ids(objective).any(reached) =>
            {
                true
            }
            _ => progress >= goal(objective),
        };
        let met = |held: &Held| {
            let Some(activity) = book.get(&held.id) else {
                return false;
            };
            let objective = &activity.objective;
            let part = |(name, part): &(String, Objective)| {
                let progress = held.parts.get(name).copied().unwrap_or(0);
                let base = held.bases.get(name).copied().unwrap_or(held.baseline);
                met_one(held, part, (progress, base))
            };
            match objective.kind_folded().as_str() {
                "objectivesetany" => objective.any.iter().any(part),
                "objectivesetall" => !objective.any.is_empty() && objective.any.iter().all(part),
                _ => met_one(held, objective, (held.progress, held.baseline)),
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

    /// What of the stored record `value`, which does not read whole, still reads (ours): each
    /// field that reads alone, and of those held and completed each entry that does; the rest
    /// left at its default, for the threads' repair to fill (`crate::golden_thread`).
    #[must_use]
    pub fn salvage(value: &serde_json::Value) -> Self {
        use serde_json::{Map, Value};
        let Some(fields) = value.as_object() else {
            return Self::default();
        };
        let mut kept = Map::new();
        for (key, field) in fields {
            let alone = Value::Object(Map::from_iter([(key.clone(), field.clone())]));
            if Self::deserialize(&alone).is_ok() {
                kept.insert(key.clone(), field.clone());
                continue;
            }
            let entries = match (key.as_str(), field) {
                ("held", Value::Array(items)) => {
                    let reads = |item: &&Value| Held::deserialize(*item).is_ok();
                    Value::Array(items.iter().filter(reads).cloned().collect())
                }
                ("completed", Value::Object(done)) => {
                    let reads = |(_, at): &(&String, &Value)| at.as_i64().is_some();
                    let done = done.iter().filter(reads);
                    Value::Object(done.map(|(id, at)| (id.clone(), at.clone())).collect())
                }
                _ => continue,
            };
            kept.insert(key.clone(), entries);
        }
        Self::deserialize(&Value::Object(kept)).unwrap_or_default()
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

    /// Every accept refusal shows a line of its own (data/adventures.yaml `refusals`).
    #[test]
    fn every_refusal_shows_its_line() {
        use Refusal::{
            Active, AgencyLimit, ClubLimit, DailyCap, DoneToday, GeodianLimit, NotOffered, TooMany,
            Unknown,
        };
        let all = [
            Unknown,
            NotOffered,
            DoneToday,
            ClubLimit,
            AgencyLimit,
            GeodianLimit,
            Active,
            TooMany,
            DailyCap,
        ];
        for refusal in all {
            // A new refusal fails this match until it is listed above.
            match refusal {
                Unknown | NotOffered | DoneToday | ClubLimit | AgencyLimit | GeodianLimit
                | Active | TooMany | DailyCap => {}
            }
            let named = format!("{refusal:?}");
            assert!(
                AdventuresData::builtin().refusals.contains_key(&named),
                "{named}"
            );
        }
    }

    /// The Geodian Guild holds one at a time and pays one a day: a second is refused while the
    /// first runs, kills of the tag finish the first, it pays, and the next day's accept is taken
    /// again with its old completion gone.
    #[test]
    fn a_geodian_adventure_runs_from_accept_to_its_daily_cap_and_the_next_day() {
        let book = book();
        let mut me = Adventurer::new(NOON);
        let take = |me: &mut Adventurer, id: &str, now| {
            me.accept(&book, book.get(id).unwrap(), (44, true), now, &|_| 0)
        };
        let (held, again) = take(&mut me, "gabbro", NOON).unwrap();
        assert_eq!((held.ends, again), (Some(NOON + 64_800_000), false));
        assert_eq!(take(&mut me, "thlan", NOON), Err(Refusal::GeodianLimit));
        assert_eq!(take(&mut me, "gabbro", NOON), Err(Refusal::Active));
        assert!(me.track("gabbro", false));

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
        me.accept(&book, club, (1, true), NOON, &|_| 0).unwrap();
        me.progress(
            &book,
            &Event::Quest {
                name: None,
                zone: 0,
            },
            &["highlands"],
        );
        assert!(me.complete(&book, "club", NOON + 1).unwrap().paid);
        let tomorrow_same_day = NOON + 2;
        me.completed.clear();
        me.accept(&book, club, (1, true), tomorrow_same_day, &|_| 0)
            .unwrap();
        assert!(!me.complete(&book, "club", NOON + 3).unwrap().paid);

        let agent = book.get("agent").unwrap();
        assert_eq!(
            me.accept(&book, agent, (1, false), NOON, &|_| 0),
            Err(Refusal::NotOffered)
        );
        me.accept(&book, agent, (1, true), NOON, &|_| 0).unwrap();
        assert!(me.expire(NOON + 64_799_999).is_empty());
        assert_eq!(me.expire(NOON + 64_800_000).len(), 1);
        assert!(me.get("agent").is_none());
        assert!(AdventuresData::builtin().zone_names("Jurassic Jungle", "dino"));
        assert_eq!(AdventuresData::builtin().boosted(75, 33.0), 99);
    }

    /// A game day's first entry holds its weekday's 24-hour adventure (a Wednesday's, the gem
    /// upgrades), its old completion gone and its counter's baseline taken; a second entry that day
    /// holds nothing, the next day's does. An event's gates join the completions while it runs and
    /// go after it, one completed apart staying.
    #[test]
    fn the_login_crystal_holds_once_a_day_and_event_gates_come_and_go() {
        let data = AdventuresData::builtin();
        let days: Vec<&str> = (data.login_crystal.iter())
            .map(|row| row.day.as_str())
            .collect();
        let week = [
            "monday",
            "tuesday",
            "wednesday",
            "thursday",
            "friday",
            "saturday",
            "sunday",
        ];
        assert_eq!(days, week);
        let mut me = Adventurer::new(NOON);
        let row = data.login_crystal_of(me.day_ends - DAY_MS).unwrap();
        assert_eq!(row.adventure, "adv_auto_24hour_gemupgrades_01");
        let mut crystal = activity(&row.adventure, 8, "metric", 1, &[]);
        (crystal.duration, crystal.objective.metric) = (86_400.0, Some(30));
        me.completed.insert(crystal.id.clone(), NOON - DAY_MS);
        assert!(me.crystal_due(NOON));
        let (held, was_done) = me.hold_granted(&crystal, NOON, &|_| 7);
        assert_eq!(
            (held.ends, held.baseline, was_done),
            (Some(NOON + DAY_MS), 7, true)
        );
        assert!(!me.crystal_due(NOON + 1));
        assert!(me.crystal_due(NOON + DAY_MS));
        assert_eq!(
            data.login_crystal_of(me.day_ends - DAY_MS).unwrap().day,
            "thursday"
        );

        let on = |keys: &[&str]| {
            data.gates_of(&keys.iter().map(|&key| key.to_owned()).collect::<Vec<_>>())
        };
        me.completed.insert("event_feb2026_08".into(), 1);
        let (put, gone) = me.set_gates(&on(&["february"]), NOON);
        assert_eq!(
            (put, gone),
            (vec!["event_feb2026_12".to_owned()], Vec::new())
        );
        let (put, gone) = me.set_gates(&on(&[]), NOON);
        assert_eq!(
            (put, gone),
            (Vec::new(), vec!["event_feb2026_12".to_owned()])
        );
        assert!(me.completed.contains_key("event_feb2026_08"));
        let cat = "prefabs/npc/hub/october2025_cat_daily_book";
        assert_eq!(data.event_of_giver(cat), Some("october"));
    }

    /// The exe's own types, which no install objective uses, move by their events alone: the
    /// popups, the Loot Collector's lock and a quick-slot switch one each, its take by its count,
    /// a reached type to its standing; loot moves `itemLooted` and `itemacquired`, a claim's items
    /// `itemacquired` alone.
    #[test]
    fn the_exes_own_types_move_by_their_events_alone() {
        let mut book = Activities::default();
        for a in [
            activity("story", 1, "tutorialstory", 1, &[]),
            activity("royale", 1, "bomberroyale", 1, &[]),
            activity("lock", 1, "deconstructlocked", 1, &[]),
            activity("mode", 1, "quickslotmode", 2, &[]),
            activity("salvage", 1, "itemdeconstructed", 5, &["gear"]),
            activity("prestige", 1, "classprestigelevel", 3, &[]),
            activity("clubs", 1, "clubMembership", 2, &[]),
            activity("email", 1, "emailoptinstatus", 1, &[]),
            activity("looted", 1, "itemLooted", 9, &[]),
            activity("acquired", 1, "itemacquired", 9, &[]),
        ] {
            book.by_id.insert(a.id.clone(), a);
        }
        let mut me = Adventurer::new(NOON);
        for activity in book.by_id.values() {
            me.hold(activity, (0, true), NOON, &|_| 0);
        }
        let mut moved = |event: Event<'_>| {
            let moved = me.progress(&book, &event, &[]).into_iter();
            let mut moved: Vec<String> = moved.map(|(id, n)| format!("{id} {n}")).collect();
            moved.sort();
            moved
        };
        assert_eq!(moved(Event::TutorialStoryShown), ["story 1"]);
        assert_eq!(moved(Event::BomberRoyaleShown), ["royale 1"]);
        assert_eq!(moved(Event::DeconstructLocked), ["lock 1"]);
        assert_eq!(moved(Event::QuickSlotMode), ["mode 1"]);
        let gear = ["gear".to_owned()];
        let taken = Event::Deconstructed {
            prefab: "item/sword",
            count: 3,
            tags: &gear,
        };
        assert_eq!(moved(taken), ["salvage 3"]);
        assert_eq!(moved(Event::Prestige { level: 2 }), ["prestige 2"]);
        assert!(moved(Event::Prestige { level: 1 }).is_empty());
        assert_eq!(moved(Event::Clubs { count: 1 }), ["clubs 1"]);
        assert!(moved(Event::EmailOptIn { opted: false }).is_empty());
        assert_eq!(moved(Event::EmailOptIn { opted: true }), ["email 1"]);
        let gained = |looted| Event::Gained {
            prefab: "item/coin",
            count: 4,
            tags: &[],
            looted,
        };
        assert_eq!(moved(gained(false)), ["acquired 4"]);
        assert_eq!(moved(gained(true)), ["acquired 8", "looted 4"]);
    }
}

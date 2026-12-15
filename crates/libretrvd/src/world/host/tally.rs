//! Each player's counters: a [`Tally`] on its
//! member, read at the join, moved by the feeds of data/metrics.yaml and by an item's metric
//! increment ([`libretrv_world::WorldEvent::MetricAdded`]) as its events are routed
//! ([`WorldHost::count`]) and by the Geode caves' events ([`WorldHost::count_cave`]), and written
//! for every member of the world in one commit each
//! `flush_every_s` ([`WorldHost::flush_tallies`]), and at its leave. An act costs an array add.
//! The own 0x1F2 shows them at the entry; what changed goes in one delta a second at most
//! ([`WorldHost::tell_tallies`]). A game day, from 11:00 UTC, counts at the first entry of the
//! day and for every member in a world as it begins, written at once. The dragon
//! souls consumed are kept beside them, shown in the own 0x258, and stored as rows 1000 + the
//! dragon. The file also names what meets a badge tier of no counter ([`NoneRule`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use libretrv_content::tables::{PLAYER_METRICS, player_metric, upgrade_station};
use libretrv_entity::UpdateBuilder;
use libretrv_store::{AccountId, Actor, Store, StoreError};
use libretrv_world::dungeon_runs::ChestRole;
use libretrv_world::geode::CaveEvent;
use libretrv_world::tower::Difficulty;
use libretrv_world::{Act, Block, DelveKind, EditApplied, Outgoing, SessionId, WorldEvent};
use serde::Deserialize;
use tracing::warn;

use super::boards::{Boards, Move, Slot, Source};
use super::five_star::FiveStarPaid;
use super::{Delivery, WorldHost, wallet};
use crate::protocol;
use crate::world::net_event::ProgressionAsk;

const METRICS_YAML: &str = include_str!("../../../../../data/metrics.yaml");
pub(super) const SLOTS: usize = PLAYER_METRICS.len();
const WORDS: usize = SLOTS.div_ceil(64);
const FEEDS: usize = Feed::ALL.len();
const DAY_MS: i64 = 24 * 3_600_000;
/// The store's row of the last game day counted, its 11:00 UTC end in Unix ms.
pub(crate) const LOGIN_DAY_ROW: i64 = 2000;
/// The store's rows of the dragon souls: this plus the dragon.
pub(crate) const SOULS_ROW: i64 = 1000;
/// The dragons 0x258 keeps, 0 to 10 (FACT: the goals name 3 to 10).
pub(crate) const DRAGONS: usize = 11;
/// How often a player is told its changed counters at most (ours).
const TELL_EVERY: Duration = Duration::from_secs(1);

/// A hook of trvd's that moves counters, as data/metrics.yaml names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Feed {
    Kill,
    Death,
    BlockBroken,
    BlockPlaced,
    LockboxOpened,
    QuestChest,
    Deconstructed,
    Composted,
    Forged,
    Purchase,
    SecondsInWorld,
    PinataThrown,
    PinataLooted,
    Fished,
    ItemGained,
    GardenWatered,
    GardenHarvested,
    ParagonTotal,
    LoginDay,
    LoginStreak,
    LoginBest,
    TowerBoss,
    ChallengeLevel,
    MarketPurchase,
    MarketSale,
    MagicFind,
    GemUpgraded,
    AdventureCompleted,
    NodeUnlocked,
    NodeUpgraded,
    NodeReset,
    ClubExperience,
    InvaderKilled,
    PiecesSinceMagicFind,
    WorldBossKilled,
    GemStatsFull,
    GemsFull,
    ParagonClass,
    DelveCleared,
    DelveDepth,
    FiveStarCleared,
    FiveStarInTime,
    FiveStarWave,
    FiveStarBestWave,
    PvpPlayed,
    PvpWon,
    PvpKill,
    PvpDeath,
    PvpSeconds,
    PvpDamage,
    CaveMined,
    EggFound,
    ReliquaryFull,
    ModuleUpgraded,
}

impl Feed {
    /// Every feed, in declaration order: a new one is added here too.
    const ALL: [Self; 54] = [
        Self::Kill,
        Self::Death,
        Self::BlockBroken,
        Self::BlockPlaced,
        Self::LockboxOpened,
        Self::QuestChest,
        Self::Deconstructed,
        Self::Composted,
        Self::Forged,
        Self::Purchase,
        Self::SecondsInWorld,
        Self::PinataThrown,
        Self::PinataLooted,
        Self::Fished,
        Self::ItemGained,
        Self::GardenWatered,
        Self::GardenHarvested,
        Self::ParagonTotal,
        Self::LoginDay,
        Self::LoginStreak,
        Self::LoginBest,
        Self::TowerBoss,
        Self::ChallengeLevel,
        Self::MarketPurchase,
        Self::MarketSale,
        Self::MagicFind,
        Self::GemUpgraded,
        Self::AdventureCompleted,
        Self::NodeUnlocked,
        Self::NodeUpgraded,
        Self::NodeReset,
        Self::ClubExperience,
        Self::InvaderKilled,
        Self::PiecesSinceMagicFind,
        Self::WorldBossKilled,
        Self::GemStatsFull,
        Self::GemsFull,
        Self::ParagonClass,
        Self::DelveCleared,
        Self::DelveDepth,
        Self::FiveStarCleared,
        Self::FiveStarInTime,
        Self::FiveStarWave,
        Self::FiveStarBestWave,
        Self::PvpPlayed,
        Self::PvpWon,
        Self::PvpKill,
        Self::PvpDeath,
        Self::PvpSeconds,
        Self::PvpDamage,
        Self::CaveMined,
        Self::EggFound,
        Self::ReliquaryFull,
        Self::ModuleUpgraded,
    ];

    /// The feeds whose rows each name an item.
    const ITEMED: [Self; 3] = [Self::ItemGained, Self::CaveMined, Self::ModuleUpgraded];

    /// Its name in data/metrics.yaml, which the telemetry counts its acts by; `None` for the
    /// feeds that set a profile value ([`Tally::set`]) rather than count an act.
    fn act(self) -> Option<&'static str> {
        Some(match self {
            Self::Kill => "kill",
            Self::Death => "death",
            Self::BlockBroken => "block_broken",
            Self::BlockPlaced => "block_placed",
            Self::LockboxOpened => "lockbox_opened",
            Self::QuestChest => "quest_chest",
            Self::Deconstructed => "deconstructed",
            Self::Composted => "composted",
            Self::Forged => "forged",
            Self::Purchase => "purchase",
            Self::SecondsInWorld => "seconds_in_world",
            Self::PinataThrown => "pinata_thrown",
            Self::PinataLooted => "pinata_looted",
            Self::Fished => "fished",
            Self::ItemGained => "item_gained",
            Self::GardenWatered => "garden_watered",
            Self::GardenHarvested => "garden_harvested",
            Self::LoginDay => "login_day",
            Self::TowerBoss => "tower_boss",
            Self::ChallengeLevel => "challenge_level",
            Self::MarketPurchase => "market_purchase",
            Self::MarketSale => "market_sale",
            Self::MagicFind => "magic_find",
            Self::GemUpgraded => "gem_upgraded",
            Self::AdventureCompleted => "adventure_completed",
            Self::NodeUnlocked => "node_unlocked",
            Self::NodeUpgraded => "node_upgraded",
            Self::NodeReset => "node_reset",
            Self::ClubExperience => "club_experience",
            Self::InvaderKilled => "invader_killed",
            Self::WorldBossKilled => "world_boss_killed",
            Self::GemStatsFull => "gem_stats_full",
            Self::GemsFull => "gems_full",
            Self::DelveCleared => "delve_cleared",
            Self::FiveStarCleared => "five_star_cleared",
            Self::FiveStarInTime => "five_star_in_time",
            Self::FiveStarWave => "five_star_wave",
            Self::PvpPlayed => "pvp_played",
            Self::PvpWon => "pvp_won",
            Self::PvpKill => "pvp_kill",
            Self::PvpDeath => "pvp_death",
            Self::PvpSeconds => "pvp_seconds",
            Self::PvpDamage => "pvp_damage",
            Self::CaveMined => "cave_mined",
            Self::EggFound => "egg_found",
            Self::ReliquaryFull => "reliquary_full",
            Self::ModuleUpgraded => "module_upgraded",
            Self::ParagonTotal
            | Self::LoginStreak
            | Self::LoginBest
            | Self::PiecesSinceMagicFind
            | Self::ParagonClass
            | Self::DelveDepth
            | Self::FiveStarBestWave => return None,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MetricsFile {
    flush_every_s: u64,
    metrics: BTreeMap<String, MetricRow>,
    #[serde(default)]
    badges: BTreeMap<String, RuleRow>,
}

/// A row of data/metrics.yaml's `badges`: one of its fields.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleRow {
    owns: Option<String>,
    #[serde(default)]
    knows_badge_recipes: bool,
    consumes: Option<String>,
}

/// What meets a badge tier of no counter (status `none`), by its group in data/metrics.yaml.
#[derive(Debug)]
pub(super) enum NoneRule {
    /// Owning the collectable.
    Owns(String),
    /// Knowing every recipe the recipe items of data/tuning.yaml's gardening `badge_tag` teach.
    KnowsBadgeRecipes,
    /// Consuming the item.
    Consumes(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MetricRow {
    feed: Feed,
    /// A `quest_chest` row's chest roles.
    #[serde(default)]
    roles: Vec<ChestRole>,
    /// An `adventure_completed` row's activity categories.
    #[serde(default)]
    categories: Vec<i64>,
    /// An `item_gained`, `cave_mined` or `module_upgraded` row's item prefab.
    item: Option<String>,
    /// A `tower_boss` row's floor set and `KTowerDifficulty`.
    boss: Option<String>,
    difficulty: Option<i64>,
    /// A `tower_boss` row that takes only a flawless clear.
    #[serde(default)]
    flawless: bool,
    /// A `delve_cleared` or `delve_depth` row's delve kind; any without it.
    delve: Option<DelveKind>,
    /// A PvP row's matches: a team match's (true) or a free-for-all's (false); any without it.
    team: Option<bool>,
    #[serde(default, rename = "src")]
    _src: Option<String>,
}

/// A counter a feed moves, and what of the feed's acts it takes.
struct Counted {
    slot: usize,
    roles: Vec<ChestRole>,
    categories: Vec<i64>,
    item: Option<String>,
    boss: Option<String>,
    difficulty: Option<i64>,
    flawless: bool,
    delve: Option<DelveKind>,
    team: Option<bool>,
}

/// data/metrics.yaml read: how often a world writes, and the counters each feed moves.
struct MetricsData {
    flush_every: Duration,
    feeds: [Vec<Counted>; FEEDS],
    /// The badge rules, by lower-cased group.
    badges: BTreeMap<String, NoneRule>,
}

/// The built-in data/metrics.yaml; an unknown feed or metric, a metric named twice, or a filter
/// on a feed it does not fit, panics at the first count (the counters' tests read it).
fn metrics_data() -> &'static MetricsData {
    static DATA: LazyLock<MetricsData> =
        LazyLock::new(|| parse(METRICS_YAML).expect("data/metrics.yaml"));
    &DATA
}

fn parse(text: &str) -> Result<MetricsData, String> {
    let file: MetricsFile = serde_norway::from_str(text).map_err(|error| error.to_string())?;
    let mut feeds: [Vec<Counted>; FEEDS] = std::array::from_fn(|_| Vec::new());
    let mut named = BTreeSet::new();
    for (name, row) in file.metrics {
        let metric = player_metric(&name).ok_or_else(|| format!("no metric {name}"))?;
        if !named.insert(metric) {
            return Err(format!("the metric {name} is named twice"));
        }
        let boss = row.feed == Feed::TowerBoss;
        let delve = [Feed::DelveCleared, Feed::DelveDepth].contains(&row.feed);
        let pvp = PvpCount::ALL.iter().any(|count| count.feed() == row.feed);
        let fits = (row.roles.is_empty() || row.feed == Feed::QuestChest)
            && (row.categories.is_empty() == (row.feed != Feed::AdventureCompleted))
            && (row.item.is_some() == Feed::ITEMED.contains(&row.feed))
            && row.boss.is_some() == boss
            && row.difficulty.is_some() == boss
            && (!row.flawless || boss)
            && (row.delve.is_none() || delve)
            && (row.team.is_none() || pvp);
        if !fits {
            return Err(format!(
                "{name}: roles go with quest_chest, categories with adventure_completed, an item \
                 with item_gained, cave_mined and module_upgraded, a boss, difficulty and flawless \
                 with tower_boss, a delve with delve_cleared and delve_depth, a team with the pvp \
                 feeds"
            ));
        }
        let (roles, item, boss, difficulty) = (row.roles, row.item, row.boss, row.difficulty);
        let (categories, flawless, delve, team) =
            (row.categories, row.flawless, row.delve, row.team);
        let counted = usize::try_from(metric).map(|slot| Counted {
            slot,
            roles,
            categories,
            item,
            boss,
            difficulty,
            flawless,
            delve,
            team,
        });
        feeds[row.feed as usize].extend(counted);
    }
    if file.flush_every_s == 0 {
        return Err("flush_every_s is 0".into());
    }
    let flush_every = Duration::from_secs(file.flush_every_s);
    let mut badges = BTreeMap::new();
    for (group, row) in file.badges {
        let rules = [
            row.owns.map(NoneRule::Owns),
            row.knows_badge_recipes
                .then_some(NoneRule::KnowsBadgeRecipes),
            row.consumes.map(NoneRule::Consumes),
        ];
        let [rule] = <[_; 1]>::try_from(rules.into_iter().flatten().collect::<Vec<_>>())
            .map_err(|_| format!("the badge {group} names not one rule"))?;
        badges.insert(group.to_ascii_lowercase(), rule);
    }
    Ok(MetricsData {
        flush_every,
        feeds,
        badges,
    })
}

/// What a PvP match counts of a player ([`WorldHost::count_pvp`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PvpCount {
    /// A match it was still in at its end.
    Played,
    /// A match it won.
    Won,
    /// A kill.
    Kill,
    /// A death.
    Death,
    /// Seconds played.
    Seconds,
    /// Health taken from another player.
    Damage,
}

impl PvpCount {
    const ALL: [Self; 6] = [
        Self::Played,
        Self::Won,
        Self::Kill,
        Self::Death,
        Self::Seconds,
        Self::Damage,
    ];

    fn feed(self) -> Feed {
        match self {
            Self::Played => Feed::PvpPlayed,
            Self::Won => Feed::PvpWon,
            Self::Kill => Feed::PvpKill,
            Self::Death => Feed::PvpDeath,
            Self::Seconds => Feed::PvpSeconds,
            Self::Damage => Feed::PvpDamage,
        }
    }
}

/// What meets `group`'s tier of no counter, when data/metrics.yaml names it.
pub(super) fn none_rule(group: &str) -> Option<&'static NoneRule> {
    metrics_data().badges.get(&group.to_ascii_lowercase())
}

/// The counter of the kills of the Shadow Tower boss of quest prefab `boss` at `difficulty`: the
/// `tower_boss` row of the floor set the prefab's stem names (FACT, the floor sets are the boss
/// quests' stems), not a flawless one's.
pub(super) fn boss_slot(boss: &str, difficulty: i64) -> Option<usize> {
    let stem = boss.rsplit('/').next().unwrap_or(boss);
    let stem = stem.strip_suffix(".prefab").unwrap_or(stem);
    let rows = metrics_data().feeds[Feed::TowerBoss as usize].iter();
    let named = |c: &&Counted| {
        !c.flawless
            && c.boss
                .as_ref()
                .is_some_and(|b| b.eq_ignore_ascii_case(stem))
    };
    let mut rows = rows.filter(named);
    rows.find(|c| c.difficulty == Some(difficulty))
        .map(|c| c.slot)
}

/// Whether a feed moves counter `metric`.
pub(super) fn fed(metric: usize) -> bool {
    metrics_data()
        .feeds
        .iter()
        .flatten()
        .any(|c| c.slot == metric)
}

/// The counters `feed` sets, as the store numbers them.
fn slots(feed: Feed) -> impl Iterator<Item = usize> {
    metrics_data().feeds[feed as usize].iter().map(|c| c.slot)
}

/// One player's counters, by `KPlayerMetric`, and those changed since they were last written
/// and told.
#[derive(Debug, Clone)]
pub(crate) struct Tally {
    values: [i64; SLOTS],
    dirty: [u64; WORDS],
    unsent: [u64; WORDS],
    /// The last game day counted, its end; and whether it changed since it was written.
    day: (i64, bool),
    /// Its dragon souls consumed, by dragon, and the dragons changed since written and told.
    souls: [i64; DRAGONS],
    souls_dirty: u16,
    souls_unsent: u16,
    /// Since when its seconds in a world are not counted.
    seconds_from: Instant,
    /// Per counter, the least target of the badge tiers due next (`super::badges`), `i64::MAX`
    /// for none.
    pub(super) goals: [i64; SLOTS],
    /// Whether its badges are to be checked: a counter reached its goal, or it joined.
    pub(super) due: bool,
    /// Whether its contests are to be paid: it joined, or a period's grace passed; and the
    /// periods paid, once read (`super::contests`).
    pub(super) contests: bool,
    pub(super) contests_paid: Option<BTreeMap<i64, i64>>,
    /// The tracked boards, and its score of each in a slot (`super::boards`).
    boards: Arc<Boards>,
    scores: Vec<Slot>,
    /// Its active class's client number, whose effort its counters' gains score.
    pub(super) class: Option<i64>,
    /// Its Paragon levels by class's client number, as last counted.
    paragon: BTreeMap<i64, u32>,
}

impl Tally {
    /// The counters and scores the store keeps for `account`, its scores in `boards`' periods at
    /// `wall`, counting its seconds from `now`; `None` when they did not read, its play then
    /// counting nothing, so that no write lowers them.
    pub(crate) fn stored(
        store: &mut Store,
        account: AccountId,
        (now, wall): (Instant, i64),
        boards: &Arc<Boards>,
    ) -> Option<Self> {
        let scores = store.metrics().scores(account, wall);
        let rows = scores.and_then(|scores| Ok((store.metrics().load(account)?, scores)));
        let rows = rows.inspect_err(|error| warn!(%error, "a player's counters did not read"));
        let (rows, scores) = rows.ok()?;
        let (values, dirty, unsent) = ([0; SLOTS], [0; WORDS], [0; WORDS]);
        let (day, seconds_from) = ((0, false), now);
        let mut tally = Self {
            values,
            dirty,
            unsent,
            day,
            souls: [0; DRAGONS],
            souls_dirty: 0,
            souls_unsent: 0,
            seconds_from,
            goals: [i64::MAX; SLOTS],
            due: false,
            contests: false,
            contests_paid: None,
            boards: Arc::clone(boards),
            scores: boards.slots_at(wall, &scores),
            class: None,
            paragon: BTreeMap::new(),
        };
        for (metric, value) in rows {
            match usize::try_from(metric)
                .ok()
                .and_then(|m| tally.values.get_mut(m))
            {
                Some(held) => *held = value,
                None if metric == LOGIN_DAY_ROW => tally.day.0 = value,
                None => {
                    let dragon = metric.checked_sub(SOULS_ROW).map(usize::try_from);
                    let held = dragon
                        .and_then(Result::ok)
                        .and_then(|d| tally.souls.get_mut(d));
                    held.into_iter().for_each(|held| *held = value);
                }
            }
        }
        Some(tally)
    }

    pub(crate) fn values(&self) -> &[i64] {
        &self.values
    }

    /// Its dragon souls above 0, `(dragon, souls)`.
    pub(crate) fn souls(&self) -> Vec<(u64, i64)> {
        let souls = (0..).zip(self.souls);
        souls.filter(|(_, souls)| *souls > 0).collect()
    }

    /// Its souls of `dragon`.
    pub(super) fn souls_of(&self, dragon: i64) -> i64 {
        let held = usize::try_from(dragon).ok().and_then(|d| self.souls.get(d));
        held.copied().unwrap_or_default()
    }

    /// Sets its souls of `dragon` to `value`, its badges due, to be told unless `told`; nothing
    /// when it holds them already; false for a dragon 0x258 lacks.
    pub(super) fn put_souls(&mut self, dragon: i64, value: i64, told: bool) -> bool {
        let Some(d) = usize::try_from(dragon).ok().filter(|&d| d < DRAGONS) else {
            return false;
        };
        if self.souls[d] == value {
            return true;
        }
        self.souls[d] = value;
        self.souls_dirty |= 1 << d;
        self.souls_unsent = (self.souls_unsent & !(1 << d)) | (u16::from(!told) << d);
        self.due = true;
        true
    }

    /// Nothing waits to be told: the own entity's spawn shows every value.
    pub(crate) fn told(&mut self) {
        self.unsent = [0; WORDS];
        self.souls_unsent = 0;
    }

    fn put(&mut self, m: usize, value: i64) {
        self.values[m] = value;
        self.due |= value >= self.goals[m];
        self.dirty[m / 64] |= 1 << (m % 64);
        self.unsent[m / 64] |= 1 << (m % 64);
    }

    /// Adds `n` to counter `m`, and its rise to the scores it moves.
    fn add(&mut self, m: usize, n: i64) {
        if m < SLOTS {
            self.put(m, self.values[m].saturating_add(n));
            self.gain(m, n);
        }
    }

    /// Adds `n` to each counter `feed` moves whose filter `takes`.
    fn feed(&mut self, feed: Feed, n: i64, takes: impl Fn(&Counted) -> bool) {
        for counted in metrics_data().feeds[feed as usize]
            .iter()
            .filter(|c| takes(c))
        {
            let m = counted.slot;
            self.put(m, self.values[m].saturating_add(n));
            self.gain(m, n);
        }
    }

    /// Raises each counter `feed` moves whose filter `takes` to `value` when it is below it, a
    /// rise a gain of its scores: a best kept.
    fn raise(&mut self, feed: Feed, value: i64, takes: impl Fn(&Counted) -> bool) {
        for counted in metrics_data().feeds[feed as usize]
            .iter()
            .filter(|c| takes(c))
        {
            let m = counted.slot;
            if value > self.values[m] {
                self.gain(m, value - self.values[m]);
                self.put(m, value);
            }
        }
    }

    /// Its active class, by client number, whose effort its counters' gains score; the Paragon
    /// levels of the current class (`PrestigeLevels`) follow it.
    pub(super) fn set_class(&mut self, class: Option<i64>) {
        self.class = class;
        self.set_class_paragon();
    }

    /// Its active class's Paragon levels, as last counted, as its `paragon_class` counter.
    fn set_class_paragon(&mut self) {
        let levels = self.class.and_then(|class| self.paragon.get(&class));
        self.set(
            Feed::ParagonClass,
            i64::from(levels.copied().unwrap_or_default()),
            false,
        );
    }

    /// Sets each counter `feed` moves to `value`, a rise a gain of its scores when `scored`;
    /// whether one changed.
    fn set(&mut self, feed: Feed, value: i64, scored: bool) -> bool {
        let mut changed = false;
        for m in slots(feed) {
            if self.values[m] != value {
                if scored {
                    self.gain(m, value - self.values[m]);
                }
                self.put(m, value);
                changed = true;
            }
        }
        changed
    }

    /// Adds a rise of `n` of counter `m` to the scores it moves, a class's
    /// while it is active.
    fn gain(&mut self, m: usize, n: i64) {
        if n > 0 {
            let moves = self.boards.moves(m).iter();
            for Move { slot, weight, .. } in
                moves.filter(|m| m.class.is_none_or(|c| self.class == Some(c)))
            {
                self.scores[*slot].score(self.boards.def(*slot), n as f64 * weight);
            }
        }
    }

    /// Moves its scores of `source` by `value` ([`Slot::score`]).
    pub(super) fn score(&mut self, source: Source, value: f64) {
        for &slot in self.boards.fed(source) {
            self.scores[slot].score(self.boards.def(slot), value);
        }
    }

    pub(super) fn slot(&self, slot: usize) -> Option<&Slot> {
        self.scores.get(slot)
    }

    /// Its score slot `slot` at 0, unwritten, when it counts the period that ends at `ends`.
    pub(super) fn clear(&mut self, slot: usize, ends: i64) {
        if let Some(held) = self.scores.get_mut(slot).filter(|held| held.ends == ends) {
            (held.score, held.dirty) = (0.0, false);
        }
    }

    /// Starts again at 0 each score whose period ended by `wall`.
    pub(super) fn roll(&mut self, wall: i64) {
        for (at, slot) in self.scores.iter_mut().enumerate() {
            slot.roll(self.boards.def(at).reset, wall);
        }
    }

    /// The changed scores, risen at `wall`.
    fn changed_scores(&self, wall: i64) -> Vec<libretrv_store::Score> {
        let slots = self
            .scores
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.dirty);
        let rows = slots.map(|(at, slot)| slot.row(self.boards.def(at).board, wall));
        rows.collect()
    }

    /// Counts its whole seconds in a world up to `now`.
    fn count_seconds(&mut self, now: Instant) {
        let seconds = now.saturating_duration_since(self.seconds_from).as_secs();
        self.seconds_from += Duration::from_secs(seconds);
        if seconds > 0 {
            self.feed(
                Feed::SecondsInWorld,
                i64::try_from(seconds).unwrap_or(i64::MAX),
                |_| true,
            );
        }
    }

    /// Counts the game day that ends at `today` when it is not counted yet:
    /// the days, the streak, one more when the day before was counted, else 1, and the best
    /// streak. Returns whether it counted.
    fn count_day(&mut self, today: i64) -> bool {
        if self.day.0 == today {
            return false;
        }
        let next = self.day.0 == today - DAY_MS;
        self.day = (today, true);
        self.feed(Feed::LoginDay, 1, |_| true);
        let mut streak = 1;
        for m in slots(Feed::LoginStreak) {
            streak = if next {
                self.values[m].saturating_add(1)
            } else {
                1
            };
            self.put(m, streak);
        }
        for m in slots(Feed::LoginBest) {
            self.put(m, self.values[m].max(streak));
        }
        true
    }

    /// The changed counters, `(metric, value)`.
    fn changed(&self) -> Vec<(i64, i64)> {
        let changed = (1..SLOTS).filter(|&m| self.dirty[m / 64] & (1 << (m % 64)) != 0);
        let changed = changed.filter_map(|m| Some((i64::try_from(m).ok()?, self.values[m])));
        let day = self.day.1.then_some((LOGIN_DAY_ROW, self.day.0));
        let souls = (0..DRAGONS).filter(|d| self.souls_dirty & (1 << d) != 0);
        let souls = souls.map(|d| (SOULS_ROW + d as i64, self.souls[d]));
        changed.chain(day).chain(souls).collect()
    }

    /// The counters changed since they were told, `(metric, value)`, now told.
    fn take_unsent(&mut self) -> Vec<(usize, i64)> {
        let unsent = (1..SLOTS).filter(|&m| self.unsent[m / 64] & (1 << (m % 64)) != 0);
        let unsent = unsent.map(|m| (m, self.values[m])).collect();
        self.unsent = [0; WORDS];
        unsent
    }

    /// The dragon souls changed since they were told, `(dragon, souls)`, now told.
    fn take_unsent_souls(&mut self) -> Vec<(u64, i64)> {
        let unsent = (0..DRAGONS).filter(|d| self.souls_unsent & (1 << d) != 0);
        let unsent = unsent.map(|d| (d as u64, self.souls[d])).collect();
        self.souls_unsent = 0;
        unsent
    }
}

/// Writes the changed counters and scores of `tallies` in one commit, each tally's seconds
/// counted to `now`, the scores risen at `wall`; those that fail stay changed.
pub(super) fn write(
    store: &mut Store,
    mut tallies: Vec<(AccountId, &mut Tally)>,
    (now, wall): (Instant, i64),
) {
    tallies
        .iter_mut()
        .for_each(|(_, tally)| tally.count_seconds(now));
    let scored = |t: &Tally| t.scores.iter().any(|slot| slot.dirty);
    tallies.retain(|(_, t)| t.dirty != [0; WORDS] || t.day.1 || t.souls_dirty != 0 || scored(t));
    let rows: Vec<_> = tallies.iter().map(|(a, t)| (*a, t.changed())).collect();
    let scores: Vec<_> = (tallies.iter())
        .map(|(a, t)| (*a, t.changed_scores(wall)))
        .collect();
    if rows.is_empty() {
        return;
    }
    match store.metrics().upsert(&rows, &scores) {
        Ok(()) => tallies.iter_mut().for_each(|(_, t)| {
            (t.dirty, t.day.1, t.souls_dirty) = ([0; WORDS], false, 0);
            t.scores.iter_mut().for_each(|slot| slot.dirty = false);
        }),
        Err(error) => warn!(%error, "players' counters not written; they stay pending"),
    }
}

/// The name `metrics.show` gives the store's row `metric`: its `KPlayerMetric`'s, or its number.
pub(crate) fn row_name(metric: i64) -> String {
    let name = usize::try_from(metric)
        .ok()
        .and_then(|m| PLAYER_METRICS.get(m));
    match name {
        Some(name) if !name.is_empty() => (*name).to_owned(),
        _ if metric == LOGIN_DAY_ROW => "LastDayCounted".to_owned(),
        _ if (SOULS_ROW..SOULS_ROW + DRAGONS as i64).contains(&metric) => {
            format!("DragonSouls{}", metric - SOULS_ROW)
        }
        _ => metric.to_string(),
    }
}

impl WorldHost {
    /// Counts `event` to `to` when it is that player's own act.
    pub(super) fn count(&mut self, to: SessionId, event: &WorldEvent) {
        let (feed, player, n) = match event {
            WorldEvent::ExperienceGained { player, kills, .. } => (Feed::Kill, *player, *kills),
            WorldEvent::PlayerDied { victim, .. } => (Feed::Death, *victim, 1),
            WorldEvent::LockboxOpened { player, .. } => (Feed::LockboxOpened, *player, 1),
            WorldEvent::UpgradeFinished { player, .. } => (Feed::GemUpgraded, *player, 1),
            WorldEvent::MagicFindTriggered { player } => (Feed::MagicFind, *player, 1),
            WorldEvent::PowerRankChanged { player, power_rank } => {
                if self.members.get(&to).is_some_and(|m| m.entity == *player) {
                    self.follow_class(to);
                    let total = libretrv_world::adventures::Event::StatTotal {
                        stat: libretrv_world::stats::POWER_RANK as i64,
                        total: *power_rank,
                    };
                    self.adventure_event(to, &total);
                }
                return;
            }
            WorldEvent::Deconstructed { player, log, .. } => {
                if self.members.get(&to).is_some_and(|m| m.entity == *player) {
                    self.count_collected(to, log);
                }
                return;
            }
            WorldEvent::PlayerHurt {
                victim,
                attacker,
                amount,
                ..
            } => {
                self.pvp_hurt(to, (*victim, *attacker), *amount);
                return;
            }
            WorldEvent::MetricAdded {
                player,
                metric,
                amount,
            } => {
                let member = self.members.get_mut(&to).filter(|m| m.entity == *player);
                if let Some(tally) = member.and_then(|member| member.tally.as_mut()) {
                    tally.add(*metric, *amount);
                }
                return;
            }
            _ => return,
        };
        // A grant of experience shared or for a clear counts no kill.
        if n > 0 && self.members.get(&to).is_some_and(|m| m.entity == player) {
            self.feed(to, feed, n.into(), |_| true);
        }
    }

    /// Counts `n` of `count` for `session`'s player in a PvP match, a team match's when `team`
    /// (data/metrics.yaml's pvp rows).
    pub(super) fn count_pvp(&mut self, session: SessionId, count: PvpCount, n: i64, team: bool) {
        if n > 0 {
            self.feed(session, count.feed(), n, |c| {
                c.team.is_none_or(|t| t == team)
            });
        }
    }

    /// Counts `session`'s player's Loot Collector records `log` that were added: each item
    /// collected, at a compost bin composted, and what it gave.
    fn count_collected(
        &mut self,
        session: SessionId,
        log: &[libretrv_world::deconstruct::RecordChange],
    ) {
        let content = Arc::clone(self.registry.content());
        for record in log.iter().filter_map(|(_, record)| record.as_ref()) {
            let count = i64::from(record.count);
            let composted = record.kind == upgrade_station::COMPOST_DECONSTRUCTOR;
            // The Loot Collector's take moves `itemdeconstructed` (ours: the compost bin's not).
            if !composted {
                let prefab = &record.item.prefab;
                let tags = content
                    .items
                    .get(prefab)
                    .map_or(&[][..], |def| &def.tags[..]);
                let taken = libretrv_world::adventures::Event::Deconstructed {
                    prefab,
                    count,
                    tags,
                };
                self.adventure_event(session, &taken);
            }
            let feed = if composted {
                Feed::Composted
            } else {
                Feed::Deconstructed
            };
            self.feed(session, feed, count, |_| true);
            for gave in &record.yields {
                let n = gave.count.saturating_mul(count);
                self.feed(session, Feed::ItemGained, n, |c| {
                    c.item.as_ref() == Some(&gave.prefab)
                });
            }
        }
    }

    /// Counts the garden plants `session`'s player watered or harvested in `events`, as told to it.
    pub(super) fn count_plants(&mut self, session: SessionId, events: &[Outgoing]) {
        for out in events.iter().filter(|out| out.to == session) {
            let (feed, plants) = match &out.event {
                WorldEvent::PlantsWatered(plants) => (Feed::GardenWatered, plants),
                WorldEvent::PlantsHarvested(plants) => (Feed::GardenHarvested, plants),
                _ => continue,
            };
            self.feed(
                session,
                feed,
                i64::try_from(plants.len()).unwrap_or(0),
                |_| true,
            );
        }
    }

    /// Counts a quest chest of `role` that credited `session`'s player: its use, and a delve
    /// tier's end, which leaves no chest, on the counters too. Any other chest's quest was counted
    /// at its end ([`WorldHost::count_quest`]).
    pub(super) fn count_chest(&mut self, session: SessionId, role: ChestRole) {
        if role == ChestRole::DelveTier {
            self.feed(session, Feed::QuestChest, 1, |c| c.roles.contains(&role));
        }
        self.count_chest_role(session, role);
    }

    /// Counts a world quest that ended for `session`'s player by the role of the chest it left,
    /// `chest` (libretrv_world's `QuestCompleted`; OBSERVED, QuestsCompleted moves in the end's
    /// frame, na c6 fr1274); a vault is no quest's (data/metrics.yaml's QuestsCompleted).
    pub(super) fn count_quest(&mut self, session: SessionId, chest: Option<ChestRole>) {
        if let Some(role) = chest {
            self.feed(session, Feed::QuestChest, 1, |c| c.roles.contains(&role));
        }
    }

    /// Counts `session`'s player's Geode cave event `event` (data/metrics.yaml's Geode rows): an
    /// ore's item gathered from an ore cell, an egg found, a reliquary charged full, a module's
    /// upgrade.
    pub(super) fn count_cave(&mut self, session: SessionId, event: &CaveEvent) {
        let ore = format!("{}:", libretrv_world::block_kinds::RESOURCE_KIND);
        let (feed, item, n) = match event {
            CaveEvent::Gathered {
                item,
                count,
                source,
            } if source.starts_with(&ore) => (Feed::CaveMined, Some(item), i64::from(*count)),
            CaveEvent::EggFound { .. } => (Feed::EggFound, None, 1),
            CaveEvent::ReliquaryFull => (Feed::ReliquaryFull, None, 1),
            CaveEvent::ModuleUpgraded { module, .. } => (Feed::ModuleUpgraded, Some(module), 1),
            _ => return,
        };
        self.feed(session, feed, n, |c| {
            item.is_none_or(|item| {
                c.item
                    .as_ref()
                    .is_some_and(|of| of.eq_ignore_ascii_case(item))
            })
        });
    }

    /// Counts an upgrade of a piece of gear, not a gem, that `session`'s player made at a station.
    pub(super) fn count_forged(&mut self, session: SessionId) {
        self.feed(session, Feed::Forged, 1, |_| true);
    }

    /// Counts an adventure of `category` that `session`'s player completed.
    pub(super) fn count_adventure(&mut self, session: SessionId, category: i64) {
        self.feed(session, Feed::AdventureCompleted, 1, |c| {
            c.categories.contains(&category)
        });
    }

    /// Counts the experience `account`'s player earned its club, after the day's cap
    /// (`crate::clubs::serve_posts`).
    pub(crate) fn count_club_experience(&mut self, account: AccountId, gained: i64) {
        if let Some(session) = self.session_of_account(account) {
            self.feed(session, Feed::ClubExperience, gained, |_| true);
        }
    }

    /// Counts `session`'s player's progression request `ask` that went through.
    pub(super) fn count_progression(&mut self, session: SessionId, ask: &ProgressionAsk) {
        let feed = match ask {
            ProgressionAsk::Unlock(_) => Feed::NodeUnlocked,
            ProgressionAsk::Upgrade(_) => Feed::NodeUpgraded,
            ProgressionAsk::Refund | ProgressionAsk::Reset => Feed::NodeReset,
            ProgressionAsk::Touch | ProgressionAsk::Downgrade(_) => return,
        };
        self.feed(session, feed, 1, |_| true);
    }

    /// Counts a level of an hourly challenge `session`'s player reached.
    pub(super) fn count_challenge(&mut self, session: SessionId) {
        self.feed(session, Feed::ChallengeLevel, 1, |_| true);
        let done = libretrv_world::adventures::Event::ChallengeCompleted;
        self.adventure_event(session, &done);
    }

    pub(super) fn count_purchase(&mut self, session: SessionId) {
        self.feed(session, Feed::Purchase, 1, |_| true);
    }

    /// Counts a Marketplace buy of `session`'s player.
    pub(super) fn count_market_purchase(&mut self, session: SessionId) {
        self.feed(session, Feed::MarketPurchase, 1, |_| true);
    }

    /// Counts the claim of a sold listing of `session`'s player, its seller.
    pub(super) fn count_market_sale(&mut self, session: SessionId) {
        self.feed(session, Feed::MarketSale, 1, |_| true);
    }

    /// Sets `session`'s player's Paragon levels, `progress` of its classes (by client number)
    /// summed; a rise moves the boards' scores, the class's too, unless `seeded`, the join's, of
    /// levels gained before it.
    pub(super) fn count_paragon(
        &mut self,
        session: SessionId,
        progress: &BTreeMap<i64, libretrv_world::progress::Progress>,
        seeded: bool,
    ) {
        let total = progress.values().map(|p| i64::from(p.paragon)).sum();
        if let Some(tally) = self
            .members
            .get_mut(&session)
            .and_then(|m| m.tally.as_mut())
        {
            // A Paragon level is rare: any change checks the badges of Paragon across classes.
            tally.due |= tally.set(Feed::ParagonTotal, total, !seeded);
            for (&class, p) in progress {
                let before = tally.paragon.insert(class, p.paragon).unwrap_or_default();
                if !seeded {
                    let rise = p.paragon.saturating_sub(before);
                    tally.score(Source::Paragon(class), f64::from(rise));
                }
            }
            tally.set_class_paragon();
        }
        // Its `classprestigelevel` objectives read its highest class's Paragon level (ours).
        let level = progress.values().map(|p| i64::from(p.paragon)).max();
        let prestige = libretrv_world::adventures::Event::Prestige {
            level: level.unwrap_or(0),
        };
        self.adventure_event(session, &prestige);
    }

    /// Counts a Shadow Tower floor of floor set `set` cleared at `difficulty` by `session`'s
    /// player, one of the run, `flawless` when it did not die in the run.
    pub(super) fn count_boss(
        &mut self,
        session: SessionId,
        (set, difficulty): (&str, Difficulty),
        flawless: bool,
    ) {
        let difficulty = Some(difficulty as i64);
        self.feed(session, Feed::TowerBoss, 1, |c| {
            c.difficulty == difficulty
                && (flawless || !c.flawless)
                && c.boss.as_ref().is_some_and(|b| b.eq_ignore_ascii_case(set))
        });
    }

    /// Counts the acts libretrv-world noted since the last call ([`Act`]); a five-star run's
    /// completion and boss waves pay their claims too (`five_star`).
    pub(super) fn count_acts(&mut self, store: &mut Store) {
        for (session, act) in self.registry.take_acts() {
            match act {
                // Its objectives read it from the bag's report (`bag`).
                Act::Gained(prefab, n) => {
                    let n = n.into();
                    self.feed(session, Feed::ItemGained, n, |c| {
                        c.item.as_ref() == Some(&prefab)
                    });
                }
                Act::PinataThrown => self.feed(session, Feed::PinataThrown, 1, |_| true),
                Act::PinataLooted => self.feed(session, Feed::PinataLooted, 1, |_| true),
                Act::Fished(prefab) => {
                    let content = Arc::clone(self.registry.content());
                    let tags = content
                        .fishing
                        .fish(&prefab)
                        .map_or(&[][..], |fish| &fish.tags);
                    let caught = libretrv_world::adventures::Event::Fished {
                        prefab: &prefab,
                        tags,
                    };
                    self.adventure_event(session, &caught);
                    self.feed(session, Feed::Fished, 1, |_| true);
                }
                // Magic Find's dry run: each piece it tried adds one, a raise starts it over.
                Act::PiecesDealt {
                    pieces,
                    after_raise,
                } => {
                    let feed = Feed::PiecesSinceMagicFind;
                    match after_raise {
                        Some(after) => self.set_feed(session, feed, after.into()),
                        None => self.feed(session, feed, pieces.into(), |_| true),
                    }
                }
                Act::Killed { prefab, tags } => {
                    let invader = libretrv_world::invasions::INVADER_TAG;
                    if tags.iter().any(|tag| tag == invader) {
                        self.feed(session, Feed::InvaderKilled, 1, |_| true);
                    }
                    let boss = libretrv_world::spawner::WORLD_BOSS_TAG;
                    if tags.iter().any(|tag| tag == boss) {
                        self.feed(session, Feed::WorldBossKilled, 1, |_| true);
                    }
                    let killed = libretrv_world::adventures::Event::Killed {
                        prefab: &prefab,
                        tags: &tags,
                    };
                    self.adventure_event(session, &killed);
                    // Party credit: the killer's tether group within its reach (ours, `tether`).
                    for mate in self.tether_mates_near(session) {
                        self.adventure_event(mate, &killed);
                    }
                }
                Act::GemStatsFull { stats, whole } => {
                    self.feed(session, Feed::GemStatsFull, stats.into(), |_| true);
                    if whole {
                        self.feed(session, Feed::GemsFull, 1, |_| true);
                    }
                }
                Act::DelveCleared { kind, depth } => {
                    let takes = |c: &Counted| c.delve.is_none_or(|k| k == kind);
                    self.feed(session, Feed::DelveCleared, 1, takes);
                    self.raise_feed(session, Feed::DelveDepth, depth.into(), takes);
                }
                Act::FiveStarCleared { in_time } => {
                    self.feed(session, Feed::FiveStarCleared, 1, |_| true);
                    if in_time {
                        self.feed(session, Feed::FiveStarInTime, 1, |_| true);
                    }
                    self.pay_five_star(store, session, FiveStarPaid::Cleared);
                }
                Act::FiveStarWave { wave } => {
                    self.feed(session, Feed::FiveStarWave, 1, |_| true);
                    self.raise_feed(session, Feed::FiveStarBestWave, wave.into(), |_| true);
                    self.pay_five_star(store, session, FiveStarPaid::Wave(wave));
                }
            }
        }
    }

    /// Counts `session`'s block edit `edit` when it changed the cell: to air a block taken away,
    /// else one placed, which moves its `blockplaced` adventures too. Only a player's own edits
    /// come here (`break_block` and `break_blocks` always edit to air); an edit trvd makes is not
    /// routed through it.
    pub(super) fn count_edit(&mut self, session: SessionId, edit: Option<&EditApplied>) {
        let feed = match edit.and_then(|applied| applied.change.as_ref()) {
            Some(change) if change.block == Block::Air => Feed::BlockBroken,
            Some(change) => {
                let content = Arc::clone(self.registry.content());
                let entry = change.block.id().and_then(|id| content.blocks.get(id));
                let prefab = entry.map_or("", |entry| entry.key.path.as_str());
                let placed = libretrv_world::adventures::Event::BlockPlaced { prefab };
                self.adventure_event(session, &placed);
                Feed::BlockPlaced
            }
            None => return,
        };
        self.feed(session, feed, 1, |_| true);
    }

    /// Adds `n` to each counter of `session`'s player that `feed` moves and whose filter `takes`,
    /// and counts the act for the telemetry, across players ([`WorldHost::count_act`]).
    fn feed(&mut self, session: SessionId, feed: Feed, n: i64, takes: impl Fn(&Counted) -> bool) {
        let member = self.members.get_mut(&session);
        if let Some(tally) = member.and_then(|member| member.tally.as_mut()) {
            tally.feed(feed, n, takes);
        }
        if let Some(act) = feed.act() {
            self.count_act(session, act, n);
        }
    }

    /// Raises each counter of `session`'s player that `feed` moves and whose filter `takes` to
    /// `value`, a best ([`Tally::raise`]).
    fn raise_feed(
        &mut self,
        session: SessionId,
        feed: Feed,
        value: i64,
        takes: impl Fn(&Counted) -> bool,
    ) {
        let member = self.members.get_mut(&session);
        if let Some(tally) = member.and_then(|member| member.tally.as_mut()) {
            tally.raise(feed, value, takes);
        }
    }

    /// Sets each counter of `session`'s player that `feed` moves to `value`, no gain of a score.
    fn set_feed(&mut self, session: SessionId, feed: Feed, value: i64) {
        let member = self.members.get_mut(&session);
        if let Some(tally) = member.and_then(|member| member.tally.as_mut()) {
            tally.due |= tally.set(feed, value, false);
        }
    }

    /// The game day of the registry's wall clock at `now`: its end.
    fn game_day(&self, now: Instant) -> Option<i64> {
        let wall = self.registry.wall_ms(now);
        libretrv_world::crafting::next_reset(wallet::DAILY, wall)
    }

    /// Counts the game day at `now` for `session`'s player entering a world, written at once.
    pub(super) fn count_login_day(&mut self, store: &mut Store, session: SessionId, now: Instant) {
        let today = self.game_day(now);
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let account = member.account;
        let wall = self.registry.wall_ms(now);
        if let Some((tally, today)) = member.tally.as_mut().zip(today)
            && tally.count_day(today)
        {
            write(store, vec![(account, tally)], (now, wall));
            self.count_act(session, "login_day", 1);
        }
    }

    /// At 11:00 UTC, the new game day counted for every member whose day it is not yet, written
    /// at once.
    pub(super) fn new_login_days(&mut self, store: &mut Store, now: Instant) {
        let Some(today) = self.game_day(now) else {
            return;
        };
        let mut counted = Vec::new();
        for (session, member) in &mut self.members {
            if member
                .tally
                .as_mut()
                .is_some_and(|tally| tally.count_day(today))
            {
                counted.push(*session);
            }
        }
        if !counted.is_empty() {
            self.write_tallies_at(store, None, now);
        }
        for session in counted {
            self.count_act(session, "login_day", 1);
        }
    }

    /// Tells each member, a second apart at most, its counters changed since it was told: one
    /// own update of 0x1F2's indices.
    pub(super) fn tell_tallies(&mut self, now: Instant) {
        if self
            .tallies_told
            .is_some_and(|told| now < told + TELL_EVERY)
        {
            return;
        }
        self.tallies_told = Some(now);
        let mut told = Vec::new();
        for (session, member) in &mut self.members {
            let Some(tally) = member.tally.as_mut() else {
                continue;
            };
            let (metrics, souls) = (tally.take_unsent(), tally.take_unsent_souls());
            let metrics = (!metrics.is_empty()).then(|| protocol::metrics_delta(SLOTS, &metrics));
            let souls =
                (!souls.is_empty()).then(|| protocol::souls_delta(tally.souls().len(), &souls));
            let deltas = metrics.into_iter().chain(souls);
            let deltas = deltas.filter_map(|delta| {
                delta
                    .inspect_err(|error| warn!(%error, "a player's counters not told"))
                    .ok()
            });
            let mut update = UpdateBuilder::new();
            deltas.for_each(|delta| _ = update.push_delta(&delta));
            if update.wires().next().is_some() {
                told.push((
                    *session,
                    protocol::entity_update(member.entity.0, &[update.bytes()]),
                ));
            }
        }
        for (session, update) in told {
            self.deliver_frame(session, vec![update], Delivery::Reliable);
        }
    }

    /// The store thread's timer: every `flush_every_s` from its first call, the members' changed
    /// counters in one commit.
    pub(super) fn flush_tallies(&mut self, store: &mut Store, now: Instant) {
        let every = metrics_data().flush_every;
        if now >= *self.tallies_due.get_or_insert(now + every) {
            self.tallies_due = Some(now + every);
            self.write_tallies_at(store, None, now);
        }
    }

    /// Writes the changed counters of every member, or of `account`'s alone.
    pub(crate) fn write_tallies(&mut self, store: &mut Store, account: Option<AccountId>) {
        self.write_tallies_at(store, account, Instant::now());
    }

    /// [`WorldHost::write_tallies`], their seconds counted to `now`.
    fn write_tallies_at(&mut self, store: &mut Store, account: Option<AccountId>, now: Instant) {
        let members = self.members.values_mut();
        let members = members.filter(|m| account.is_none_or(|only| m.account == only));
        let tallies = members.filter_map(|m| Some((m.account, m.tally.as_mut()?)));
        write(store, tallies.collect(), (now, self.registry.wall_ms(now)));
    }

    /// An admin's `metrics.set` of `account`'s counter `metric` to `value`:
    /// its player's in a world, told within the second, else the store's, under one audit row.
    /// Returns its counters as stored.
    pub(crate) fn set_metric(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        (metric, value): (usize, i64),
    ) -> Result<Vec<(i64, i64)>, StoreError> {
        let row = i64::try_from(metric).unwrap_or_default();
        let session = self.session_of_account(account);
        let member = session.and_then(|session| self.members.get_mut(&session));
        match member.and_then(|member| member.tally.as_mut()) {
            Some(tally) if row >= SOULS_ROW => _ = tally.put_souls(row - SOULS_ROW, value, false),
            Some(tally) => tally.put(metric, value),
            None => store
                .metrics()
                .upsert(&[(account, vec![(row, value)])], &[])?,
        }
        self.write_tallies(store, Some(account));
        let note = format!("{} = {value}", row_name(row));
        super::progress::audit_progress(store, actor, "metrics.set", account, &note);
        store.metrics().load(account)
    }
}

//! The yearly event calendar, data/events.yaml: what is on at an instant ([`Calendar::today`]),
//! the yearly events with their schedule ids, Welcome features, live events and invasions, the
//! season, the month's Wild Mana and scavenger hunts, and the week's bonus.
//!
//! Every period starts at 11:00 UTC (OBSERVED: each window of S1's 0x2FA and of the 2026
//! captures). The official yearly events start on a Tuesday and last two weeks (OBSERVED for every
//! `<month><year>_event_reward` of 2021 to 2026); trvd repeats each year on the Tuesday its 2026
//! one started on, counted in its month (ours: the official Tuesdays move a little from year to
//! year). The week's bonus runs Monday to Monday (OBSERVED: Fast Invasions 2026-10-19, Double
//! Star Bar 2026-11-23, Bonus XP 2026-11-30), in a rotation of ours that holds the three observed
//! weeks; the Bonus Week runs a weekend, Friday to Monday (OBSERVED tf: 2026-12-04 to 12-07), on
//! the month's first Friday (ours). A merchant's visit (`visits`) runs every few days from a date,
//! its effects worn and its Welcome feature in slot 2 where the bonus weekend's is not; a
//! merchant's stock of the month (`monthly_stock`) is a schedule event a month (data/events.yaml
//! says what is observed). A store sale (`sales`) lowers its products' prices while it runs (ours: the
//! official sales are live-ops; their Welcome keys and images FACT), its Welcome feature in slot 2
//! where neither the bonus weekend's nor a visit's is. The seasons start
//! on the 1st of March, June, September and December (OBSERVED: `seasonal_fall_empty` and the
//! `ugc_adventure_box_<season>` events). Every player wears the day's effect (`weekdays`, the
//! 11:00 UTC day's) and the featured biome's (`featured_biome`, a week each in turn), with the
//! yearly calendar on or off (ours: they are the clock's, as the Daily Bonus's day is).
//!
//! What uses it: the schedule's lists ([`super::EventSchedule::with_calendar`]), the live events
//! of a world made ([`Calendar::live_at`]), the bonuses and invasions of the world hosts.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use super::sales::SaleRow;

const EVENTS_YAML: &str = include_str!("../../../../../data/events.yaml");

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
const WEEK: i64 = 7 * DAY;
/// When every period starts, 11:00 UTC (OBSERVED).
const ROLLOVER: i64 = 11 * HOUR;
/// The weekday of 1970-01-01, Monday 0: a Thursday.
const EPOCH_WEEKDAY: i64 = 3;
const TUESDAY: i64 = 1;
const FRIDAY: i64 = 4;
/// How many years after the load's the store's catalogue holds the calendar's sales for (ours: a
/// server runs that long between two restarts at most).
const SALE_YEARS: i64 = 4;

/// A bonus the calendar or the config turns on (data/events.yaml `bonuses`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Bonus {
    /// Invasions twice as often.
    FastInvasions,
    /// A Star Bar fill's cubits and flux twice, and 0x148 f4 2.0.
    DoubleStarBar,
    /// +100 % base experience.
    BonusXp,
    /// A broken ore's own item twice.
    DoubleOre,
    /// The bite range halved.
    FastFishing,
    /// +10 Jump.
    ExtraJump,
    /// Every day's Daily Bonus every day.
    BonusWeek,
    /// Each piñata roll twice.
    DoublePinata,
    /// No Marketplace listing fee.
    FreeListing,
    /// Twice the Chaos Factor's chests a dungeon gives (`crate::world::host`'s `chaos_factor`).
    ChaosFactor,
    /// The Chaos Forge's second-stat event on (`WorldHost::set_chaos_forge_event`).
    SecondStatReroll,
    /// Twice the Battle XP of a PvP match's winners (`WorldHost::pay_placing`).
    PvpXp,
    /// Paragon Levels grant loops (no loops in trvd yet).
    PrimeTime,
}

impl Bonus {
    /// The bonus of its data name (`double_star_bar`, ...).
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        serde_norway::from_str(name).ok()
    }
}

/// A Welcome feature: its id, name and description keys and its image.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Welcome {
    /// Its id; a yearly event's is `<key><year>_welcomescreen`.
    #[serde(default)]
    pub id: String,
    /// Its name's language key.
    pub name: String,
    /// Its description's language key.
    pub description: String,
    /// Its image.
    pub icon: String,
}

/// A day of the week, Monday 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weekday {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

/// A day of the year: the month's `day` (with `weekday`, the first such weekday on or after it),
/// or its `tuesday`th Tuesday (-1 the last).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DayRule {
    pub month: u8,
    #[serde(default)]
    pub day: Option<u8>,
    #[serde(default)]
    pub tuesday: Option<i8>,
    #[serde(default)]
    pub weekday: Option<Weekday>,
}

impl DayRule {
    /// Its day in `year`, days since 1970-01-01; `None` when it names no day.
    fn in_year(self, year: i64) -> Option<i64> {
        let month = i64::from(self.month);
        if !(1..=12).contains(&month) {
            return None;
        }
        let first = days_from_civil(year, month, 1);
        let next = if month == 12 {
            days_from_civil(year + 1, 1, 1)
        } else {
            days_from_civil(year, month + 1, 1)
        };
        match (self.day, self.tuesday) {
            (Some(day), None) if (1..=31).contains(&day) => {
                let day = first + i64::from(day) - 1;
                let shift = self.weekday.map_or(0, |weekday| {
                    (weekday as i64 - weekday_of(day)).rem_euclid(7)
                });
                Some(day + shift).filter(|&at| at < next)
            }
            (None, Some(nth)) if nth >= 1 => {
                let first_tuesday = first + (TUESDAY - weekday_of(first)).rem_euclid(7);
                Some(first_tuesday + 7 * (i64::from(nth) - 1)).filter(|&at| at < next)
            }
            (None, Some(-1)) => {
                let last = next - 1;
                Some(last - (weekday_of(last) - TUESDAY).rem_euclid(7))
            }
            _ => None,
        }
    }
}

/// A schedule id of a yearly event: `{year}` its start's year, from `from` (else the event's
/// start) for `days` (else to the event's end).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum IdRule {
    Plain(String),
    Own {
        id: String,
        #[serde(default)]
        from: Option<DayRule>,
        #[serde(default)]
        days: Option<i64>,
    },
}

/// A yearly event of data/events.yaml.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct YearlyEvent {
    pub key: String,
    pub start: DayRule,
    pub days: i64,
    pub ids: Vec<IdRule>,
    #[serde(default)]
    pub welcome: Option<Welcome>,
    /// The live events (world.live_events keys) it turns on.
    #[serde(default)]
    pub live: Vec<String>,
    /// The effects its players wear while it runs.
    #[serde(default)]
    pub effects: Vec<String>,
    /// Its invasion's key (data/events.yaml `invasions`).
    #[serde(default)]
    pub invasion: Option<String>,
    /// What every mob's death and dungeon chest's break gives each looter while it runs
    /// (data/loot_tags.yaml rolls).
    #[serde(default)]
    pub loot: Vec<libretrv_world::loot_tags::Roll>,
}

/// A season of data/events.yaml.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeasonRow {
    pub name: String,
    /// Its first month.
    pub from: u8,
    /// The effect its players wear.
    #[serde(default)]
    pub effect: Option<String>,
}

/// data/events.yaml's `invasions`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invasions {
    /// The time between two warnings, seconds.
    pub every_s: f64,
    /// The same in a Fast Invasions week.
    pub fast_every_s: f64,
    /// Each invasion's invader, a data/mobs.yaml roster name, by key.
    pub invaders: BTreeMap<String, String>,
    /// The least zone level an event's invasion comes to.
    pub from_level: u8,
    /// The invasion of a world made while no event names one.
    pub standard: StandardInvasion,
}

/// data/events.yaml's `invasions.standard`: the Shadow Giant's.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StandardInvasion {
    /// Its invader, a data/mobs.yaml roster name.
    pub invader: String,
    /// The least zone level it comes to.
    pub from_level: u8,
}

/// A month of data/events.yaml (`monthly.from`, `weekly.from`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dated {
    pub year: i64,
    pub month: u8,
    #[serde(default = "first_day")]
    pub day: u8,
}

fn first_day() -> u8 {
    1
}

impl Dated {
    /// Its day's 11:00 UTC, Unix ms.
    fn at(self) -> i64 {
        days_from_civil(self.year, self.month.into(), self.day.into()) * DAY + ROLLOVER
    }
}

/// data/events.yaml's `monthly`: a set of live events a month.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Monthly {
    pub from: Dated,
    pub sets: Vec<Vec<String>>,
}

/// data/events.yaml's `weekly`: the week's bonus, and the month's bonus weekend.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Weekly {
    pub from: Dated,
    pub rotation: Vec<Bonus>,
    #[serde(default)]
    pub weekend: Option<Weekend>,
}

/// A bonus on each month from its `friday`th Friday's 11:00 UTC for `days` days.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Weekend {
    /// The bonus.
    pub bonus: Bonus,
    /// Which Friday of the month it starts on, 1 to 4.
    pub friday: u8,
    /// How many days it lasts.
    pub days: u8,
}

/// data/events.yaml's `featured_biome`: the biome the hub's Title Registrar features, each of
/// `effects` worn `every_days` days in turn from `from`'s 11:00 UTC.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeaturedBiome {
    pub from: Dated,
    pub every_days: i64,
    pub effects: Vec<String>,
}

/// A merchant's visit to the hub, data/events.yaml `visits`: `days` long from `from`'s 11:00 UTC,
/// every `every_days`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Visit {
    pub key: String,
    pub from: Dated,
    pub every_days: i64,
    pub days: i64,
    /// The effects players wear while it runs.
    #[serde(default)]
    pub effects: Vec<String>,
    /// Its Welcome feature, in slot 2 where the bonus weekend's is not.
    #[serde(default)]
    pub welcome: Option<Welcome>,
}

/// A merchant's stock of the month, data/events.yaml `monthly_stock`: the schedule event `event`,
/// `{set}` the month's of `sets`, one a month in their order from `from`'s month, each from the
/// 1st's 11:00 UTC to the next 1st's.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonthlyStock {
    pub event: String,
    pub from: Dated,
    pub sets: Vec<String>,
}

/// A store sale of data/events.yaml `sales`: `percent` off the credit prices of its `products`, of
/// every product of its `tabs`, of every product whose id starts with one of its `prefixes` and,
/// with `packs`, of every pack, from `start`'s 11:00 UTC for `days`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaleEvent {
    pub key: String,
    pub start: DayRule,
    pub days: i64,
    pub percent: u32,
    #[serde(default)]
    pub products: BTreeSet<String>,
    #[serde(default)]
    pub tabs: BTreeSet<String>,
    #[serde(default)]
    pub prefixes: BTreeSet<String>,
    #[serde(default)]
    pub packs: bool,
    /// Its Welcome feature, in slot 2 where the bonus weekend's and a visit's are not.
    #[serde(default)]
    pub welcome: Option<Welcome>,
}

/// A bonus of data/events.yaml.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BonusRow {
    pub welcome: Welcome,
}

/// data/events.yaml (the file's comments say what each row does).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalendarData {
    /// The yearly events.
    pub events: Vec<YearlyEvent>,
    /// The seasons.
    pub seasons: Vec<SeasonRow>,
    /// The month's live events.
    pub monthly: Monthly,
    /// The week's bonus.
    pub weekly: Weekly,
    /// Each bonus's Welcome feature.
    pub bonuses: BTreeMap<Bonus, BonusRow>,
    /// The invasions.
    pub invasions: Invasions,
    /// The day's effect, Monday's first.
    #[serde(default)]
    pub weekdays: Vec<String>,
    /// The featured biome.
    #[serde(default)]
    pub featured_biome: Option<FeaturedBiome>,
    /// The merchants' visits to the hub.
    #[serde(default)]
    pub visits: Vec<Visit>,
    /// The merchants' stocks of the month.
    #[serde(default)]
    pub monthly_stock: Vec<MonthlyStock>,
    /// The store's sales.
    #[serde(default)]
    pub sales: Vec<SaleEvent>,
}

impl CalendarData {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: the tests read it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<CalendarData> =
            LazyLock::new(|| CalendarData::parse(EVENTS_YAML).expect("built-in event calendar"));
        &BUILTIN
    }

    /// The calendar of `text`; a day that names none, an event of no days, a season or monthly
    /// rotation without a row, or a weekly bonus without its row refuses it.
    ///
    /// # Errors
    ///
    /// What is wrong, in words.
    pub fn parse(text: &str) -> Result<Self, String> {
        let data: Self = serde_norway::from_str(text).map_err(|error| error.to_string())?;
        for event in &data.events {
            let days = event.ids.iter().filter_map(|id| match id {
                IdRule::Own { from, .. } => *from,
                IdRule::Plain(_) => None,
            });
            if std::iter::once(event.start)
                .chain(days)
                .any(|rule| rule.in_year(2026).is_none())
            {
                return Err(format!("events.{}: a day that names none", event.key));
            }
            if event.days <= 0 || event.ids.is_empty() {
                return Err(format!("events.{}: no days or no ids", event.key));
            }
        }
        if data.seasons.is_empty() || data.monthly.sets.is_empty() {
            return Err("seasons and monthly.sets need a row".to_owned());
        }
        let invaders = &data.invasions.invaders;
        if let Some(event) = (data.events.iter())
            .find(|event| (event.invasion.as_ref()).is_some_and(|key| !invaders.contains_key(key)))
        {
            return Err(format!("events.{}: its invasion has no invader", event.key));
        }
        let rolls =
            (data.events.iter()).flat_map(|event| event.loot.iter().map(move |roll| (event, roll)));
        if let Some((event, fault)) = rolls
            .filter_map(|(event, roll)| Some((event, roll.fault()?)))
            .next()
        {
            return Err(format!("events.{}: loot: {fault}", event.key));
        }
        let periods = [data.invasions.every_s, data.invasions.fast_every_s];
        if periods
            .iter()
            .any(|every| !(1.0..=86_400.0).contains(every))
        {
            return Err("invasions: every_s and fast_every_s are 1 to 86400".to_owned());
        }
        if let Some(bonus) = (data.weekly.rotation.iter()).find(|b| !data.bonuses.contains_key(b)) {
            return Err(format!("weekly.rotation: {bonus:?} has no bonuses row"));
        }
        if !matches!(data.weekdays.len(), 0 | 7) {
            return Err("weekdays: none or seven, Monday's first".to_owned());
        }
        if (data.featured_biome.as_ref())
            .is_some_and(|featured| featured.every_days < 1 || featured.effects.is_empty())
        {
            return Err("featured_biome: every_days 1 or more, and effects".to_owned());
        }
        if let Some(visit) =
            (data.visits.iter()).find(|visit| visit.days < 1 || visit.every_days < visit.days)
        {
            return Err(format!("visits.{}: days 1 to every_days", visit.key));
        }
        if let Some(stock) = (data.monthly_stock.iter())
            .find(|stock| stock.sets.is_empty() || !stock.event.contains("{set}"))
        {
            return Err(format!(
                "monthly_stock.{}: sets and {{set}} in event",
                stock.event
            ));
        }
        if let Some(sale) = (data.sales.iter()).find(|sale| {
            sale.start.in_year(2026).is_none()
                || !(1..=31).contains(&sale.days)
                || !(1..100).contains(&sale.percent)
        }) {
            return Err(format!(
                "sales.{}: a day that names one, days 1 to 31, percent 1 to 99",
                sale.key
            ));
        }
        if let Some(weekend) = data.weekly.weekend
            && (!(1..=4).contains(&weekend.friday)
                || !(1..=7).contains(&weekend.days)
                || !data.bonuses.contains_key(&weekend.bonus))
        {
            return Err(
                "weekly.weekend: friday 1 to 4, days 1 to 7, a bonus with a row".to_owned(),
            );
        }
        Ok(data)
    }
}

impl CalendarData {
    /// Every effect it puts on players: the seasons', the yearly events', the visits', the days'
    /// and the featured biomes'.
    #[must_use]
    pub fn effects(&self) -> Vec<String> {
        let seasons = (self.seasons.iter()).filter_map(|season| season.effect.clone());
        let events = (self.events.iter()).flat_map(|event| event.effects.clone());
        let visits = (self.visits.iter()).flat_map(|visit| visit.effects.clone());
        let featured = (self.featured_biome.iter()).flat_map(|f| f.effects.clone());
        let mut effects: Vec<String> = seasons
            .chain(events)
            .chain(visits)
            .chain(self.weekdays.iter().cloned())
            .chain(featured)
            .collect();
        effects.sort();
        effects.dedup();
        effects
    }
}

/// An occurrence of a schedule id: the id, its start and end, Unix ms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    /// Its schedule id.
    pub id: String,
    /// Its start, Unix ms.
    pub start: i64,
    /// Its end, Unix ms.
    pub end: i64,
}

/// A Welcome feature on: its feature and window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// The feature.
    pub welcome: Welcome,
    /// Its start, Unix ms.
    pub start: i64,
    /// Its end, Unix ms.
    pub end: i64,
}

/// What is on at an instant ([`Calendar::today`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Today {
    /// The bonuses on.
    pub bonuses: BTreeSet<Bonus>,
    /// The live events on (world.live_events keys), the config's and the calendar's.
    pub live: Vec<String>,
    /// The yearly events on, by key.
    pub events: Vec<String>,
    /// Slot 1's Welcome feature: the yearly event's.
    pub event_shown: Option<Shown>,
    /// Slot 3's Welcome feature: the week's bonus's.
    pub week_shown: Option<Shown>,
    /// Slot 2's Welcome feature: the bonus weekend's, else a visit's.
    pub weekend_shown: Option<Shown>,
    /// The season's name and window.
    pub season: Option<(String, i64, i64)>,
    /// The invasion on, its data key.
    pub invasion: Option<String>,
    /// The effects players wear: the season's, the yearly events', the visits', then the day's
    /// and the featured biome's.
    pub effects: Vec<String>,
    /// The visits on, by key.
    pub visits: Vec<String>,
    /// The store's sales on, by key.
    pub sales: Vec<String>,
    /// The yearly events' loot rolls.
    pub loot: Vec<libretrv_world::loot_tags::Roll>,
    /// When this ends: the next 11:00 UTC.
    pub until: i64,
}

/// The calendar a server runs: data/events.yaml, on or off (config `world.calendar`), with the
/// config's own live events and bonuses on beside it (`world.live_events`, `world.bonuses`).
#[derive(Debug, Clone)]
pub struct Calendar {
    data: &'static CalendarData,
    on: bool,
    live: Vec<String>,
    bonuses: BTreeSet<Bonus>,
}

impl Calendar {
    /// The calendar of `data`, `on` or not, with the config's `live` events and `bonuses`.
    #[must_use]
    pub fn new(
        data: &'static CalendarData,
        on: bool,
        live: Vec<String>,
        bonuses: BTreeSet<Bonus>,
    ) -> Self {
        Self {
            data,
            on,
            live,
            bonuses,
        }
    }

    /// The built-in calendar off, with nothing on: a host's default.
    #[must_use]
    pub fn off() -> Self {
        Self::new(CalendarData::builtin(), false, Vec::new(), BTreeSet::new())
    }

    /// Whether the yearly calendar runs (else only the config's events and bonuses are on).
    #[must_use]
    pub fn is_on(&self) -> bool {
        self.on
    }

    /// The data it runs.
    #[must_use]
    pub fn data(&self) -> &'static CalendarData {
        self.data
    }

    /// What is on at `now`, Unix ms (module docs).
    #[must_use]
    pub fn today(&self, now: i64) -> Today {
        let mut today = Today {
            bonuses: self.bonuses.clone(),
            live: self.live.clone(),
            until: now - (now - ROLLOVER).rem_euclid(DAY) + DAY,
            ..Today::default()
        };
        if self.on {
            for (event, start, end) in self.yearly_around(now) {
                if !(start..end).contains(&now) {
                    continue;
                }
                today.events.push(event.key.clone());
                today.live.extend(event.live.iter().cloned());
                if today.invasion.is_none() {
                    today.invasion.clone_from(&event.invasion);
                }
                today.effects.extend(event.effects.iter().cloned());
                today.loot.extend(event.loot.iter().cloned());
                if let Some(welcome) = &event.welcome {
                    let mut welcome = welcome.clone();
                    if welcome.id.is_empty() {
                        welcome.id = format!("{}{}_welcomescreen", event.key, year_of(start));
                    }
                    today.event_shown.get_or_insert(Shown {
                        welcome,
                        start,
                        end,
                    });
                }
            }
            let (set, _, _) = self.month_set(now);
            today.live.extend(set.iter().cloned());
            if let Some((bonus, start, end)) = self.week_bonus(now) {
                today.bonuses.insert(bonus);
                if let Some(row) = self.data.bonuses.get(&bonus) {
                    today.week_shown = Some(Shown {
                        welcome: row.welcome.clone(),
                        start,
                        end,
                    });
                }
            }
            if let Some((bonus, start, end)) = self.weekend_bonus(now) {
                today.bonuses.insert(bonus);
                if let Some(row) = self.data.bonuses.get(&bonus) {
                    today.weekend_shown = Some(Shown {
                        welcome: row.welcome.clone(),
                        start,
                        end,
                    });
                }
            }
            for (visit, start, end) in self.visits_at(now) {
                today.visits.push(visit.key.clone());
                today.effects.extend(visit.effects.iter().cloned());
                if let (None, Some(welcome)) = (&today.weekend_shown, &visit.welcome) {
                    today.weekend_shown = Some(Shown {
                        welcome: welcome.clone(),
                        start,
                        end,
                    });
                }
            }
            for (sale, start, end) in self.sales_around(now) {
                if !(start..end).contains(&now) {
                    continue;
                }
                today.sales.push(sale.key.clone());
                if let (None, Some(welcome)) = (&today.weekend_shown, &sale.welcome) {
                    today.weekend_shown = Some(Shown {
                        welcome: welcome.clone(),
                        start,
                        end,
                    });
                }
            }
            today.season = self.season(now);
            let season = (today.season.as_ref())
                .and_then(|(name, ..)| self.data.seasons.iter().find(|row| row.name == *name));
            if let Some(effect) = season.and_then(|row| row.effect.clone()) {
                today.effects.insert(0, effect);
            }
        }
        today.effects.extend(self.day_effect(now).cloned());
        today.effects.extend(self.featured(now).cloned());
        // A forced bonus shows on the week of its turn on, when the rotation shows none.
        if today.week_shown.is_none()
            && let Some(bonus) = today.bonuses.iter().next()
            && let Some(row) = self.data.bonuses.get(bonus)
        {
            let start = week_start(now, self.data.weekly.from.at());
            today.week_shown = Some(Shown {
                welcome: row.welcome.clone(),
                start,
                end: start + WEEK,
            });
        }
        today.live.sort();
        today.live.dedup();
        today
    }

    /// The invader of an adventure world of zone level `level` made on `today`, a data/mobs.yaml
    /// roster name, and the time between two warnings, seconds (data/events.yaml `invasions`, its
    /// fast time in a Fast Invasions week): `today`'s event's invader from its `from_level`, else
    /// the standard one from its own, none below.
    #[must_use]
    pub fn invader(&self, today: &Today, level: u8) -> Option<(&str, f64)> {
        let invasions = &self.data.invasions;
        let event = (today.invasion.as_deref()).and_then(|key| invasions.invaders.get(key));
        let name = match event {
            Some(name) => (level >= invasions.from_level).then_some(name)?,
            None => {
                let standard = &invasions.standard;
                (level >= standard.from_level).then_some(&standard.invader)?
            }
        };
        let every = if today.bonuses.contains(&Bonus::FastInvasions) {
            invasions.fast_every_s
        } else {
            invasions.every_s
        };
        Some((name, every))
    }

    /// The live events on at `now` (world.live_events keys): the config's and the calendar's.
    #[must_use]
    pub fn live_at(&self, now: i64) -> Vec<String> {
        self.today(now).live
    }

    /// The schedule ids of the yearly events and seasons that started from `from` to `now`, each
    /// with its window, in the order they started (module docs).
    #[must_use]
    pub fn started(&self, from: i64, now: i64) -> Vec<Occurrence> {
        if !self.on || from > now {
            return Vec::new();
        }
        let mut started = Vec::new();
        let (first, last) = (year_of(from) - 1, year_of(now) + 1);
        for year in first..=last {
            for event in &self.data.events {
                let Some((start, end)) = window(event, year) else {
                    continue;
                };
                for rule in &event.ids {
                    let (id, from_rule, days) = match rule {
                        IdRule::Plain(id) => (id, None, None),
                        IdRule::Own { id, from, days } => (id, *from, *days),
                    };
                    let begins = from_rule
                        .and_then(|rule| rule.in_year(year))
                        .map_or(start, |day| day * DAY + ROLLOVER);
                    let ends = days.map_or(end, |days| begins + days * DAY);
                    let id = id.replace("{year}", &year_of(start).to_string());
                    started.push(Occurrence {
                        id,
                        start: begins,
                        end: ends,
                    });
                }
            }
            for (at, season) in self.season_starts(year) {
                let next = self.season_after(at);
                started.push(Occurrence {
                    id: format!("seasonal_{}_empty", season.name),
                    start: at,
                    end: next,
                });
            }
        }
        started.extend(self.stocks_started(from, now));
        started.retain(|occurrence| (from..=now).contains(&occurrence.start));
        started.sort_by_key(|occurrence| occurrence.start);
        started
    }

    /// The monthly stocks' events of the months from `from`'s to `now`'s, each with its month's
    /// window (data/events.yaml `monthly_stock`).
    fn stocks_started(&self, from: i64, now: i64) -> Vec<Occurrence> {
        let month_of = |at: i64| {
            let (year, month, _) = civil_from_days((at - ROLLOVER).div_euclid(DAY));
            year * 12 + month - 1
        };
        let mut started = Vec::new();
        for stock in &self.data.monthly_stock {
            let first = stock.from.year * 12 + i64::from(stock.from.month) - 1;
            for month in month_of(from).max(first)..=month_of(now) {
                let Ok(at) = usize::try_from(month - first) else {
                    continue;
                };
                let set = &stock.sets[at % stock.sets.len()];
                started.push(Occurrence {
                    id: stock.event.replace("{set}", set),
                    start: month_start(month),
                    end: month_start(month + 1),
                });
            }
        }
        started
    }

    /// The visits on at `now`, each with its window (data/events.yaml `visits`).
    fn visits_at(&self, now: i64) -> impl Iterator<Item = (&Visit, i64, i64)> {
        self.data.visits.iter().filter_map(move |visit| {
            let (from, every) = (visit.from.at(), visit.every_days * DAY);
            let start = from + (now - from).div_euclid(every) * every;
            let end = start + visit.days * DAY;
            (now >= from && now < end).then_some((visit, start, end))
        })
    }

    /// The store's sale rows of the calendar's sales from the year before `now`'s to
    /// [`SALE_YEARS`] after it; none while the calendar is off.
    #[must_use]
    pub(crate) fn sale_rows(&self, now: i64) -> Vec<SaleRow> {
        if !self.on {
            return Vec::new();
        }
        let year = year_of(now);
        let windows = (year - 1..=year + SALE_YEARS).flat_map(|year| {
            (self.data.sales.iter()).filter_map(move |sale| Some((sale, sale_window(sale, year)?)))
        });
        let stamp = |at: i64| {
            let (year, month, day) = civil_from_days(at.div_euclid(DAY));
            format!("{year:04}-{month:02}-{day:02}T11:00:00Z")
        };
        windows
            .map(|(sale, (start, end))| SaleRow {
                products: sale.products.clone(),
                tabs: sale.tabs.clone(),
                prefixes: sale.prefixes.clone(),
                packs: sale.packs,
                percent: sale.percent,
                currencies: vec![super::catalog::CREDITS.to_owned()],
                from: stamp(start),
                until: stamp(end),
                src: format!("data/events.yaml sales.{}", sale.key),
            })
            .collect()
    }

    /// Each sale with its window, of the years around `now`.
    fn sales_around(&self, now: i64) -> impl Iterator<Item = (&SaleEvent, i64, i64)> {
        let year = year_of(now);
        (year - 1..=year + 1).flat_map(move |year| {
            (self.data.sales.iter())
                .filter_map(move |sale| sale_window(sale, year).map(|(s, e)| (sale, s, e)))
        })
    }

    /// Each yearly event with its window, of the years around `now`.
    fn yearly_around(&self, now: i64) -> impl Iterator<Item = (&YearlyEvent, i64, i64)> {
        let year = year_of(now);
        (year - 1..=year + 1).flat_map(move |year| {
            (self.data.events.iter())
                .filter_map(move |event| window(event, year).map(|(s, e)| (event, s, e)))
        })
    }

    /// The month's set of live events at `now`, with its month's window.
    fn month_set(&self, now: i64) -> (&[String], i64, i64) {
        let monthly = &self.data.monthly;
        let (year, month, _) = civil_from_days((now - ROLLOVER).div_euclid(DAY));
        let index = (year - monthly.from.year) * 12 + month - i64::from(monthly.from.month);
        let start = days_from_civil(year, month, 1) * DAY + ROLLOVER;
        let (next_year, next_month) = if month == 12 {
            (year + 1, 1)
        } else {
            (year, month + 1)
        };
        let end = days_from_civil(next_year, next_month, 1) * DAY + ROLLOVER;
        if index < 0 {
            return (&[], start, end);
        }
        let sets = &monthly.sets;
        let at = usize::try_from(index).unwrap_or_default() % sets.len();
        (&sets[at], start, end)
    }

    /// The day's effect at `now`, the 11:00 UTC day's (data/events.yaml `weekdays`).
    fn day_effect(&self, now: i64) -> Option<&String> {
        let day = weekday_of((now - ROLLOVER).div_euclid(DAY));
        self.data.weekdays.get(usize::try_from(day).ok()?)
    }

    /// The featured biome's effect at `now` (data/events.yaml `featured_biome`); none before its
    /// start.
    fn featured(&self, now: i64) -> Option<&String> {
        let featured = self.data.featured_biome.as_ref()?;
        let from = featured.from.at();
        let turns = (now - from).div_euclid(featured.every_days * DAY);
        let turn = usize::try_from(turns).ok()?;
        featured.effects.get(turn % featured.effects.len())
    }

    /// The week's bonus at `now`, with its window; none before the rotation's start.
    fn week_bonus(&self, now: i64) -> Option<(Bonus, i64, i64)> {
        let weekly = &self.data.weekly;
        let from = weekly.from.at();
        if now < from || weekly.rotation.is_empty() {
            return None;
        }
        let start = week_start(now, from);
        let index = usize::try_from((start - from) / WEEK).ok()?;
        let bonus = weekly.rotation[index % weekly.rotation.len()];
        Some((bonus, start, start + WEEK))
    }

    /// The month's bonus weekend on at `now`, with its window (this month's or the last's).
    fn weekend_bonus(&self, now: i64) -> Option<(Bonus, i64, i64)> {
        let weekend = self.data.weekly.weekend?;
        let (year, month, _) = civil_from_days(now.div_euclid(DAY));
        let months = [
            (year, month),
            if month == 1 {
                (year - 1, 12)
            } else {
                (year, month - 1)
            },
        ];
        months.into_iter().find_map(|(year, month)| {
            let first = days_from_civil(year, month, 1);
            let friday = first + (FRIDAY - weekday_of(first)).rem_euclid(7);
            let start = (friday + 7 * (i64::from(weekend.friday) - 1)) * DAY + ROLLOVER;
            let end = start + i64::from(weekend.days) * DAY;
            (start..end)
                .contains(&now)
                .then_some((weekend.bonus, start, end))
        })
    }

    /// The season on at `now`: its name and window.
    fn season(&self, now: i64) -> Option<(String, i64, i64)> {
        let year = year_of(now);
        let mut starts: Vec<(i64, &SeasonRow)> = (year - 1..=year)
            .flat_map(|year| self.season_starts(year))
            .filter(|(at, _)| *at <= now)
            .collect();
        starts.sort_by_key(|(at, _)| *at);
        let (at, season) = starts.pop()?;
        Some((season.name.clone(), at, self.season_after(at)))
    }

    /// Each season's start in `year`.
    fn season_starts(&self, year: i64) -> impl Iterator<Item = (i64, &SeasonRow)> {
        (self.data.seasons.iter()).map(move |season| {
            let day = days_from_civil(year, season.from.into(), 1);
            (day * DAY + ROLLOVER, season)
        })
    }

    /// The start of the season after the one that starts at `at`.
    fn season_after(&self, at: i64) -> i64 {
        let year = year_of(at);
        (year..=year + 1)
            .flat_map(|year| self.season_starts(year).map(|(at, _)| at))
            .filter(|&next| next > at)
            .min()
            .unwrap_or(at + 91 * DAY)
    }
}

/// The 1st's 11:00 UTC of `month`, months since year 0 (January 0), Unix ms.
fn month_start(month: i64) -> i64 {
    days_from_civil(month.div_euclid(12), month.rem_euclid(12) + 1, 1) * DAY + ROLLOVER
}

/// `sale`'s window in `year`, Unix ms.
fn sale_window(sale: &SaleEvent, year: i64) -> Option<(i64, i64)> {
    let start = sale.start.in_year(year)? * DAY + ROLLOVER;
    Some((start, start + sale.days * DAY))
}

/// `event`'s window in `year`, Unix ms.
fn window(event: &YearlyEvent, year: i64) -> Option<(i64, i64)> {
    let start = event.start.in_year(year)? * DAY + ROLLOVER;
    Some((start, start + event.days * DAY))
}

/// The start of the Monday-to-Monday week holding `now`, weeks counted from `from`.
fn week_start(now: i64, from: i64) -> i64 {
    now - (now - from).rem_euclid(WEEK)
}

/// The year of the day of `at`, Unix ms.
pub(crate) fn year_of(at: i64) -> i64 {
    civil_from_days(at.div_euclid(DAY)).0
}

/// The weekday of `day`, days since 1970-01-01, Monday 0.
fn weekday_of(day: i64) -> i64 {
    (day + EPOCH_WEEKDAY).rem_euclid(7)
}

/// The days from 1970-01-01 to `year`-`month`-`day`, Gregorian (H. Hinnant's
/// `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let of_cycle = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + of_cycle - 719_468
}

/// The year, month and day of `days` since 1970-01-01 (H. Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let of_era = z - era * 146_097;
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * of_year + 2) / 153;
    let day = of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `year`-`month`-`day` 11:00 UTC, Unix ms.
    pub(crate) fn at(year: i64, month: i64, day: i64) -> i64 {
        days_from_civil(year, month, day) * DAY + ROLLOVER
    }

    fn on() -> Calendar {
        Calendar::new(CalendarData::builtin(), true, Vec::new(), BTreeSet::new())
    }

    /// The calendar's store sales: Block Friday the day after the US Thanksgiving, on every pack,
    /// and the Autumn Pinata Sale's Welcome feature in slot 2 while it runs; none while it is off.
    #[test]
    fn the_calendar_runs_the_store_sales() {
        let calendar = on();
        let rows = calendar.sale_rows(at(2026, 12, 6));
        let fridays: Vec<(&str, &str)> = (rows.iter())
            .filter(|row| row.src.ends_with("block_friday") && row.packs && row.percent == 70)
            .map(|row| (row.from.as_str(), row.until.as_str()))
            .collect();
        assert!(fridays.contains(&("2026-11-27T11:00:00Z", "2026-12-01T11:00:00Z")));
        // 2025's Thanksgiving fell on the 27th, 2029's on the 22nd.
        assert!(
            fridays
                .iter()
                .any(|(from, _)| *from == "2025-11-28T11:00:00Z")
        );
        assert!(
            fridays
                .iter()
                .any(|(from, _)| *from == "2029-11-23T11:00:00Z")
        );
        let pinatas = calendar.today(at(2026, 10, 28));
        assert_eq!(pinatas.sales, ["autumn_pinata"]);
        let shown = pinatas.weekend_shown.unwrap();
        assert_eq!(shown.welcome.id, "sale_autumn_pinata_welcome");
        assert_eq!(
            (shown.start, shown.end),
            (at(2026, 10, 27), at(2026, 11, 3))
        );
        assert!(Calendar::off().sale_rows(at(2026, 12, 6)).is_empty());
    }

    /// The built-in calendar meets every observed window of 2025 and 2026 (data/events.yaml's
    /// OBSERVED rows), its week bonuses theirs, and its seasons and months turn at 11:00 UTC.
    #[test]
    fn the_calendar_holds_the_observed_windows() {
        let calendar = on();
        let started = calendar.started(at(2025, 11, 1), at(2026, 12, 31));
        let window = |id: &str| {
            let found = started.iter().find(|o| o.id == id);
            found.map(|o| (o.start, o.end))
        };
        let observed = [
            ("november2025_event_reward", (2025, 11, 18), (2025, 12, 2)),
            ("december2025_event_reward", (2025, 12, 16), (2025, 12, 30)),
            (
                "december2025_hub_present_event",
                (2025, 12, 25),
                (2025, 12, 30),
            ),
            ("renewus_event_reward_2026", (2026, 1, 1), (2026, 1, 15)),
            ("february2026_event_reward", (2026, 2, 3), (2026, 2, 17)),
            ("march2026_event_reward", (2026, 3, 10), (2026, 3, 24)),
            ("aprilfools_2026_event_reward", (2026, 3, 31), (2026, 4, 3)),
            ("april2026_event_reward", (2026, 3, 31), (2026, 4, 14)),
            ("may2026_event_reward", (2026, 5, 12), (2026, 5, 26)),
            ("june2026_event_reward", (2026, 6, 2), (2026, 6, 16)),
            ("july2026_event_reward", (2026, 7, 7), (2026, 7, 21)),
            ("soccer_2026_event_reward", (2026, 7, 14), (2026, 7, 21)),
            ("august2026_event_reward", (2026, 8, 4), (2026, 8, 18)),
            ("schoolfish_2026_event_reward", (2026, 9, 1), (2026, 9, 8)),
            ("september2026_event_reward", (2026, 9, 8), (2026, 9, 22)),
            ("october2026_event_reward", (2026, 10, 20), (2026, 11, 3)),
            ("november2026_event_reward", (2026, 11, 17), (2026, 12, 1)),
            ("seasonal_fall_empty", (2026, 9, 1), (2026, 12, 1)),
        ];
        for (id, (y0, m0, d0), (y1, m1, d1)) in observed {
            assert_eq!(window(id), Some((at(y0, m0, d0), at(y1, m1, d1))), "{id}");
        }
        assert_eq!(
            window("december2026_event_reward"),
            Some((at(2026, 12, 15), at(2026, 12, 29)))
        );
        // The weeks the captures show, and their Welcome features.
        let week = |day| calendar.today(at(2026, 11, day) + HOUR);
        let shown = week(26).week_shown.unwrap();
        assert_eq!(shown.welcome.name, "$Event_DoubleStarBar_name");
        assert_eq!(
            (shown.start, shown.end),
            (at(2026, 11, 23), at(2026, 11, 30))
        );
        assert!(week(26).bonuses.contains(&Bonus::DoubleStarBar));
        let fast = calendar.today(at(2026, 10, 21));
        assert!(fast.bonuses.contains(&Bonus::FastInvasions));
        assert_eq!(fast.week_shown.unwrap().welcome.id, "invasion_fast_welcome");
        // tf: Bonus XP 11-30 to 12-07, the Bonus Week its Friday-to-Monday weekend in it.
        let friday = calendar.today(at(2026, 12, 4) - 1);
        assert_eq!(friday.week_shown.unwrap().welcome.id, "double_xp_welcome");
        assert!(friday.bonuses.contains(&Bonus::BonusXp));
        assert!(!friday.bonuses.contains(&Bonus::BonusWeek) && friday.weekend_shown.is_none());
        let weekend = calendar.today(at(2026, 12, 5));
        assert!(weekend.bonuses.contains(&Bonus::BonusWeek));
        let shown = weekend.weekend_shown.unwrap();
        assert_eq!(shown.welcome.id, "all_daily_bonuses_active_welcome");
        assert_eq!((shown.start, shown.end), (at(2026, 12, 4), at(2026, 12, 7)));
        let reroll = calendar.today(at(2026, 12, 7));
        assert!(!reroll.bonuses.contains(&Bonus::BonusWeek));
        // tf: the Second Stat Reroll 12-07 to 12-14.
        assert!(reroll.bonuses.contains(&Bonus::SecondStatReroll));
        let shown = reroll.week_shown.unwrap();
        assert_eq!(shown.welcome.id, "second_stat_reroll_welcome");
        assert_eq!(
            (shown.start, shown.end),
            (at(2026, 12, 7), at(2026, 12, 14))
        );
        // Turkeytopia's, from its Tuesday's 11:00 only.
        let turkeys = calendar.today(at(2026, 11, 26));
        assert_eq!(turkeys.invasion.as_deref(), Some("turkey"));
        assert!(turkeys.live.iter().any(|key| key == "turkeytopia"));
        let shown = turkeys.event_shown.unwrap();
        assert_eq!(shown.welcome.id, "november2026_welcomescreen");
        assert_eq!(
            shown.welcome.icon,
            "ui/events/ui_events_turkeytopia_2021.dds"
        );
        let before = calendar.today(at(2026, 11, 17) - 1);
        assert!(!before.events.contains(&"november".to_owned()));
        // November's Wild Mana, the winter from December's 1st 11:00.
        assert!(turkeys.live.iter().any(|key| key == "wild_mana_spires"));
        let winter = calendar.today(at(2026, 12, 1));
        assert_eq!(winter.season.unwrap().0, "winter");
        assert_eq!(
            calendar.today(at(2026, 12, 1) - 1).season.unwrap().0,
            "fall"
        );
        // Every live event a key trvd knows (config.rs's check), every invader a roster mob.
        let data = CalendarData::builtin();
        let kits = &libretrv_world::data::KitData::builtin().events;
        let zones = &libretrv_world::worlds::official::AdventureWorlds::builtin().events;
        let sets = data.monthly.sets.iter().flatten();
        for key in data.events.iter().flat_map(|event| &event.live).chain(sets) {
            assert!(kits.contains_key(key) || zones.contains_key(key), "{key}");
        }
        let roster = libretrv_world::data::Data::builtin();
        let standard = &data.invasions.standard.invader;
        for name in data.invasions.invaders.values().chain([standard]) {
            assert!(roster.find(name).is_some(), "{name}");
        }
        // Off, only the config's.
        let off = Calendar::new(
            CalendarData::builtin(),
            false,
            vec!["snowfest".to_owned()],
            BTreeSet::from([Bonus::DoubleOre]),
        );
        let today = off.today(at(2026, 11, 26));
        assert_eq!(today.live, ["snowfest"]);
        assert_eq!(today.bonuses, BTreeSet::from([Bonus::DoubleOre]));
        assert!(today.invasion.is_none() && today.event_shown.is_none());
        assert!(off.started(at(2026, 1, 1), at(2026, 12, 1)).is_empty());
    }

    /// Every player wears the 11:00 UTC day's effect (OBSERVED: Monday 10-26 at 04:14 UTC wore
    /// Sunday's) and the featured biome's, Neon the week of 2026-10-19 (OBSERVED Tuesday 10-20 and
    /// Wednesday 10-21) and the next biome each week after (ours); the yearly calendar off too.
    #[test]
    fn every_player_wears_the_days_and_the_featured_biomes_effect() {
        let worn = |calendar: &Calendar, at: i64| -> Vec<String> {
            let effects = calendar.today(at).effects.into_iter();
            let days = |path: &String| path.contains("effects/event_");
            effects.filter(days).collect()
        };
        let calendar = on();
        let tuesday = worn(&calendar, at(2026, 10, 20) + HOUR);
        assert_eq!(tuesday, ["effects/event_tuesday", "effects/event_ann_neon"]);
        let wednesday = worn(&calendar, at(2026, 10, 21));
        assert_eq!(
            wednesday,
            ["effects/event_wednesday", "effects/event_ann_neon"]
        );
        let early = at(2026, 10, 26) - 7 * HOUR + 14 * 60_000;
        assert_eq!(
            worn(&calendar, early),
            ["effects/event_sunday", "effects/event_ann_neon"]
        );
        let monday = worn(&calendar, at(2026, 10, 26));
        assert_eq!(monday, ["effects/event_monday", "effects/event_ann_spires"]);
        // Saturday 2026-12-12, the eighth week: Fae, with the season's and Corruxion's visit's
        // before them.
        let saturday = calendar.today(at(2026, 12, 12) + HOUR).effects;
        assert_eq!(
            saturday,
            [
                "effects/seasonal_winter",
                "effects/effect_visibility_dragonchaos",
                "effects/event_saturday",
                "effects/event_ann_fae"
            ]
        );
        let off = Calendar::new(CalendarData::builtin(), false, Vec::new(), BTreeSet::new());
        let off = off.today(at(2026, 12, 12) + HOUR).effects;
        assert_eq!(off, ["effects/event_saturday", "effects/event_ann_fae"]);
        // Before the rotation's start, the day's alone.
        assert_eq!(worn(&calendar, at(2026, 1, 1)), ["effects/event_thursday"]);
        // The content loads each of them as an effect prefab.
        let effects = CalendarData::builtin().effects();
        for path in ["effects/event_sunday", "effects/event_ann_isletreasure"] {
            assert!(effects.iter().any(|effect| effect == path), "{path}");
        }
        for path in [
            "effects/event/community_donation_drive_active",
            "effects/effect_visibility_dragonchaos",
        ] {
            assert!(effects.iter().any(|effect| effect == path), "{path}");
        }
    }
}

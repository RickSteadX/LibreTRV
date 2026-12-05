//! The live-event schedule: the hub entry's `scheduledeventservice`, whose component 0x2FA trvd
//! brings up to the instant a player enters, as the official server does at each entry.
//!
//! The component (FACT, its visitor `FUN_14069d480`) holds polymorphic scheduled events, each
//! `{0: class, 1: {0: id, 1: {0: start}, 2: {0: end}, 3: what the Welcome screen shows, ..}, then
//! its class's fields}`, times in Unix ms, in four lists: f0 the Welcome screen's six slots, f1 a
//! map of the events on now, f2 the events that ran, f3 the item expiries. The client lists a
//! recipe whose event (its field 9) f1 holds, or f1, f2 or f3 for a recipe without field 11
//! (FACT, `FUN_1407586d0`), and compares no times: what is on is the server's to say.
//!
//! The official lists (OBSERVED: S1, 2026-10-21, and 26 entries of aw and na, 2026-11-26 and 28):
//! f1 holds each event with start ≤ now < end, and f2 the ones that ended, in the order they
//! started. An event moves at its end, and nothing tells a player in the world when it does (one
//! visit across a rollover): the next entry shows it. Its periods, each from 11:00 UTC:
//! - the week's Chaos Chest, Tuesday to Tuesday (565 of the 567 weeks in S1's f2), also in a
//!   Welcome slot. Every fourth week is the Chaos Megacore's (S1's f2 and aw: 4 weeks apart since
//!   2026-06 but once 5, and a run of three in 2026-04), the three between a new item each, whose
//!   Chaos Crafter recipe lists from then on (it lacks field 11);
//! - day events: the Luxion picks, listed on their day only (field 11), the dailies, the featured
//!   craft; a six-hour Luxion pick; the three-hourly Uber 12 objectives.
//!
//! What trvd sends ([`EventSchedule::at`]): the captured lists brought up to now. A captured event
//! of f1 whose window is one of those periods is put in the period on now; any other keeps its
//! dates, in f1 while on and appended to f2 once ended (its Welcome slot emptied). The picks:
//! - the Chaos Chest: the weeks the captures show after S1's (aw and na, read by their icons, the
//!   names being blanked), then the Megacore every fourth week from 2026-11-24, and in between the
//!   Chaos Crafter's recipes whose event never ran, round-robin over its categories in its order,
//!   each category's in its list order, which is the order the items came out in (ours; OBSERVED
//!   for November's three); once all ran, the round starts over with every item. A week is made
//!   from its event's latest captured one, or from the captured week's with the recipe's
//!   collectable as its icon (OBSERVED for November's three);
//! - a Luxion day or six hours: as many of each kind (the id's first word) as the captured period
//!   held, drawn from the install's Luxion events of that kind by the period (ours: the official
//!   picks look random, and the later captures blank them);
//! - `daily_delve_bosses_NN`: NN the weekday, Monday 01 (INFERRED: a Wednesday held 03, and the
//!   install has seven sets);
//! - any other: its captured id, dated anew (ours: the captures blank the official ones).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use libretrv_content::binfab::{self, Field, Object, Value};
use libretrv_content::tables::{RecipeBook, StationBook, recipe_item_type};

use super::splitmix64;

/// The `scheduledeventservice`'s component (FACT, 0x2FA, index 381).
pub const SCHEDULE_COMPONENT: u64 = 0x2FA;

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
const WEEK: i64 = 7 * DAY;
/// When every period starts, 11:00 UTC (OBSERVED).
const ROLLOVER: i64 = 11 * HOUR;
/// The periods dated anew, as long as their windows (OBSERVED).
const PERIODS: [i64; 3] = [DAY, 6 * HOUR, 3 * HOUR];
/// The start of a Chaos Megacore week, Tuesday 2026-11-24 11:00 UTC (OBSERVED, aw and na).
const MEGACORE_WEEK: i64 = 1_795_518_000_000;
/// One week in this many is the Megacore's (OBSERVED, S1's f2).
const MEGACORE_EVERY: i64 = 4;
/// The Chaos Megacore's Chaos Chest event.
const MEGACORE: &str = "chaos_chest_lootbox_chaos_megacore";
/// The weeks the captures show between S1's and [`MEGACORE_WEEK`], by their offset from it in
/// weeks (OBSERVED, aw and na: the icons `collections/mount/blastflower_bell`, ...).
const SEEN_WEEKS: [(i64, &str); 3] = [
    (-3, "chaos_chest_mount_blastflower_bell"),
    (-2, "chaos_chest_pet_caterpillar_duck"),
    (-1, "chaos_chest_mount_carpet_ace"),
];
/// The Chaos Crafter, whose categories list the Chaos Chest items' recipes.
pub const CHAOS_CRAFTER: &str = "placeable/crafting/workbench_chaos_interactive";
/// The class of a Chaos Chest event, and of an empty Welcome slot.
const CHAOS_CHEST: &str = "ChaosChest";
const NULL: &str = "null";
/// The id prefixes of the Luxion picks and of the dailies' Delve bosses.
const LUXION: &str = "luxion_lands_recipe_";
const DELVE_BOSSES: &str = "daily_delve_bosses_";
/// The lists by field number: the Welcome slots, the events on, the past ones, the expiries.
const SLOTS: usize = 0;
const LIVE: usize = 1;
const PAST: usize = 2;
const EXPIRIES: usize = 3;

/// An element of the captured lists: its list (field number) and index.
type At = (usize, usize);

/// A captured event as the schedule reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    class: String,
    id: String,
    start: i64,
    end: i64,
}

/// How a captured event of f1 is brought up to now (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Period {
    /// Its own dates.
    Dated,
    /// The Chaos Chest's week.
    Week,
    /// A period this long.
    Every(i64),
}

impl Row {
    fn period(&self) -> Period {
        let span = self.end - self.start;
        let on = |grid: i64, from: i64| (self.start - from).rem_euclid(grid) == 0;
        if self.class == CHAOS_CHEST && span == WEEK && on(WEEK, MEGACORE_WEEK) {
            Period::Week
        } else if PERIODS.contains(&span) && on(span, ROLLOVER) {
            Period::Every(span)
        } else {
            Period::Dated
        }
    }
}

/// An event in the lists of an instant: a captured one as it is, or one made from it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Placed {
    Kept(At),
    Made(Made),
}

/// An event made from a captured one, its template: the id, the window and, given, the icon put
/// in.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Made {
    from: At,
    id: String,
    start: i64,
    end: i64,
    icon: Option<String>,
}

/// The schedule: the captured lists, and what the picks draw from (module docs). Built once,
/// from the hub entry's 0x2FA and the install's recipes and stations.
pub struct EventSchedule {
    captured: Vec<u8>,
    lists: [Vec<Row>; 4],
    /// The captured element of each id (lower case) that started last.
    latest: BTreeMap<String, At>,
    /// The Chaos Crafter's categories, their recipes' events in list order.
    categories: Vec<Vec<String>>,
    /// The Chaos Chest events that ran by the captures.
    ran: BTreeSet<String>,
    /// The collectable each Chaos Crafter event's recipe gives, the icon of its week.
    icons: BTreeMap<String, String>,
    /// The install's Luxion events, by kind.
    luxion: BTreeMap<String, Vec<String>>,
}

impl EventSchedule {
    /// The schedule of `captured`, a 0x2FA body in the captured form, with the Chaos Crafter of
    /// `stations` and the Luxion events of `recipes`; `None` when the body does not read so.
    #[must_use]
    pub fn new(captured: &[u8], recipes: &RecipeBook, stations: &StationBook) -> Option<Self> {
        let doc = binfab::parse_sections(captured);
        let [top] = doc.sections.as_slice() else {
            return None;
        };
        if !doc.is_complete() {
            return None;
        }
        let mut lists: [Vec<Row>; 4] = Default::default();
        for (number, list) in lists.iter_mut().enumerate() {
            *list = elements(top, number)?
                .iter()
                .map(row)
                .collect::<Option<_>>()?;
        }
        let mut latest = BTreeMap::new();
        for (number, list) in lists.iter().enumerate() {
            for (index, row) in list.iter().enumerate() {
                let start = |at: &At| lists[at.0][at.1].start;
                let key = row.id.to_ascii_lowercase();
                if latest.get(&key).is_none_or(|at| start(at) <= row.start) {
                    latest.insert(key, (number, index));
                }
            }
        }
        let rows = lists.iter().flatten();
        let mut ran: BTreeSet<String> = (rows.filter(|row| row.class == CHAOS_CHEST))
            .map(|row| row.id.to_ascii_lowercase())
            .collect();
        ran.extend(SEEN_WEEKS.iter().map(|(_, id)| (*id).to_owned()));
        let (mut categories, mut icons) = (Vec::new(), BTreeMap::new());
        for category in stations
            .get(CHAOS_CRAFTER)
            .map_or(&[][..], |s| &s.categories)
        {
            let mut events = Vec::new();
            for recipe in category.recipes.iter().filter_map(|id| recipes.get(id)) {
                let event = recipe.event.to_ascii_lowercase();
                if event.is_empty() || event == MEGACORE || events.contains(&event) {
                    continue;
                }
                let collectable = (recipe.results.iter())
                    .find(|result| result.kind == recipe_item_type::COLLECTABLE);
                if let Some(result) = collectable {
                    icons.insert(event.clone(), result.collectable.key.clone());
                }
                events.push(event);
            }
            categories.push(events);
        }
        let mut luxion = BTreeMap::<String, BTreeSet<String>>::new();
        for recipe in recipes.iter() {
            if let Some(kind) = luxion_kind(&recipe.event) {
                let events = luxion.entry(kind.to_owned()).or_default();
                events.insert(recipe.event.clone());
            }
        }
        let luxion = (luxion.into_iter())
            .map(|(kind, events)| (kind, events.into_iter().collect()))
            .collect();
        Some(Self {
            captured: captured.to_vec(),
            lists,
            latest,
            categories,
            ran,
            icons,
            luxion,
        })
    }

    /// The lists at `now`, Unix ms (module docs).
    #[must_use]
    pub fn at(&self, now: i64) -> Events<'_> {
        let (mut live, mut ended, mut week) = (Vec::new(), Vec::new(), None);
        for (index, row) in self.lists[LIVE].iter().enumerate() {
            let at = (LIVE, index);
            match row.period() {
                Period::Dated if row.end <= now => ended.push((row.start, Placed::Kept(at))),
                Period::Dated => live.push(Placed::Kept(at)),
                Period::Week => {
                    let (current, past) = self.weeks(at, now);
                    ended.extend(past);
                    week = Some(current.clone());
                    live.push(current);
                }
                Period::Every(span) => live.push(self.dated_anew(at, span, now)),
            }
        }
        // Sorted by start, those of one start in their order (OBSERVED, na's f2).
        ended.sort_by_key(|(start, _)| *start);
        let empty = (self.lists[SLOTS].iter())
            .position(|row| row.class == NULL)
            .map(|index| Placed::Kept((SLOTS, index)));
        let slots = (self.lists[SLOTS].iter().enumerate())
            .map(|(index, row)| {
                let kept = Placed::Kept((SLOTS, index));
                match row.period() {
                    _ if row.class == NULL => kept,
                    Period::Week => week.clone().unwrap_or(kept),
                    _ if row.end <= now => empty.clone().unwrap_or(kept),
                    _ => kept,
                }
            })
            .collect();
        let captured = (0..self.lists[PAST].len()).map(|index| Placed::Kept((PAST, index)));
        let past = captured.chain(ended.into_iter().map(|(_, placed)| placed));
        Events {
            schedule: self,
            slots,
            live,
            past: past.collect(),
        }
    }

    /// The captured Chaos Chest week at `at` brought up to `now`: the week on, and the weeks
    /// ended since with their starts, the captured one first.
    fn weeks(&self, at: At, now: i64) -> (Placed, Vec<(i64, Placed)>) {
        let row = &self.lists[at.0][at.1];
        let passed = (now - row.start).div_euclid(WEEK);
        if passed <= 0 {
            return (Placed::Kept(at), Vec::new());
        }
        let first = (row.start - MEGACORE_WEEK).div_euclid(WEEK);
        let mut rounds = self.rounds();
        let mut weeks = vec![(row.start, Placed::Kept(at))];
        for offset in first + 1..=first + passed {
            let event = if offset.rem_euclid(MEGACORE_EVERY) == 0 {
                MEGACORE
            } else if let Some((_, seen)) = SEEN_WEEKS.iter().find(|(week, _)| *week == offset) {
                seen
            } else {
                // No Chaos Crafter to draw from: a Megacore week, as in the official pauses.
                rounds.next().unwrap_or(MEGACORE)
            };
            let start = MEGACORE_WEEK + offset * WEEK;
            weeks.push((start, Placed::Made(self.chaos_week(at, event, start))));
        }
        let (_, current) = weeks.pop().expect("a week passed");
        (current, weeks)
    }

    /// The round-robin over the Chaos Crafter's categories from where the captures left it: its
    /// events that never ran, from the category after the last seen week's.
    fn rounds(&self) -> Rounds<'_> {
        let left = (self.categories.iter())
            .map(|events| {
                let fresh = events.iter().filter(|event| !self.ran.contains(*event));
                fresh.map(String::as_str).collect::<VecDeque<_>>()
            })
            .collect();
        let last = SEEN_WEEKS.last().map(|(_, id)| *id);
        let next = (self.categories.iter())
            .position(|events| last.is_some_and(|id| events.iter().any(|event| event == id)))
            .map_or(0, |at| at + 1);
        Rounds {
            categories: &self.categories,
            left,
            next,
        }
    }

    /// The Chaos Chest week of `event` from `start`, made from its latest captured element, or
    /// from the captured week at `week` with its recipe's collectable as the icon.
    fn chaos_week(&self, week: At, event: &str, start: i64) -> Made {
        let own = (self.latest.get(event)).filter(|at| self.lists[at.0][at.1].class == CHAOS_CHEST);
        Made {
            from: own.copied().unwrap_or(week),
            id: event.to_owned(),
            start,
            end: start + WEEK,
            icon: own
                .is_none()
                .then(|| self.icons.get(event).cloned().unwrap_or_default()),
        }
    }

    /// The captured event at `at`, of a period `span` long, put in the period on at `now`, its id
    /// picked for it (module docs).
    fn dated_anew(&self, at: At, span: i64, now: i64) -> Placed {
        let row = &self.lists[at.0][at.1];
        let start = now - (now - ROLLOVER).rem_euclid(span);
        if start == row.start {
            // The captured period: the official pick.
            return Placed::Kept(at);
        }
        let slot = start.div_euclid(span);
        let id = match luxion_kind(&row.id) {
            Some(_) => self.luxion_pick(at, span, slot).map(str::to_owned),
            None if span == DAY && row.id.starts_with(DELVE_BOSSES) => {
                let weekday = libretrv_world::crafting::weekday(start) + 1;
                Some(format!("{DELVE_BOSSES}{weekday:02}"))
            }
            None => None,
        };
        let id = id.unwrap_or_else(|| row.id.clone());
        Placed::Made(Made {
            from: at,
            id,
            start,
            end: start + span,
            icon: None,
        })
    }

    /// The Luxion event the captured pick at `at`, of a period `span` long, becomes in the period
    /// `slot`: the captured period's picks of its kind drawn anew from the install's of that kind,
    /// without repeats, in their order.
    fn luxion_pick(&self, at: At, span: i64, slot: i64) -> Option<&str> {
        let kind = luxion_kind(&self.lists[at.0][at.1].id)?;
        let same = |index: &usize| {
            let row = &self.lists[LIVE][*index];
            row.period() == Period::Every(span) && luxion_kind(&row.id) == Some(kind)
        };
        let nth = (0..at.1).filter(same).count();
        let pool = self.luxion.get(kind)?;
        if nth >= pool.len() {
            return None;
        }
        let mut drawn: Vec<&str> = pool.iter().map(String::as_str).collect();
        let seed = splitmix64(slot as u64 ^ fnv(kind) ^ span as u64);
        for index in 0..=nth {
            let left = drawn.len() - index;
            let to = index + pick(seed.wrapping_add(index as u64), left);
            drawn.swap(index, to);
        }
        drawn.get(nth).copied()
    }
}

impl std::fmt::Debug for EventSchedule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let counts = self.lists.each_ref().map(Vec::len);
        f.debug_struct("EventSchedule")
            .field("captured", &self.captured.len())
            .field("lists", &counts)
            .field("categories", &self.categories.len())
            .field("luxion", &self.luxion.len())
            .finish_non_exhaustive()
    }
}

/// The events of an instant's lists ([`EventSchedule::at`]).
#[derive(Debug)]
pub struct Events<'s> {
    schedule: &'s EventSchedule,
    slots: Vec<Placed>,
    live: Vec<Placed>,
    past: Vec<Placed>,
}

impl Events<'_> {
    /// Whether the lists hold the event `id` (ASCII case ignored, as the client's `_strnicmp`): in
    /// f1 when `live_only`, else in f1, f2 or f3 (FACT, `FUN_1407586d0`).
    #[must_use]
    pub fn holds(&self, id: &str, live_only: bool) -> bool {
        let expiries =
            (0..self.schedule.lists[EXPIRIES].len()).map(|i| Placed::Kept((EXPIRIES, i)));
        let expiries: Vec<Placed> = expiries.collect();
        let lists: &[&[Placed]] = if live_only {
            &[&self.live]
        } else {
            &[&self.live, &self.past, &expiries]
        };
        let has = |placed: &Placed| self.id(placed).eq_ignore_ascii_case(id);
        lists.iter().any(|list| list.iter().any(has))
    }

    /// The events on (f1), in order: class, id, start and end.
    pub fn live(&self) -> impl Iterator<Item = (&str, &str, i64, i64)> {
        self.live.iter().map(|placed| self.view(placed))
    }

    /// The Welcome screen's slots (f0), as [`Events::live`].
    pub fn slots(&self) -> impl Iterator<Item = (&str, &str, i64, i64)> {
        self.slots.iter().map(|placed| self.view(placed))
    }

    /// The events that ran (f2), as [`Events::live`].
    pub fn past(&self) -> impl Iterator<Item = (&str, &str, i64, i64)> {
        self.past.iter().map(|placed| self.view(placed))
    }

    /// The 0x2FA body of these lists: the captured one with f0, f1 (keyed 0 up) and f2 made
    /// these, each element captured or made from one, f3 and every header as captured.
    #[must_use]
    pub fn body(&self) -> Vec<u8> {
        let doc = binfab::parse_sections(&self.schedule.captured);
        let mut top = doc
            .sections
            .into_iter()
            .next()
            .expect("it read at the start");
        let captured: Vec<Vec<Value<'_>>> = (0..4)
            .map(|number| elements(&top, number).expect("it read at the start"))
            .collect();
        let element = |placed| element(&captured, placed);
        let slots: Vec<Value<'_>> = self.slots.iter().map(element).collect();
        let live: Vec<(u64, Value<'_>)> = (self.live.iter().enumerate())
            .map(|(key, placed)| (key as u64, element(placed)))
            .collect();
        let past: Vec<Value<'_>> = self.past.iter().map(element).collect();
        let (mut slots, mut live, mut past) = (Some(slots), Some(live), Some(past));
        for field in &mut top.fields {
            match (&mut field.value, field.number) {
                (Value::Vector { items, .. }, 0) => *items = slots.take().unwrap_or_default(),
                (Value::Map { entries, .. }, 1) => *entries = live.take().unwrap_or_default(),
                (Value::Vector { items, .. }, 2) => *items = past.take().unwrap_or_default(),
                _ => {}
            }
        }
        binfab::encode_sections(&[top])
    }

    fn id<'a>(&'a self, placed: &'a Placed) -> &'a str {
        self.view(placed).1
    }

    fn view<'a>(&'a self, placed: &'a Placed) -> (&'a str, &'a str, i64, i64) {
        match placed {
            Placed::Kept((list, index)) => {
                let row = &self.schedule.lists[*list][*index];
                (&row.class, &row.id, row.start, row.end)
            }
            Placed::Made(made) => {
                let row = &self.schedule.lists[made.from.0][made.from.1];
                (&row.class, &made.id, made.start, made.end)
            }
        }
    }
}

/// The round-robin of the Chaos Crafter's events ([`EventSchedule::rounds`]).
struct Rounds<'s> {
    categories: &'s [Vec<String>],
    left: Vec<VecDeque<&'s str>>,
    next: usize,
}

impl<'s> Iterator for Rounds<'s> {
    type Item = &'s str;

    /// The next category's next event that has not run, from the category after the last one
    /// drawn; once every one ran, the round starts over with all.
    fn next(&mut self) -> Option<&'s str> {
        let count = self.left.len();
        for _ in 0..2 {
            for step in 0..count {
                let category = (self.next + step) % count;
                if let Some(event) = self.left[category].pop_front() {
                    self.next = category + 1;
                    return Some(event);
                }
            }
            let all = self.categories.iter();
            let fresh = |events: &'s Vec<String>| events.iter().map(String::as_str).collect();
            self.left = all.map(fresh).collect();
        }
        None
    }
}

/// The element `placed` stands for, of the `captured` lists.
fn element<'a>(captured: &[Vec<Value<'a>>], placed: &'a Placed) -> Value<'a> {
    match placed {
        Placed::Kept((list, index)) => captured[*list][*index].clone(),
        Placed::Made(made) => remade(&captured[made.from.0][made.from.1], made),
    }
}

/// The elements of the top object's list `number`: f1's map values in order, the others'
/// vector items; `None` when it holds no such list.
fn elements<'a>(top: &Object<'a>, number: usize) -> Option<Vec<Value<'a>>> {
    match (top.get(number as u64)?, number) {
        (Value::Map { entries, .. }, LIVE) => {
            Some(entries.iter().map(|(_, v)| v.clone()).collect())
        }
        (Value::Vector { items, .. }, SLOTS | PAST | EXPIRIES) => Some(items.clone()),
        _ => None,
    }
}

/// The section of an element that holds the class and the event (its first).
fn head<'v, 'a>(element: &'v Value<'a>) -> Option<&'v Object<'a>> {
    match element {
        Value::Sections(sections) => sections.first(),
        Value::Object(object) => Some(object),
        _ => None,
    }
}

/// The event of the element `element`; an empty slot's id and times are empty.
fn row(element: &Value<'_>) -> Option<Row> {
    let head = head(element)?;
    let class = head.str(0)?.to_owned();
    let base = head.get(1)?.as_object()?;
    let time = |number| {
        let at = base.get(number)?.as_object()?.get(0)?;
        match at {
            Value::Fixed64(ms) => Some(*ms as i64),
            _ => None,
        }
    };
    Some(Row {
        class,
        id: base.str(0).unwrap_or_default().to_owned(),
        start: time(1).unwrap_or_default(),
        end: time(2).unwrap_or_default(),
    })
}

/// `element` with `made`'s id, window and icon: the event's fields 0 to 2 and 3's f2, and its
/// class's text fields that held the old id.
fn remade<'a>(element: &Value<'a>, made: &'a Made) -> Value<'a> {
    let mut element = element.clone();
    let head = match &mut element {
        Value::Sections(sections) => sections.first_mut(),
        Value::Object(object) => Some(object),
        _ => None,
    };
    let Some(head) = head else {
        return element;
    };
    let mut based = false;
    let mut old = None;
    for field in &mut head.fields {
        match &mut field.value {
            Value::Object(base) if field.number == 1 && !based => {
                based = true;
                old = base.str(0);
                set(base, 0, Value::Bytes(made.id.as_bytes()));
                for (number, ms) in [(1, made.start), (2, made.end)] {
                    let time = Object {
                        fields: vec![Field {
                            number: 0,
                            value: Value::Fixed64(ms as u64),
                        }],
                    };
                    set(base, number, Value::Object(time));
                }
                if let (Some(icon), Some(Value::Object(shown))) = (&made.icon, field_mut(base, 3)) {
                    set(shown, 2, Value::Bytes(icon.as_bytes()));
                }
            }
            Value::Bytes(text) if based && old.is_some_and(|old| old.as_bytes() == *text) => {
                *text = made.id.as_bytes();
            }
            _ => {}
        }
    }
    element
}

fn field_mut<'v, 'a>(object: &'v mut Object<'a>, number: u64) -> Option<&'v mut Value<'a>> {
    let field = object
        .fields
        .iter_mut()
        .find(|field| field.number == number)?;
    Some(&mut field.value)
}

/// Sets `object`'s first field `number` to `value`, or adds it.
fn set<'a>(object: &mut Object<'a>, number: u64, value: Value<'a>) {
    match field_mut(object, number) {
        Some(field) => *field = value,
        None => object.fields.push(Field { number, value }),
    }
}

/// The kind of a Luxion event: its id's first word after [`LUXION`].
fn luxion_kind(id: &str) -> Option<&str> {
    let rest = id.strip_prefix(LUXION)?;
    rest.split('_').next().filter(|kind| !kind.is_empty())
}

/// An even draw below `count` (at least 1) from `seed`.
fn pick(seed: u64, count: usize) -> usize {
    (splitmix64(seed) % count.max(1) as u64) as usize
}

/// FNV-1a of `text`, a seed that stays the same from build to build.
fn fnv(text: &str) -> u64 {
    let step = |hash: u64, byte: &u8| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
    text.as_bytes().iter().fold(0xcbf2_9ce4_8422_2325, step)
}

/// Captured-form schedules made up for tests.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// A made-up event in the captured form: the class, `{0: id, 1: {0: start}, 2: {0: end}, 3:
    /// {0: "", 1: "", 2: icon}, 4: 0.0, 5: {0: 0}}`, a Chaos Chest's own fields 2 to 4 with its
    /// id in f3, then an empty section.
    pub(crate) fn event<'a>(
        class: &'a str,
        id: &'a str,
        window: [i64; 2],
        icon: &'a str,
    ) -> Value<'a> {
        let text = |number, text: &'a str| Field {
            number,
            value: Value::Bytes(text.as_bytes()),
        };
        let object = |number, fields| Field {
            number,
            value: Value::Object(Object { fields }),
        };
        let time = |number, ms: i64| {
            object(
                number,
                vec![Field {
                    number: 0,
                    value: Value::Fixed64(ms as u64),
                }],
            )
        };
        let base = vec![
            text(0, id),
            time(1, window[0]),
            time(2, window[1]),
            object(3, vec![text(0, ""), text(1, ""), text(2, icon)]),
            Field {
                number: 4,
                value: Value::Fixed32(0),
            },
            object(
                5,
                vec![Field {
                    number: 0,
                    value: Value::Varint(0),
                }],
            ),
        ];
        let mut fields = vec![text(0, class), object(1, base)];
        if class == CHAOS_CHEST {
            fields.extend([text(2, ""), text(3, id), text(4, "")]);
        }
        Value::Sections(vec![Object { fields }, Object::default()])
    }

    /// An empty Welcome slot as captured: `{0: "null", 1: {}}`.
    pub(crate) fn null() -> Value<'static> {
        Value::Object(Object {
            fields: vec![
                Field {
                    number: 0,
                    value: Value::Bytes(NULL.as_bytes()),
                },
                Field {
                    number: 1,
                    value: Value::Object(Object::default()),
                },
            ],
        })
    }

    /// The id and window of each event in a 0x2FA body's lists, f0 to f3 (an empty slot's: "",
    /// 0, 0).
    pub(crate) fn lists(body: &[u8]) -> Vec<Vec<(String, i64, i64)>> {
        let doc = binfab::parse_sections(body);
        let top = &doc.sections[0];
        let read = |number| {
            let rows = elements(top, number)
                .unwrap()
                .into_iter()
                .map(|e| row(&e).unwrap());
            rows.map(|row| (row.id, row.start, row.end)).collect()
        };
        (0..4).map(read).collect()
    }

    /// A 0x2FA body of these lists in the captured form.
    pub(crate) fn body(
        slots: Vec<Value<'_>>,
        live: Vec<Value<'_>>,
        past: Vec<Value<'_>>,
    ) -> Vec<u8> {
        let element = binfab::Element::Composite(2);
        let vector = |number, items| Field {
            number,
            value: Value::Vector {
                items,
                element,
                header_extra: 0,
            },
        };
        let entries = live
            .into_iter()
            .enumerate()
            .map(|(key, value)| (key as u64, value));
        let map = Field {
            number: 1,
            value: Value::Map {
                entries: entries.collect(),
                element,
                header_extra: 0,
            },
        };
        let fields = vec![
            vector(0, slots),
            map,
            vector(2, past),
            vector(3, Vec::new()),
        ];
        binfab::encode_sections(&[Object { fields }])
    }
}

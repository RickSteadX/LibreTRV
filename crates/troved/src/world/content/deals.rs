//! The store's Deals tab (shop design section 6.1), each player its own list ([`DealBook::view`]).
//! A deal of a group takes its group's turns: the weekly deal of each week, the flash deal of each
//! flash turn for its first hours, the daily deal of each of the player's days (from its first
//! look after the last ended, kept in its [`Deals`]; numbered by the days from the epoch to that
//! look) for its first hours, the rows of a group in turn in file order; a once or recurring deal
//! is listed always. A product of the tab of no group is a standing pack, or with a window
//! (`from`, `until`) a limited one. A claimed deal leaves its player's list until its group's next
//! turn, a recurring one until the player's next day, a once one for good; a pack stays
//! ([`DealBook::claim`]). Turns roll when they are looked at, so that no deal or group key listed
//! ever has 0 seconds left or less: the client asks for the tab again when its first one ends
//! (FACT `FUN_140382e00`).
//!
//! The tab's answer is `HandleDealsExpirations` with `StoreDealExpirations {f0 the ids, f1 their
//! seconds left}` (FACT `FUN_140873ae0`): the book's product ids in its order, then the data's
//! group keys, the day's, the flash turn's and the power-rank deals', `f32::MAX` for no end
//! (OBSERVED, 12 of 12), in one frame before the book ([`DealBook::answer`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tracing::warn;
use trove_entity::{BuildError, ObjectBuilder, Val};

use super::catalog::Product;
use super::sales::Sales;
use super::store::book_of;

/// The Deals tab (FACT, the tab list `FUN_14037f880`).
pub const DEALS: &str = "DAILY_DEALS";

/// An hour, in milliseconds.
const HOUR_MS: i64 = 3_600_000;

/// A deal's group, a Deals row's `deal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    /// One deal a week.
    Weekly,
    /// One deal a flash turn, for its first hours.
    Flash,
    /// One deal a day of the player's, for its first hours.
    Daily,
    /// Listed until claimed, then never again.
    Once,
    /// Listed until claimed, then again from the player's next day.
    Recurring,
}

/// The deals row of data/store.yaml: the groups' turns and the expirations' group keys.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DealsRow {
    /// The weekly deals' turns.
    pub weekly: TurnsRow,
    /// The flash deals' turns.
    pub flash: TurnsRow,
    /// The daily deals' turns, each player's own.
    pub daily: TurnsRow,
    /// The power-rank deals' key, which never ends.
    pub progression: String,
    /// Its source.
    #[expect(dead_code, reason = "the row's source is for the file's readers")]
    pub src: String,
}

/// A group's turns.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurnsRow {
    /// Its key in the expirations; none when empty.
    #[serde(default)]
    pub key: String,
    /// When a turn began, RFC 3339; none for the daily turns, each player's.
    pub from: Option<String>,
    /// A turn's hours.
    pub every: u32,
    /// The hours from a turn's start that its deal is listed; the whole turn when none.
    pub live: Option<u32>,
    /// Its source.
    #[expect(dead_code, reason = "the row's source is for the file's readers")]
    pub src: String,
}

/// A player's deals, as its profile keeps them (design section 6.1).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deals {
    /// When its day began, Unix milliseconds: its first look at the tab after the last ended.
    #[serde(default)]
    pub daily_roll_ms: Option<i64>,
    /// The deals it claimed, each to when it stays out of its list, Unix milliseconds, or for good.
    #[serde(default)]
    pub claimed: BTreeMap<String, Option<i64>>,
}

/// The Unix milliseconds of the RFC 3339 time `text`; `None` when it does not read.
pub(super) fn unix_ms(text: &str) -> Option<i64> {
    let at = OffsetDateTime::parse(text, &Rfc3339).ok()?;
    i64::try_from(at.unix_timestamp_nanos() / 1_000_000).ok()
}

/// Whether the window `[from, until]`, Unix milliseconds, each end `None` for none, holds `now`.
pub(super) fn open([from, until]: [Option<i64>; 2], now: i64) -> bool {
    from.is_none_or(|from| from <= now) && until.is_none_or(|until| now < until)
}

/// A group's turns, in milliseconds.
#[derive(Debug, Clone, Copy)]
struct Turns {
    from: i64,
    every: i64,
    live: i64,
}

/// The turn that holds a time.
#[derive(Debug, Clone, Copy)]
struct Turn {
    /// Its number from the first.
    number: i64,
    /// When it ends.
    end: i64,
    /// When its deal stops being listed.
    live_until: i64,
}

impl Turns {
    /// The turns of `row` from `from`, Unix milliseconds; `None` for a turn of no hours.
    fn of(row: &TurnsRow, from: i64) -> Option<Self> {
        let every = i64::from(row.every) * HOUR_MS;
        let live = row.live.map_or(every, |live| i64::from(live) * HOUR_MS);
        (every > 0).then_some(Self { from, every, live })
    }

    /// The turns of `row`, from its `from`; `None` without one that reads (warned).
    fn fixed(row: &TurnsRow) -> Option<Self> {
        let from = row.from.as_deref()?;
        let Some(from) = unix_ms(from) else {
            warn!(%from, "a deals' turn of a time that does not read; its deals are not listed");
            return None;
        };
        Self::of(row, from)
    }

    fn at(self, now: i64) -> Turn {
        let number = (now - self.from).div_euclid(self.every);
        let start = self.from + number * self.every;
        Turn {
            number,
            end: start + self.every,
            live_until: start + self.live,
        }
    }

    /// The player's day of the daily turns that began at their `from`: numbered by the days from
    /// the epoch to its start, so that the group's rows take the days in turn.
    fn day(self) -> Turn {
        Turn {
            number: self.from.div_euclid(self.every),
            end: self.from + self.every,
            live_until: self.from + self.live,
        }
    }
}

/// How long a claim keeps a deal out of its player's list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Out {
    /// Not at all: a pack.
    Not,
    /// Until then, Unix milliseconds.
    Until(i64),
    /// For good.
    Forever,
}

/// One product of the Deals tab, built.
#[derive(Debug, Clone)]
struct Deal {
    id: String,
    group: Option<Group>,
    /// Its place among its group's rows, and how many they are.
    turn: (usize, usize),
    window: [Option<i64>; 2],
    offer: Val,
    granted: Option<Val>,
}

impl Deal {
    /// Whether it is its group's deal of turn `number`.
    fn takes(&self, number: i64) -> bool {
        let (place, rows) = self.turn;
        let rows = i64::try_from(rows).unwrap_or(i64::MAX);
        usize::try_from(number.rem_euclid(rows)).is_ok_and(|turn| turn == place)
    }
}

/// A deal of a player's list ([`DealView`]).
#[derive(Debug, Clone, Copy)]
struct Listed {
    index: usize,
    ends: Option<i64>,
    out: Out,
}

/// A player's Deals tab at a time ([`DealBook::view`]).
#[derive(Debug, Clone)]
pub struct DealView {
    /// Its deals then: its day rolled, the claims that ended dropped; `None` when they did not
    /// read, its list then holding no deal of a group.
    pub state: Option<Deals>,
    listed: Vec<Listed>,
    /// The ends of the book's group keys, in their order.
    groups: [Option<i64>; 3],
    /// When it is, Unix milliseconds.
    pub(crate) now: i64,
}

/// The Deals tab's products and their groups' turns (module docs).
#[derive(Debug, Clone, Default)]
pub struct DealBook {
    deals: Vec<Deal>,
    weekly: Option<Turns>,
    flash: Option<Turns>,
    daily: TurnsRow,
    keys: [String; 3],
    sales: Sales,
}

impl DealBook {
    /// The book of the products `deals`, each with its offer and its entitlement, in book order,
    /// the turns of `row`, and its prices those of `sales`.
    pub(super) fn new(
        row: &DealsRow,
        deals: Vec<(&Product, Val, Option<Val>)>,
        sales: Sales,
    ) -> Self {
        let mut counts = BTreeMap::<Option<Group>, usize>::new();
        let places: Vec<usize> = deals
            .iter()
            .map(|(product, ..)| {
                let count = counts.entry(product.deal).or_default();
                *count += 1;
                *count - 1
            })
            .collect();
        let deals = deals.into_iter().zip(places);
        let deals = deals.map(|((product, offer, granted), place)| Deal {
            id: product.id.clone(),
            group: product.deal,
            turn: (place, counts[&product.deal]),
            window: product.window,
            offer,
            granted,
        });
        let keys = [&row.daily.key, &row.flash.key, &row.progression].map(String::clone);
        Self {
            deals: deals.collect(),
            weekly: Turns::fixed(&row.weekly),
            flash: Turns::fixed(&row.flash),
            daily: row.daily.clone(),
            keys,
            sales,
        }
    }

    /// How many products the tab has.
    pub(super) fn len(&self) -> usize {
        self.deals.len()
    }

    /// The list of the player of the deals `state` at `now`, Unix milliseconds (module docs);
    /// `state` `None` for deals that did not read.
    #[must_use]
    pub fn view(&self, state: Option<&Deals>, now: i64) -> DealView {
        let mut state = state.cloned();
        let day_ms = i64::from(self.daily.every) * HOUR_MS;
        if let Some(state) = &mut state {
            if state.daily_roll_ms.is_none_or(|roll| roll + day_ms <= now) {
                state.daily_roll_ms = Some(now);
            }
            state
                .claimed
                .retain(|_, until| until.is_none_or(|until| until > now));
        }
        let rolled = state.as_ref().and_then(|state| state.daily_roll_ms);
        let day = rolled
            .and_then(|from| Turns::of(&self.daily, from))
            .map(Turns::day);
        let turn = |group| match group {
            Group::Weekly => self.weekly.map(|turns| turns.at(now)),
            Group::Flash => self.flash.map(|turns| turns.at(now)),
            Group::Daily => day,
            Group::Once | Group::Recurring => None,
        };
        let claimed = |id: &str| state.as_ref().is_none_or(|s| s.claimed.contains_key(id));
        let mut listed = Vec::new();
        for (index, deal) in self.deals.iter().enumerate() {
            let shown = match deal.group {
                None => open(deal.window, now).then_some((deal.window[1], Out::Not)),
                Some(_) if claimed(&deal.id) => None,
                Some(Group::Once) => Some((None, Out::Forever)),
                Some(Group::Recurring) => {
                    Some((None, day.map_or(Out::Forever, |d| Out::Until(d.end))))
                }
                Some(group) => turn(group)
                    .filter(|turn| now < turn.live_until && deal.takes(turn.number))
                    .map(|turn| (Some(turn.live_until), Out::Until(turn.end))),
            };
            if let Some((ends, out)) = shown {
                listed.push(Listed { index, ends, out });
            }
        }
        let flash = self.flash.map(|turns| turns.at(now).end);
        DealView {
            state,
            listed,
            groups: [day.map(|day| day.end), flash, None],
            now,
        }
    }

    /// The deal `id` of `view`'s list.
    fn listed<'v>(&self, view: &'v DealView, id: &str) -> Option<&'v Listed> {
        let mut listed = view.listed.iter();
        listed.find(|listed| self.deals[listed.index].id == id)
    }

    /// Whether `view` lists the deal `id`.
    #[must_use]
    pub fn lists(&self, view: &DealView, id: &str) -> bool {
        self.listed(view, id).is_some()
    }

    /// The deals of `view`'s player once it claims the deal `id` its list holds; `None` for a
    /// pack, which stays, for a deal it does not list, and for deals that did not read.
    #[must_use]
    pub fn claim(&self, view: &DealView, id: &str) -> Option<Deals> {
        let until = match self.listed(view, id)?.out {
            Out::Not => return None,
            Out::Until(until) => Some(until),
            Out::Forever => None,
        };
        let mut state = view.state.clone()?;
        state.claimed.insert(id.to_owned(), until);
        Some(state)
    }

    /// Whether a flash turn's deal is live at `now`, Unix milliseconds: 0xA6 f14, the store
    /// button's deal animation (FACT), told to every player alike (ours).
    #[must_use]
    pub fn flash_live(&self, now: i64) -> bool {
        let rows = self
            .deals
            .iter()
            .any(|deal| deal.group == Some(Group::Flash));
        rows && self
            .flash
            .is_some_and(|turns| now < turns.at(now).live_until)
    }

    /// The answer to `view`'s player's `RequestProductList` of the tab (module docs):
    /// `StoreDealExpirations` and the `MTXMetadataBook` of what its list holds, at its prices then.
    ///
    /// # Errors
    ///
    /// [`BuildError`] when the component schema refuses a field, which a unit test rules out for
    /// the committed schema.
    pub fn answer(&self, view: &DealView) -> Result<(Vec<u8>, Vec<u8>), BuildError> {
        let deals = view.listed.iter().map(|listed| &self.deals[listed.index]);
        let ends = view.listed.iter().map(|listed| listed.ends);
        let keys = self
            .keys
            .iter()
            .zip(view.groups)
            .filter(|(key, _)| !key.is_empty());
        let (keys, groups): (Vec<&String>, Vec<Option<i64>>) = keys.unzip();
        let ids = deals.clone().map(|deal| &deal.id).chain(keys);
        #[allow(clippy::cast_precision_loss)] // seconds left of a turn, within a few days
        let seconds = ends
            .chain(groups)
            .map(|end| end.map_or(f32::MAX, |end| (end - view.now) as f32 / 1000.0));
        let mut expirations = ObjectBuilder::new("StoreDealExpirations")?;
        expirations
            .set(0, Val::List(ids.map(|id| Val::Str(id.clone())).collect()))?
            .set(1, Val::List(seconds.map(Val::F32).collect()))?;
        let priced = |deal: &Deal| self.sales.priced(&deal.offer, &deal.id, DEALS, view.now);
        let offers = deals.clone().map(priced).collect();
        let entitlements = deals.filter_map(|deal| deal.granted.clone()).collect();
        Ok((expirations.encode(), book_of(DEALS, offers, entitlements)?))
    }
}

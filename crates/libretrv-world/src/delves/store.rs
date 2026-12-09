//! An account's delve record, kept in its profile's `extra` under [`DELVES_KEY`]. Every field the
//! delve units keep per account is declared here; each unit reads and writes its own:
//!
//! | field | what | written by |
//! |---|---|---|
//! | `private` | the private pair, one an account (OBSERVED) | tier updates, `/delve rating` |
//! | `public` | a public pair per class, by wire number (FACT) | tier updates, `/delve rating` |
//! | `deepest` | the deepest depth per kind | the tier's end |
//! | `completions` | DelvePlayerData f5 Minor, f6 Major (f9 = Major + 3, OBSERVED) | boss deaths |
//! | `boards` | the DelveDepth boards' best per board id and period | the boards' post |
//! | `vault` | the week's 0x272 f2 vault entries | the heavy chest, the vault key |
//! | `records` | the week's 0x272 f3, f4 and f5 records | the tier's end (D6c) |
//! | `throttle` | own 0x2f0 f1, the world-creation throttle | the gateway, the delve entry |
//! | `worlds` | own 0x2f0 f0, the delve worlds entered last | the delve entry |
//!
//! A pair never rated reads the data's default (data/delves/rating.yaml), so a new default reaches
//! every account that has none of its own.

use std::collections::BTreeMap;

use libretrv_store::{AccountId, Store, StoreError};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::rating::{Pair, RatingData};
use crate::DelveKind;

/// The key of an account's [`DelveRecord`] in its profile's `extra` (trvd's structure).
pub const DELVES_KEY: &str = "delves";

/// An account's delve record (module docs).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DelveRecord {
    /// The private pair; `None` until rated, the data's default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub private: Option<Pair>,
    /// The public pairs by class wire number; a class without one has the data's default.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub public: BTreeMap<i64, Pair>,
    /// The deepest depth reached per kind, 0 for none.
    pub deepest: ByKind<u32>,
    /// The completion counts DelvePlayerData shows.
    pub completions: Completions,
    /// The DelveDepth boards' best by board id (2014 private, 2024 public).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub boards: BTreeMap<i64, BoardBest>,
    /// The week's vault entries.
    pub vault: VaultWeek,
    /// The week's own 0x272 records (D6c).
    pub records: RecordsWeek,
    /// The world-creation throttle.
    pub throttle: Throttle,
    /// The ids of the delve worlds entered last, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub worlds: Vec<i64>,
}

impl DelveRecord {
    /// `account`'s record; the default when it has none.
    ///
    /// # Errors
    ///
    /// The store's error, or [`StoreError::Corrupt`] for a record that does not read: it is never
    /// taken for the default, which a save would write over it.
    pub fn load(store: &mut Store, account: AccountId) -> Result<Self, StoreError> {
        let Some(stored) = store.profile().extra(account, DELVES_KEY)? else {
            return Ok(Self::default());
        };
        Self::deserialize(stored).map_err(|error| {
            StoreError::Corrupt(format!("{DELVES_KEY} of account {account}: {error}"))
        })
    }

    /// Writes the record as `account`'s, keeping the rest of its `extra`.
    ///
    /// # Errors
    ///
    /// The store's error.
    pub fn save(&self, store: &mut Store, account: AccountId) -> Result<(), StoreError> {
        let value = self.value()?;
        store.profile().set_extras(account, &[(DELVES_KEY, &value)])
    }

    /// The record as `extra` keeps it, for a commit that writes it with other changes
    /// (`Profiles::set_extras_with_items`).
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] for a record serde cannot write (none: its maps have number keys).
    pub fn value(&self) -> Result<Value, StoreError> {
        serde_json::to_value(self)
            .map_err(|error| StoreError::Corrupt(format!("{DELVES_KEY}: {error}")))
    }

    /// The pair a delve of `kind` rates a player of class `class` (wire number) on: the private
    /// pair whatever the class, or the class's public pair; the data's default for one never rated.
    /// `None` for a Challenge delve.
    #[must_use]
    pub fn pair(&self, kind: DelveKind, class: i64, data: &RatingData) -> Option<Pair> {
        let pair = match kind {
            DelveKind::Private => self.private,
            DelveKind::Public => self.public.get(&class).copied(),
            DelveKind::Challenge => return None,
        };
        Some(pair.unwrap_or_else(|| data.default_pair()))
    }

    /// Keeps `pair` as the one a delve of `kind` rates class `class` on ([`DelveRecord::pair`]);
    /// `false` for a Challenge delve, which keeps none.
    pub fn set_pair(&mut self, kind: DelveKind, class: i64, pair: Pair) -> bool {
        match kind {
            DelveKind::Private => self.private = Some(pair),
            DelveKind::Public => {
                self.public.insert(class, pair);
            }
            DelveKind::Challenge => return false,
        }
        true
    }

    /// Keeps `depth` as the deepest of `kind` when it is deeper; whether it was.
    pub fn reach(&mut self, kind: DelveKind, depth: u32) -> bool {
        let Some(deepest) = self.deepest.get_mut(kind) else {
            return false;
        };
        let deeper = depth > *deepest;
        if deeper {
            *deepest = depth;
        }
        deeper
    }

    /// Posts `value` to board `board` for the period ending at `ends` (Unix ms): kept when the
    /// board has none for that period or a lower one; whether it was.
    pub fn post(&mut self, board: i64, value: f64, ends: i64) -> bool {
        let best = BoardBest { ends, value };
        match self.boards.get_mut(&board) {
            Some(kept) if kept.ends == ends && kept.value >= value => false,
            Some(kept) => {
                *kept = best;
                true
            }
            None => {
                self.boards.insert(board, best);
                true
            }
        }
    }

    /// Board `board`'s best in the period of `now` (Unix ms); `None` without one (the client's
    /// −1.0).
    #[must_use]
    pub fn best(&self, board: i64, now: i64) -> Option<f64> {
        let best = self.boards.get(&board)?;
        (best.ends > now).then_some(best.value)
    }

    /// Adds world `world` to the list, dropping the oldest past `keep` (0x2f0 f0; OBSERVED 21).
    pub fn remember_world(&mut self, world: i64, keep: usize) {
        self.worlds.push(world);
        let over = self.worlds.len().saturating_sub(keep);
        self.worlds.drain(..over);
    }
}

/// A value per delve kind with a rating (a Challenge delve keeps none).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ByKind<T> {
    /// A private delve's.
    pub private: T,
    /// A public delve's.
    pub public: T,
}

impl<T> ByKind<T> {
    /// The value of `kind`; `None` for a Challenge delve.
    #[must_use]
    pub const fn get(&self, kind: DelveKind) -> Option<&T> {
        match kind {
            DelveKind::Private => Some(&self.private),
            DelveKind::Public => Some(&self.public),
            DelveKind::Challenge => None,
        }
    }

    /// The value of `kind` to change; `None` for a Challenge delve.
    pub fn get_mut(&mut self, kind: DelveKind) -> Option<&mut T> {
        match kind {
            DelveKind::Private => Some(&mut self.private),
            DelveKind::Public => Some(&mut self.public),
            DelveKind::Challenge => None,
        }
    }
}

/// The completion counts DelvePlayerData f5 and f6 show (OBSERVED: each +1 a boss, sent with the
/// next record). The karma slots `DelveCompletionMinor` and `DelveCompletionMajor` count the same.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Completions {
    /// f5.
    pub minor: u32,
    /// f6.
    pub major: u32,
}

/// A DelveDepth board's best in a period.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardBest {
    /// When its period ends, Unix ms.
    pub ends: i64,
    /// The best value posted in it.
    pub value: f64,
}

/// A vault entry of 0x272 f2 (field per field).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultEntry {
    /// f0: the week's index.
    pub index: i64,
    /// f1: its kind.
    pub kind: i64,
    /// f2: the heavy chest's boss frame, Unix ms.
    pub at_ms: i64,
    /// f3: whether its key opened the vault.
    pub opened: bool,
}

/// The vault entries of one week, which end with it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VaultWeek {
    /// When the week ends, Unix ms.
    pub ends: i64,
    /// Its entries, in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<VaultEntry>,
}

impl VaultWeek {
    /// The entries of the week of `now` (Unix ms); none once it ended.
    #[must_use]
    pub fn entries(&self, now: i64) -> &[VaultEntry] {
        if self.ends > now { &self.entries } else { &[] }
    }

    /// Adds `entry` at `now` to the week ending at `ends`, the entries of an ended week dropped
    /// first.
    pub fn push(&mut self, entry: VaultEntry, now: i64, ends: i64) {
        if self.ends <= now {
            self.entries.clear();
        }
        self.ends = ends;
        self.entries.push(entry);
    }

    /// Marks every entry of index `index` opened, in the week of `now`; whether one was.
    pub fn open(&mut self, index: i64, now: i64) -> bool {
        if self.ends <= now {
            return false;
        }
        let mut opened = false;
        for entry in self.entries.iter_mut().filter(|entry| entry.index == index) {
            entry.opened = true;
            opened = true;
        }
        opened
    }
}

/// A record of the own 0x272's f3, f4 and f5 maps: {f0 seconds, f1 depth, f2 the boss frame's
/// Unix ms} (OBSERVED; the class's f0 default 10800.0 the boards' horizon).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Best {
    /// f0, the seconds, as the client's f32.
    pub seconds: f32,
    /// f1, the depth.
    pub depth: u32,
    /// f2, Unix ms.
    pub at_ms: i64,
}

impl Best {
    /// Whether it beats `kept` as a deepest: deeper, or as deep and quicker.
    #[must_use]
    pub fn deeper(&self, kept: &Self) -> bool {
        (self.depth, -self.seconds) > (kept.depth, -kept.seconds)
    }

    /// Whether it beats `kept` as a fastest: quicker, or as quick and deeper.
    #[must_use]
    pub fn quicker(&self, kept: &Self) -> bool {
        (-self.seconds, self.depth) > (-kept.seconds, kept.depth)
    }
}

/// The own 0x272's delve records of one week, by their keys, which end with it (D6c; INFERRED the
/// week: the capture's first private record of its week came as a new entry though the account had
/// delved before).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordsWeek {
    /// When the week ends, Unix ms.
    pub ends: i64,
    /// f3: the three tiers to a vault, the fastest and the deepest of each kind.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub three: BTreeMap<u64, Best>,
    /// f4: the deepest tier of each kind.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub depth: BTreeMap<u64, Best>,
    /// f5: the deepest public tier by class and representation.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub class: BTreeMap<u64, Best>,
}

impl RecordsWeek {
    /// The records of the week of `now` (Unix ms); none once it ended.
    #[must_use]
    pub fn at(&self, now: i64) -> Self {
        if self.ends > now {
            self.clone()
        } else {
            Self::default()
        }
    }

    /// Starts the week ending at `ends` at `now`, the records of an ended week dropped.
    pub fn begin(&mut self, now: i64, ends: i64) {
        if self.ends <= now {
            *self = Self::default();
        }
        self.ends = ends;
    }
}

/// Keeps `best` under `key` of `map` when it has none or `beats` the one kept; whether it did.
pub fn keep(
    map: &mut BTreeMap<u64, Best>,
    key: u64,
    best: Best,
    beats: fn(&Best, &Best) -> bool,
) -> bool {
    let kept = map.get(&key).is_none_or(|kept| beats(&best, kept));
    if kept {
        map.insert(key, best);
    }
    kept
}

/// A world-creation throttle's bucket: its cap (0x2f0 f1 f0) and the seconds it takes to drain from
/// full (f1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bucket {
    /// The cap.
    pub cap: f32,
    /// The seconds to drain the cap.
    pub period_s: f32,
}

/// Own 0x2f0 f1, the world-creation throttle: a leaky bucket (FACT `FUN_140685fd0`,
/// `FUN_140258c80`, `FUN_140258f20`). The cap and period are the caller's data unless the record
/// holds its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Throttle {
    /// f0, the account's own cap; `None` for the data's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cap: Option<f32>,
    /// f1, the account's own period; `None` for the data's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period_s: Option<f32>,
    /// f2: when `level` was last set, Unix ms.
    pub at_ms: i64,
    /// f3: the level then.
    pub level: f32,
}

impl Throttle {
    /// The bucket in force: the record's own cap and period, else `data`'s.
    #[must_use]
    pub fn bucket(&self, data: Bucket) -> Bucket {
        Bucket {
            cap: self.cap.unwrap_or(data.cap),
            period_s: self.period_s.unwrap_or(data.period_s),
        }
    }

    /// The level at `now` (Unix ms): f3 less cap/period a second since f2, never below 0.
    #[must_use]
    pub fn level_at(&self, now: i64, data: Bucket) -> f32 {
        let Bucket { cap, period_s } = self.bucket(data);
        let elapsed = now.saturating_sub(self.at_ms).max(0) as f64 / 1000.0;
        let drained = elapsed * f64::from(cap) / f64::from(period_s);
        (f64::from(self.level) - drained).max(0.0) as f32
    }

    /// Whether a world may be made at `now`: refused while the cap is below the level + 1.
    #[must_use]
    pub fn allows(&self, now: i64, data: Bucket) -> bool {
        self.bucket(data).cap >= self.level_at(now, data) + 1.0
    }

    /// Seconds until a world may be made: (level + 1 − cap)/(cap/period), 0 when it may now. The
    /// throttled sign shows the minutes rounded up.
    #[must_use]
    pub fn wait_s(&self, now: i64, data: Bucket) -> f32 {
        let Bucket { cap, period_s } = self.bucket(data);
        ((self.level_at(now, data) + 1.0 - cap) / (cap / period_s)).max(0.0)
    }

    /// The gateway placement's write: f3 the level at `now`, f2 `now` (OBSERVED: f3 0.0, f2 the
    /// placement).
    pub fn settle(&mut self, now: i64, data: Bucket) {
        self.level = self.level_at(now, data);
        self.at_ms = now;
    }

    /// A delve entry's write: one world more, f3 the level at `now` + 1, f2 `now` (OBSERVED: f3 1.0
    /// after a placement).
    pub fn touch(&mut self, now: i64, data: Bucket) {
        self.level = self.level_at(now, data) + 1.0;
        self.at_ms = now;
    }
}

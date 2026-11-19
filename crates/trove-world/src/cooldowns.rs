//! A player's ability cooldowns (docs/abilities-plan.md step 2;
//! docs/research/abilities-icemage.md section 3.5).
//!
//! The client's component 0x112 (registry index 137, the owner's alone) holds in field 2 a map
//! from an item's prefab path to an entry, and runs the same code on the authority and on the own
//! client (FACT, note section 3.5). [`Cooldowns`] is troved's copy, the authority's. An entry
//! ([`Cooldown`]) holds, with its wire fields:
//!
//! | Field | Entry | Its value in the exe |
//! |---|---|---|
//! | f0 | the path, the map's key | +0x68 |
//! | f2 | [`Cooldown::duration`] | +0xb0 |
//! | f3 | [`Cooldown::vfx`], the ready VFX | +0xe0 |
//! | f4 | [`Cooldown::sound`], the ready sound | +0x128 |
//! | f5 | [`Cooldown::remaining`] | +0x200, a replicated copy of +0x208 |
//! | f6 | [`Cooldown::charges`] left | +0x1d0, a replicated copy of +0x210 |
//! | f7 | [`Cooldown::maximum`] charges | +0x170 |
//! | f8 | [`Cooldown::no_reduction`] | +0x1a0 |
//!
//! (FACT, the entry's reader `FUN_14065d3e0` against the writes of `FUN_14065ca10`.) The rules,
//! FACT:
//!
//! - A start ([`Cooldowns::start`], `FUN_14065ca10`) with a duration above 0 makes a missing entry
//!   with all its charges (`no_reduction` from the item's tag `nocooldownreduction`, which the
//!   caller reads). With a charge left and nothing remaining, the remaining time becomes the
//!   duration and the duration, the VFX and the sound are written; then a charge is spent. So the
//!   strings are written only while nothing remains, and a duration of 0 or less makes nothing
//!   (0xBA's f19 of 0).
//! - The check ([`Cooldowns::ready`], `FUN_14065c770`): an item is cooling down while its entry
//!   has no charge left and time remaining.
//! - The tick ([`Cooldowns::tick`], `FUN_14065ce70`) lowers the remaining time by dt × stat 18
//!   CooldownSpeed × 0.01, or by dt alone with `no_reduction`. At 0 or below a charge comes back;
//!   below the maximum the timer restarts at the duration, and at the maximum the entry completes
//!   ([`Completion`], which the authority sends as `CooldownComplete (path, vfx, sound)`) and is
//!   erased.
//!
//! - A change ([`Cooldowns::change`], `FUN_1406f78e0`) of an entry with time remaining makes it
//!   (remaining + add) × multiply. It stops at the duration (FACT, `FUN_14065c880`), or lengthens
//!   it when it may (INFERRED: the census says f5 sets it, `FUN_14065c900` is unread, and only
//!   battle royale's hookshot items hold f5 1). Below 0 it is left for the next tick, which gives
//!   the charge and restarts at the full duration, nothing carried.
//!
//! A start gives what a 0x112 op 1 needs ([`Started`]): the whole entry with its remaining time,
//! since an op 1 replaces the entry with a fresh default whose f5 is −1 (INFERRED, note section
//! 3.5). So only the start that makes an entry is an op 1; a charge spent on a live one is an op 2
//! of f5 and f6 (OBSERVED: 15 of `boomerang_bow`'s 21 casts in the Boomeranger capture).
//!
//! # The class switch
//!
//! A switch (`FUN_1406479d0`, FACT) first clears the VFX and sound of every entry
//! (`FUN_14065c2a0`), then, for each of the bar's slots 1, 2 and 3, starts the slot's item at its
//! own cooldown, or 4 s when that is 4 s or less, with one charge; it skips a locked item (its
//! 0x68 field 1) and one without a use component, which the caller leaves out. When that item has
//! component 0x1D0 (index 232), `FUN_1406dd9a0` starts each item its list names the same way,
//! right after it. The flask's 0x112 entry was 5.0 in 3 of 3 switches (OBSERVED), which fits it
//! coming so with an own cooldown of 5 s (INFERRED); troved holds no flask constant. The exe
//! passes `$SFX_COOLDOWN` as the sound unless the item has `silentcooldown`, but every switch
//! `CooldownComplete` carried two empty strings (OBSERVED, 8 of 8 across the hub-world and S1
//! goldens), which the subclass slot's second pass clearing the strings would explain (INFERRED,
//! note open question 11): troved writes empty strings ([`Cooldowns::start_switch`]).
//!
//! A switch away completes what is pending (OBSERVED: iceward's came 0.124 s after the next
//! `SetClass`; by what code is UNKNOWN). They come after the switch has cleared every entry's
//! strings, so they carry empty strings too (INFERRED; [`Cooldowns::switch_away`]).
//! [`crate::Registry::switch_cooldowns`] calls [`Cooldowns::switch_away`] for the class left and
//! then [`Cooldowns::start_switch`] for the class entered, in the same pass (ours), so that the
//! first never completes what the second starts.
//!
//! Completions come in path order (ours).
//!
//! Each start that spends a charge and each completion, a switch's too, is kept in order for the
//! cooldown watchers (0x2B0) its player holds, which hear them at the effects' next tick
//! (`Watched`; FACT the 0x112 listener list at +0x180, slots 1 and 3; the Revenant's step RV5).

use std::collections::BTreeMap;
use std::time::Duration;

use crate::events::{EntityId, WorldEvent};

/// The component whose `CooldownComplete` tells a cooled ability, a creature's that holds it (FACT
/// `FUN_14065c810`, note section 1.1): a walker's, a Titan's.
pub(crate) const COOLDOWN_COMPONENT: u64 = 0x112;

/// The tick lowers a cooldown by stat 18 times this a second (FACT, `FUN_14065ce70`).
pub(crate) const SPEED_SCALE: f32 = 0.01;

/// A class switch starts each item for this many seconds when its own cooldown is no longer
/// (FACT, the 4.0 of `FUN_1406479d0` and `FUN_1406dd9a0`).
pub(crate) const SWITCH_MINIMUM: f64 = 4.0;

/// The charges of a switch's starts (FACT, `FUN_1406479d0`).
pub(crate) const SWITCH_CHARGES: i32 = 1;

/// The ready sound a 0x322's start gives an item without [`SILENT`] (FACT `FUN_14065ccf0`).
pub(crate) const START_SOUND: &str = "$SFX_COOLDOWN";

/// The tag that keeps a 0x322's start silent (FACT `FUN_14065ccf0`).
pub(crate) const SILENT: &str = "silentcooldown";

/// The remaining time of a new entry, before its start writes the duration (INFERRED: the
/// schema's default of 0x112 entry f5, note section 3.5).
pub(crate) const UNSET_REMAINING: f64 = -1.0;

/// One item's cooldown, an entry of 0x112 field 2 (module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct Cooldown {
    /// Its duration in seconds, f2.
    pub duration: f64,
    /// Its time remaining in seconds at the rate of the ticks, f5; 0 or below when none is left.
    pub remaining: f64,
    /// Its charges left, f6.
    pub charges: i32,
    /// Its charges at most, f7.
    pub maximum: i32,
    /// The VFX played when it is ready, f3.
    pub vfx: String,
    /// The sound played when it is ready, f4.
    pub sound: String,
    /// Whether stat 18 leaves it alone, f8 (the item's tag `nocooldownreduction`).
    pub no_reduction: bool,
}

impl Cooldown {
    /// The entry a start makes for a path it lacks: all `maximum` charges, nothing written yet.
    fn new(maximum: i32, no_reduction: bool) -> Self {
        Self {
            duration: 0.0,
            remaining: UNSET_REMAINING,
            charges: maximum,
            maximum,
            vfx: String::new(),
            sound: String::new(),
            no_reduction,
        }
    }
}

/// A start that made or changed an entry: the path and the whole entry after it.
#[derive(Clone, Debug, PartialEq)]
pub struct Started {
    /// The item's prefab path, f0 and the map's key.
    pub path: String,
    /// The entry as the start left it, its remaining time included.
    pub cooldown: Cooldown,
    /// Whether the start made the entry, rather than spending a charge of a live one.
    pub made: bool,
}

impl Started {
    /// What its owner is told (module docs): a made entry whole, a spend on a live one by what
    /// changed.
    pub(crate) fn told(self, player: EntityId) -> WorldEvent {
        if self.made {
            return WorldEvent::CooldownStarted {
                player,
                started: self,
            };
        }
        WorldEvent::CooldownChanged {
            player,
            path: self.path,
            remaining: self.cooldown.remaining,
            charges: Some(self.cooldown.charges),
        }
    }
}

/// A cooldown that came back to its maximum charges: `CooldownComplete (path, vfx, sound)` to the
/// owner, and its entry gone (0x112 op 3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    /// The item's prefab path.
    pub path: String,
    /// The entry's ready VFX.
    pub vfx: String,
    /// The entry's ready sound.
    pub sound: String,
}

/// An item a class switch starts ([`Cooldowns::start_switch`]): the item of one of the bar's
/// slots 1, 2 and 3, or one its component 0x1D0 lists.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwitchItem<'a> {
    /// The item's prefab path.
    pub path: &'a str,
    /// Its use component's own cooldown in seconds.
    pub cooldown: f64,
    /// Whether the item has the tag `nocooldownreduction`, for an entry the start makes.
    pub no_reduction: bool,
}

impl SwitchItem<'_> {
    /// The duration a switch starts it for: its own cooldown, or 4 s when that is 4 s or less, as
    /// the exe compares, so that a NaN passes on and starts nothing (FACT, `FUN_1406479d0`,
    /// `FUN_1406dd9a0`).
    pub(crate) fn switch_duration(&self) -> f64 {
        if self.cooldown <= SWITCH_MINIMUM {
            SWITCH_MINIMUM
        } else {
            self.cooldown
        }
    }
}

/// What a player's cooldown did, for its cooldown watchers (module docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Watched {
    /// The path's start spent a charge.
    Started(String),
    /// The path completed.
    Completed(String),
}

/// A player's cooldowns (module docs).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cooldowns {
    entries: BTreeMap<String, Cooldown>,
    /// What they did since the watchers last heard, in order.
    watched: Vec<Watched>,
}

impl Cooldowns {
    /// No cooldown.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether no entry is held.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entry of `path`, if any.
    #[must_use]
    pub fn get(&self, path: &str) -> Option<&Cooldown> {
        self.entries.get(path)
    }

    /// The entries, in path order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Cooldown)> {
        self.entries
            .iter()
            .map(|(path, cooldown)| (path.as_str(), cooldown))
    }

    /// Starts `path`'s cooldown of `duration` seconds with `vfx` and `sound` as its ready VFX and
    /// sound, `max_charges` charges and `no_reduction` from the item's `nocooldownreduction` tag
    /// (FACT, `FUN_14065ca10`, module docs). The entry as it is after the start when it was made
    /// or changed; nothing for a duration of 0 or less, or an entry with no charge left.
    pub fn start(
        &mut self,
        path: &str,
        duration: f64,
        vfx: &str,
        sound: &str,
        max_charges: i32,
        no_reduction: bool,
    ) -> Option<Started> {
        // NaN makes nothing either, as the exe's `0.0 < duration` does.
        if duration.is_nan() || duration <= 0.0 {
            return None;
        }
        let made = !self.entries.contains_key(path);
        let entry = self
            .entries
            .entry(path.to_owned())
            .or_insert_with(|| Cooldown::new(max_charges, no_reduction));
        if entry.charges <= 0 {
            return made.then(|| Started {
                path: path.to_owned(),
                cooldown: entry.clone(),
                made,
            });
        }
        if entry.remaining <= 0.0 {
            entry.remaining = duration;
            entry.duration = duration;
            entry.vfx = vfx.to_owned();
            entry.sound = sound.to_owned();
        }
        entry.charges -= 1;
        self.watched.push(Watched::Started(path.to_owned()));
        Some(Started {
            path: path.to_owned(),
            cooldown: entry.clone(),
            made,
        })
    }

    /// Whether `path` may begin: it has no entry, a charge left, or no time remaining (FACT,
    /// `FUN_14065c770`).
    #[must_use]
    pub fn ready(&self, path: &str) -> bool {
        self.entries
            .get(path)
            .is_none_or(|entry| entry.charges >= 1 || entry.remaining <= 0.0)
    }

    /// The time `path`'s entry has remaining at the rate of the ticks, in seconds: 0 without an
    /// entry or when none is left (FACT, `FUN_14065c5f0`).
    #[must_use]
    pub fn remaining(&self, path: &str) -> f64 {
        self.entries
            .get(path)
            .map_or(0.0, |entry| entry.remaining.max(0.0))
    }

    /// `dt` has passed with stat 18 CooldownSpeed at `cooldown_speed` (FACT, `FUN_14065ce70`,
    /// module docs): the entries that came back to their maximum charges, now erased, in path
    /// order.
    pub fn tick(&mut self, dt: Duration, cooldown_speed: f32) -> Vec<Completion> {
        let rate = f64::from(cooldown_speed * SPEED_SCALE);
        let dt = dt.as_secs_f64();
        let mut completed = Vec::new();
        self.entries.retain(|path, entry| {
            let lowered = if entry.no_reduction { dt } else { dt * rate };
            entry.remaining = entry.remaining.max(0.0) - lowered;
            if entry.remaining > 0.0 {
                return true;
            }
            if entry.charges < entry.maximum {
                entry.charges += 1;
            }
            if entry.charges == entry.maximum {
                completed.push(completion(path, entry));
                return false;
            }
            entry.remaining = entry.duration;
            true
        });
        self.watch_completed(&completed);
        completed
    }

    /// Changes `path`'s running cooldown (FACT, `FUN_1406f78e0`, module docs): what remains after
    /// it, or `None` for an entry with none remaining, which it leaves alone.
    pub fn change(
        &mut self,
        path: &str,
        add: f64,
        multiply: f64,
        may_lengthen: bool,
    ) -> Option<f64> {
        let entry = self.entries.get_mut(path)?;
        if entry.remaining <= 0.0 {
            return None;
        }
        let changed = (entry.remaining + add) * multiply;
        entry.remaining = if may_lengthen {
            entry.duration = entry.duration.max(changed);
            changed
        } else {
            changed.min(entry.duration)
        };
        Some(entry.remaining)
    }

    /// The paths of the entries a change left at 0 or below, which the next tick wraps.
    pub(crate) fn run_out(&self) -> Vec<String> {
        let entries = self.entries.iter();
        entries
            .filter(|(_, entry)| entry.remaining <= 0.0)
            .map(|(path, _)| path.clone())
            .collect()
    }

    /// A class switch's starts (FACT, `FUN_1406479d0`, module docs): the strings of every entry
    /// are cleared, then each of `items` starts at its own cooldown or 4 s, whichever is longer
    /// ([`SwitchItem`]), with one charge and empty strings. The caller gives, in order, each of
    /// the bar's slots 1, 2 and 3 that holds an unlocked item with a use component, each followed
    /// by the items of its component 0x1D0's list that pass the same test (`FUN_1406dd9a0`; the
    /// flask among them, INFERRED). What each start made or changed, in the order given.
    pub fn start_switch(&mut self, items: &[SwitchItem<'_>]) -> Vec<Started> {
        self.clear_strings();
        items
            .iter()
            .filter_map(|item| {
                let duration = item.switch_duration();
                self.start(
                    item.path,
                    duration,
                    "",
                    "",
                    SWITCH_CHARGES,
                    item.no_reduction,
                )
            })
            .collect()
    }

    /// A switch away from the class (module docs): the switch's clear first, so every entry then
    /// completes with empty strings and is erased, in path order (OBSERVED that what is pending
    /// completes; the empty strings INFERRED from the clear). [`crate::Registry::switch_cooldowns`]
    /// calls it before [`Cooldowns::start_switch`] of the class entered.
    pub fn switch_away(&mut self) -> Vec<Completion> {
        self.clear_strings();
        let completed: Vec<Completion> = std::mem::take(&mut self.entries)
            .iter()
            .map(|(path, entry)| completion(path, entry))
            .collect();
        self.watch_completed(&completed);
        completed
    }

    /// What they did since the last call, for the cooldown watchers (module docs).
    pub(crate) fn take_watched(&mut self) -> Vec<Watched> {
        std::mem::take(&mut self.watched)
    }

    /// How many starts and completions the watchers have yet to hear.
    pub(crate) fn unheard(&self) -> usize {
        self.watched.len()
    }

    /// Keeps `completed` for the cooldown watchers.
    fn watch_completed(&mut self, completed: &[Completion]) {
        let paths = completed.iter().map(|done| done.path.clone());
        self.watched.extend(paths.map(Watched::Completed));
    }

    /// The switch's clear of every entry's VFX and sound (FACT, `FUN_14065c2a0` from
    /// `FUN_1406479d0`).
    fn clear_strings(&mut self) {
        for entry in self.entries.values_mut() {
            entry.vfx.clear();
            entry.sound.clear();
        }
    }
}

/// `entry`'s completion.
fn completion(path: &str, entry: &Cooldown) -> Completion {
    Completion {
        path: path.to_owned(),
        vfx: entry.vfx.clone(),
        sound: entry.sound.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made-up paths and strings.
    const CRASH: &str = "abilities/test/crash";
    const CHILL: &str = "abilities/test/chill";
    const WARD: &str = "abilities/test/ward";
    const FLASK: &str = "collections/test/flask";
    const LISTED: &str = "abilities/test/listed";
    const VFX: &str = "$VFX_TEST_READY";
    const SOUND: &str = "$SFX_TEST_READY";

    /// Stat 18 at its base: a rate of 1.
    const BASE_SPEED: f32 = 100.0;

    fn secs(s: f64) -> Duration {
        Duration::from_secs_f64(s)
    }

    fn item(path: &str, cooldown: f64) -> SwitchItem<'_> {
        SwitchItem {
            path,
            cooldown,
            no_reduction: false,
        }
    }

    /// A cut past 0 waits for the tick, which gives one charge and restarts at the full duration;
    /// an entry with nothing remaining is left alone; a change stops at the duration, unless it
    /// may lengthen it.
    #[test]
    fn a_change_past_0_wraps_at_the_next_tick_and_stops_at_the_duration() {
        let mut cooldowns = Cooldowns::new();
        for _ in 0..4 {
            cooldowns.start(CRASH, 25.0, "", "", 4, false);
        }
        assert!(cooldowns.tick(secs(16.0), BASE_SPEED).is_empty());
        assert_eq!(cooldowns.change(CRASH, -23.0, 1.0, false), Some(-14.0));
        assert_eq!(cooldowns.change(CRASH, -1.0, 1.0, false), None);
        assert!(cooldowns.tick(secs(0.04), BASE_SPEED).is_empty());
        let entry = cooldowns.get(CRASH).unwrap();
        assert_eq!((entry.charges, entry.remaining), (1, 25.0));
        assert_eq!(cooldowns.change(CRASH, 0.0, 0.5, false), Some(12.5));
        assert_eq!(cooldowns.change(CRASH, 20.0, 1.0, false), Some(25.0));
        assert_eq!(cooldowns.change(CRASH, 5.0, 1.0, true), Some(30.0));
        assert_eq!(cooldowns.get(CRASH).unwrap().duration, 30.0);
    }

    #[test]
    fn a_start_makes_the_entry_with_all_its_charges_then_spends_one() {
        let mut cooldowns = Cooldowns::new();
        let started = cooldowns.start(CRASH, 0.75, VFX, SOUND, 1, false).unwrap();
        let expected = Cooldown {
            duration: 0.75,
            remaining: 0.75,
            charges: 0,
            maximum: 1,
            vfx: VFX.into(),
            sound: SOUND.into(),
            no_reduction: false,
        };
        assert_eq!(started.path, CRASH);
        assert_eq!(
            started.cooldown, expected,
            "the whole entry, for a 0x112 op 1"
        );
        assert_eq!(cooldowns.get(CRASH), Some(&expected));
        assert!(!cooldowns.ready(CRASH));
        assert_eq!(cooldowns.remaining(CRASH), 0.75);
        // Another item, one without an entry, is ready with nothing remaining.
        assert!(cooldowns.ready(CHILL));
        assert_eq!(cooldowns.remaining(CHILL), 0.0);
        // With no charge left a start changes nothing.
        assert_eq!(cooldowns.start(CRASH, 9.0, "", "", 1, false), None);
        assert_eq!(cooldowns.get(CRASH), Some(&expected));
    }

    #[test]
    fn a_duration_of_0_or_less_makes_no_entry() {
        let mut cooldowns = Cooldowns::new();
        assert_eq!(cooldowns.start(CRASH, 0.0, VFX, SOUND, 1, false), None);
        assert_eq!(cooldowns.start(CRASH, -2.0, VFX, SOUND, 1, false), None);
        assert_eq!(cooldowns.start(CRASH, f64::NAN, VFX, SOUND, 1, false), None);
        assert!(cooldowns.is_empty());
        assert!(cooldowns.ready(CRASH));
    }

    #[test]
    fn stat_18_at_200_halves_a_cooldown_and_its_end_completes_and_erases_it() {
        let mut cooldowns = Cooldowns::new();
        cooldowns.start(CRASH, 1.0, VFX, SOUND, 1, false).unwrap();
        let mut slower = cooldowns.clone();
        // At 200 it is over after 0.5 s.
        assert!(cooldowns.tick(secs(0.25), 200.0).is_empty());
        assert_eq!(cooldowns.remaining(CRASH), 0.5);
        let done = cooldowns.tick(secs(0.25), 200.0);
        assert_eq!(
            done,
            vec![Completion {
                path: CRASH.into(),
                vfx: VFX.into(),
                sound: SOUND.into(),
            }]
        );
        assert!(cooldowns.is_empty());
        assert!(cooldowns.ready(CRASH));
        // At the base rate the same 0.5 s leave half of it.
        assert!(slower.tick(secs(0.5), BASE_SPEED).is_empty());
        assert_eq!(slower.remaining(CRASH), 0.5);
        assert!(!slower.ready(CRASH));
    }

    #[test]
    fn no_reduction_lowers_by_the_time_alone() {
        let mut cooldowns = Cooldowns::new();
        cooldowns.start(WARD, 3.0, VFX, SOUND, 1, true).unwrap();
        assert!(cooldowns.tick(secs(1.0), 200.0).is_empty());
        assert_eq!(cooldowns.remaining(WARD), 2.0);
        assert!(cooldowns.tick(secs(1.0), 50.0).is_empty());
        assert_eq!(cooldowns.remaining(WARD), 1.0);
        assert_eq!(cooldowns.tick(secs(1.0), 0.0).len(), 1);
    }

    #[test]
    fn a_start_while_a_charge_remains_spends_it_and_the_charges_come_back_one_by_one() {
        let mut cooldowns = Cooldowns::new();
        // Two charges: the first start runs the timer and leaves one charge, so it is ready.
        let first = cooldowns.start(CRASH, 2.0, VFX, SOUND, 2, false).unwrap();
        assert_eq!((first.cooldown.charges, first.cooldown.maximum), (1, 2));
        assert_eq!(first.cooldown.remaining, 2.0);
        assert!(first.made);
        assert!(cooldowns.ready(CRASH));
        // Half a second on, the second start spends the last charge; the timer runs on and the
        // duration and strings stay as the first start wrote them.
        assert!(cooldowns.tick(secs(0.5), BASE_SPEED).is_empty());
        let second = cooldowns
            .start(CRASH, 9.0, "$VFX_OTHER", "$SFX_OTHER", 2, false)
            .unwrap();
        assert_eq!(second.cooldown.charges, 0);
        assert_eq!(second.cooldown.remaining, 1.5);
        assert!(!second.made);
        assert_eq!(second.cooldown.duration, 2.0);
        assert_eq!(
            (second.cooldown.vfx.as_str(), second.cooldown.sound.as_str()),
            (VFX, SOUND)
        );
        assert!(!cooldowns.ready(CRASH));
        // At its end one charge comes back and the timer restarts at the duration, with no
        // completion.
        assert!(cooldowns.tick(secs(1.5), BASE_SPEED).is_empty());
        let entry = cooldowns.get(CRASH).unwrap();
        assert_eq!((entry.charges, entry.remaining), (1, 2.0));
        assert!(cooldowns.ready(CRASH));
        // The second charge completes it.
        assert_eq!(cooldowns.tick(secs(2.0), BASE_SPEED).len(), 1);
        assert!(cooldowns.is_empty());
    }

    #[test]
    fn a_class_switch_starts_each_item_at_its_own_cooldown_or_4_s() {
        let mut cooldowns = Cooldowns::new();
        // Three slots, the first followed by two items its 0x1D0 lists: the flask at its own
        // made-up 5 s, and one of 1 s.
        let items = [
            item(CRASH, 0.75),
            item(FLASK, 5.0),
            item(LISTED, 1.0),
            item(CHILL, 7.0),
            item(WARD, 30.0),
        ];
        let started = cooldowns.start_switch(&items);
        let got: Vec<(&str, f64, i32, i32)> = started
            .iter()
            .map(|s| {
                let c = &s.cooldown;
                (s.path.as_str(), c.remaining, c.charges, c.maximum)
            })
            .collect();
        assert_eq!(
            got,
            vec![
                (CRASH, 4.0, 0, 1),
                (FLASK, 5.0, 0, 1),
                (LISTED, 4.0, 0, 1),
                (CHILL, 7.0, 0, 1),
                (WARD, 30.0, 0, 1),
            ]
        );
        assert!(
            started
                .iter()
                .all(|s| s.cooldown.vfx.is_empty() && s.cooldown.sound.is_empty())
        );
        assert_eq!(cooldowns.get(CRASH).unwrap().duration, 4.0);
        // Their ends complete with empty strings, the shortest first.
        let done = cooldowns.tick(secs(4.0), BASE_SPEED);
        let paths: Vec<&str> = done.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, vec![CRASH, LISTED]);
        assert!(done.iter().all(|c| c.vfx.is_empty() && c.sound.is_empty()));
        // An item's tag goes into the entry its start makes.
        let mut tagged = Cooldowns::new();
        let untouched = SwitchItem {
            no_reduction: true,
            ..item(WARD, 30.0)
        };
        tagged.start_switch(&[untouched]);
        assert!(tagged.get(WARD).unwrap().no_reduction);
        // A NaN cooldown is not raised to 4 s, so it starts nothing, as in the exe.
        let mut odd = Cooldowns::new();
        assert!(odd.start_switch(&[item(CRASH, f64::NAN)]).is_empty());
        assert!(odd.is_empty());
    }

    #[test]
    fn a_class_switch_clears_the_strings_of_running_cooldowns_and_leaves_their_time() {
        let mut cooldowns = Cooldowns::new();
        cooldowns.start(WARD, 30.0, VFX, SOUND, 1, false).unwrap();
        assert!(cooldowns.tick(secs(10.0), BASE_SPEED).is_empty());
        // No charge left: the switch's start changes nothing but the strings.
        assert!(cooldowns.start_switch(&[item(WARD, 30.0)]).is_empty());
        let entry = cooldowns.get(WARD).unwrap();
        assert_eq!(entry.remaining, 20.0);
        assert_eq!((entry.vfx.as_str(), entry.sound.as_str()), ("", ""));
    }

    #[test]
    fn a_switch_away_completes_every_pending_cooldown_with_empty_strings() {
        let mut cooldowns = Cooldowns::new();
        cooldowns.start(WARD, 30.0, VFX, SOUND, 1, false).unwrap();
        cooldowns.start(CRASH, 2.0, "", "", 2, false).unwrap();
        let done = cooldowns.switch_away();
        let empty = |path: &str| Completion {
            path: path.into(),
            vfx: String::new(),
            sound: String::new(),
        };
        // The ward's own strings were cleared first, as the switch's clear does.
        assert_eq!(done, vec![empty(CRASH), empty(WARD)]);
        assert!(cooldowns.is_empty());
        assert!(cooldowns.ready(WARD));
        assert!(cooldowns.switch_away().is_empty());
        assert!(cooldowns.tick(secs(1.0), BASE_SPEED).is_empty());
        assert_eq!(cooldowns.iter().count(), 0);
        // In the host's order, the new class's starts stay.
        cooldowns.start(WARD, 30.0, VFX, SOUND, 1, false).unwrap();
        assert_eq!(cooldowns.switch_away().len(), 1);
        assert_eq!(cooldowns.start_switch(&[item(CRASH, 0.75)]).len(), 1);
        assert!(!cooldowns.ready(CRASH));
    }
}

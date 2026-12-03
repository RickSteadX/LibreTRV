//! A player's energy, the globe its abilities spend
//! (docs/research/abilities-icemage.md section 3.4).
//!
//! The client keeps current energy as a float in the health component, at +0x108, wire 0x02 field
//! 5, which only the owner gets (FACT). Its health tick regenerates it on every side, but only the
//! authority spends it: the set `FUN_1408c2030` returns at once off role 0, and on the authority it
//! tells the owner each new whole number with `SetCombatEnergyLocal (int)` (FACT, the icemage
//! research's section 3.4). [`Energy`] is trvd's copy, the authority's, with the exe's rules
//! (FACT):
//! - Regeneration ([`Energy::regenerate`], `FUN_1408c2810`): while alive, dt × stat 5 × 0.1 a
//!   second, clamped to [−75, stat 3]; it reports nothing, since the client regenerates by itself
//!   (FACT: it does not go through the set). trvd adds it lazily from the elapsed time (ours).
//! - The whole number ([`Energy::integer`], `FUN_1408c0d20`) truncates toward zero, `(int)`, and
//!   every check and spend reads it; the integer maximum ([`EnergyStats::max_integer`],
//!   `FUN_1408c0f00`, `FUN_1408f2590`) is floor(stat 3 + 0.5).
//! - A set ([`Energy::set`], `FUN_1408c2030`) clamps to [−75, the integer maximum] and reports a
//!   changed whole number; a refill ([`Energy::refill`], `FUN_1408c1af0`) sets the integer
//!   maximum; a rescale ([`Energy::rescale`], `FUN_1408c25c0`), when stat 3 changes from a maximum
//!   above 0 while energy is above 0, scales the whole number to the new maximum, at least 1, but
//!   only for a change by a modifier whose `ModData` f5 holds bit 2: the stats notifier passes the
//!   changed modifier's f5 as the listener's flag (`FUN_1408f33e0`, `FUN_1408f17e0`,
//!   `FUN_1408f4ae0`). No MaxEnergy modifier of 103-457 holds it (113 of 113 at 1, 3 or 51, an
//!   install scan), so trvd never rescales: a class switch keeps the energy and tells nothing
//!   (OBSERVED: no `SetCombatEnergyLocal` at 4 of 4 switches, 3 in the goldens and 1 in aw).
//! - The costs: 0x16E's f4 a float, 0xBA's f3 a whole number, 0x72's f11 through the item's
//!   `useCost` modifier, 0x10E's f7 through it truncated (`FUN_14079ec80`, `FUN_14078d640`,
//!   `FUN_1407a98b0`; `FUN_1407423e0` → `FUN_1407b7620`).
//! - The begin rules ([`EnergyRule`]): 0x16E, 0xBA and 0x72 begin at a cost of 0 or less or a
//!   whole number above 0; 0x10E is refused only when its whole cost is above 0 and the whole
//!   number below 0 (`FUN_14079eb20`, `FUN_14078d640`, `FUN_1407a98b0`, `FUN_140742080`).
//! - A spend ([`Energy::spend`]): 0x16E, 0xBA and 0x72 set the whole number less the cost only
//!   with a cost and a whole number above 0, spend nothing at a cost of 0 or less, and otherwise
//!   fail ([`Spend::Refused`]), a throw going on all the same; 0x10E, and a 0xC8 with f18, always
//!   take the whole number less the whole cost (0x16E `FUN_14079ec80`, 0xBA `FUN_14078d640`, 0x72
//!   `FUN_1407a9a20` (which `FUN_1407a9b70` asks), 0x10E `FUN_140742d50`, 0xC8 `FUN_14061f6c0`). A
//!   spend goes into debt down to −75 (OBSERVED: 5 of the 32 `SetCombatEnergyLocal` the official
//!   server sent the hub-world golden's ice mage were below 0).
//! - Not modelled: the cap by health +0x594 (FACT, `FUN_1408c0f00`; UNKNOWN what sets it) and
//!   hotbar mode 3's N-charge, which takes the energy's place (FACT, `FUN_1408c0d20`) and regenerates by
//!   stat 43 up to stat 42 (FACT, `FUN_1408c2810`).
//!
//! The values here are the player's and never go to a log.

use std::time::Instant;

use crate::stats::{ENERGY_REGEN, StatSheet};

/// The floor of energy, the debt it may go into (FACT, `FUN_1408c2030`, `FUN_1408c2810`).
pub(crate) const MIN_ENERGY: i32 = -75;

/// Energy regenerates by stat 5 times this a second (FACT, the f32 0.1 of `FUN_1408c2810`).
pub(crate) const REGEN_SCALE: f32 = 0.1;

/// A rescaled energy is at least this (FACT, `FUN_1408c25c0`).
pub(crate) const MIN_RESCALED: f32 = 1.0;

/// The two stats energy follows: stat 3 MaxEnergy, its maximum, and stat 5 EnergyRegen, its
/// regeneration (FACT, the stat names of `FUN_140873600`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnergyStats {
    /// Stat 3 MaxEnergy: regeneration stops here.
    pub max: f32,
    /// Stat 5 EnergyRegen: a tenth of it comes back each second.
    pub regen: f32,
}

impl EnergyStats {
    /// Stats 3 and 5 of `sheet`.
    #[must_use]
    pub fn of(sheet: &StatSheet) -> Self {
        Self {
            max: sheet.max_energy(),
            regen: sheet.value(ENERGY_REGEN),
        }
    }

    /// The integer maximum a set clamps to: stat 3 as the stats' integer getter gives it,
    /// floor(v + 0.5) (FACT, `FUN_1408c0f00` through `FUN_1408f2590`).
    #[must_use]
    pub fn max_integer(self) -> i32 {
        (self.max + 0.5).floor() as i32
    }
}

/// The energy rules of a use component: the check before it begins ([`Energy::may_begin`]) and
/// its spend ([`Energy::spend`]), both on the whole number ([`Energy::integer`]; module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnergyRule {
    /// The summon 0x16E's, the shooter 0xBA's, the thrower 0x72's and the teleport 0x78's (its f5,
    /// `FUN_14075b6f0`): begin with a cost of 0 or less or a whole number above 0 (FACT,
    /// `FUN_14079eb20`; `FUN_14078d640`, whose integer cost "below 1" is 0 or less), spend only a
    /// cost above 0 from a whole number above 0,
    /// else fail (FACT, `FUN_14079ec80`, `FUN_14078d640`).
    AboveZero,
    /// The self-cast 0x10E's, whose cost is the item's `useCost` modifier truncated toward zero
    /// (FACT, `FUN_1407423e0` → `FUN_1407b7620`). Begin: refused only when that whole cost is
    /// above 0 and the whole number below 0 (FACT, `FUN_140742080`). Spend: always, so a cost
    /// of 0 still drops the fraction (FACT, `FUN_140742d50`), the spend of a 0xC8 with f18 too,
    /// whose negative cost is a gain (FACT, `FUN_14061f6c0`).
    NotBelowZero,
}

/// What a spend did ([`Energy::spend`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use = "a changed whole number goes to the owner as SetCombatEnergyLocal"]
pub enum Spend {
    /// The cost was paid, or there was none to pay: the new whole number when it changed.
    Paid(Option<i32>),
    /// Nothing was spent and the use fails: a 0x16E's or 0xBA's cost above 0 against a whole
    /// number of 0 or less ([`EnergyRule::AboveZero`]).
    Refused,
}

impl Spend {
    /// The new whole number when the spend changed it.
    #[must_use]
    pub fn changed(self) -> Option<i32> {
        match self {
            Self::Paid(changed) => changed,
            Self::Refused => None,
        }
    }
}

/// A player's energy (module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct Energy {
    /// The float the exe keeps at health +0x108.
    value: f32,
    /// When regeneration last brought it up to date; `None` while the clock stands (off health,
    /// or before the first regenerate).
    since: Option<Instant>,
}

impl Energy {
    /// Full energy, stat 3 itself, as trvd's entry gives the client in 0x02 field 5 (ours, the
    /// world join's). Its clock starts at the first regenerate.
    #[must_use]
    pub fn full(stats: EnergyStats) -> Self {
        Self {
            value: stats.max,
            since: None,
        }
    }

    /// The value, with its fraction.
    #[must_use]
    pub fn value(&self) -> f32 {
        self.value
    }

    /// The whole number every check and spend reads: the value truncated toward zero (FACT,
    /// `FUN_1408c0d20`).
    #[must_use]
    pub fn integer(&self) -> i32 {
        self.value as i32
    }

    /// Brings the value up to `now`: while `alive` (current health above 0, FACT `FUN_1408c2810`)
    /// it gains the time since the last regenerate × `stats.regen` × 0.1 and is clamped to
    /// [−75, `stats.max`], stat 3 itself; otherwise the clock stops. It reports nothing: the
    /// client regenerates by itself.
    pub fn regenerate(&mut self, now: Instant, stats: EnergyStats, alive: bool) {
        if !alive {
            self.since = None;
            return;
        }
        let gained = self.since.map_or(0.0, |since| {
            now.saturating_duration_since(since).as_secs_f64()
                * f64::from(stats.regen)
                * f64::from(REGEN_SCALE)
        });
        let mut value = (f64::from(self.value) + gained) as f32;
        // The exe's order: the floor first, then the maximum.
        if value <= integer_value(MIN_ENERGY) {
            value = integer_value(MIN_ENERGY);
        }
        if stats.max <= value {
            value = stats.max;
        }
        self.value = value;
        self.since = Some(self.since.map_or(now, |since| since.max(now)));
    }

    /// Whether a begin that costs `cost` passes `rule` ([`EnergyRule`]): for
    /// [`EnergyRule::NotBelowZero`] the cost is truncated toward zero first. The value is the last
    /// regenerate's.
    #[must_use]
    pub fn may_begin(&self, cost: f32, rule: EnergyRule) -> bool {
        match rule {
            EnergyRule::AboveZero => cost <= 0.0 || self.integer() > 0,
            EnergyRule::NotBelowZero => !(whole_cost(cost) > 0 && self.integer() < 0),
        }
    }

    /// Spends `cost` by `rule` ([`EnergyRule`], module docs): the whole number less the cost,
    /// truncated toward zero, is set, under the rule's guard. The value is the last regenerate's.
    pub fn spend(&mut self, cost: f32, rule: EnergyRule, stats: EnergyStats) -> Spend {
        match rule {
            EnergyRule::AboveZero => {
                if cost > 0.0 && self.integer() > 0 {
                    let left = (integer_value(self.integer()) - cost) as i32;
                    Spend::Paid(self.set(left, stats))
                } else if cost <= 0.0 {
                    Spend::Paid(None)
                } else {
                    Spend::Refused
                }
            }
            EnergyRule::NotBelowZero => {
                let left = self.integer().saturating_sub(whole_cost(cost));
                Spend::Paid(self.set(left, stats))
            }
        }
    }

    /// Sets the energy to `value` (FACT, `FUN_1408c2030`): below −75 it is −75, else above the
    /// integer maximum of `stats` it is that maximum. The new whole number when the old value,
    /// truncated, differs from it.
    #[must_use = "a changed whole number goes to the owner as SetCombatEnergyLocal"]
    pub fn set(&mut self, value: i32, stats: EnergyStats) -> Option<i32> {
        let max = stats.max_integer();
        let value = if value < MIN_ENERGY {
            MIN_ENERGY
        } else if value > max {
            max
        } else {
            value
        };
        let before = self.integer();
        self.value = integer_value(value);
        (before != value).then_some(value)
    }

    /// Refills to the integer maximum of `stats` (FACT, `FUN_1408c1af0`, whose one caller in the
    /// exe is `FUN_14072f450`; nothing in trvd refills yet). The new whole number when it
    /// changed.
    #[must_use = "a changed whole number goes to the owner as SetCombatEnergyLocal"]
    pub fn refill(&mut self, stats: EnergyStats) -> Option<i32> {
        self.set(stats.max_integer(), stats)
    }

    /// Stat 3 changed from `old_max` to `stats.max` by a modifier whose f5 holds bit 2 (FACT,
    /// `FUN_1408c25c0`; module docs: no install modifier does): with an old maximum above 0 and a
    /// value above 0, the whole number over the old maximum times the new one, at least 1,
    /// truncated, is set. The new whole number when it changed; nothing otherwise.
    #[must_use = "a changed whole number goes to the owner as SetCombatEnergyLocal"]
    pub fn rescale(&mut self, old_max: f32, stats: EnergyStats) -> Option<i32> {
        if !(old_max > 0.0 && self.value > 0.0) {
            return None;
        }
        let scaled = integer_value(self.integer()) / old_max * stats.max;
        let scaled = if scaled <= MIN_RESCALED {
            MIN_RESCALED
        } else {
            scaled
        };
        self.set(scaled as i32, stats)
    }
}

/// A 0x10E's cost as the exe takes it, truncated toward zero (FACT, `FUN_1407b7620`).
fn whole_cost(cost: f32) -> i32 {
    cost as i32
}

/// `value` as the exe stores it, a float.
fn integer_value(value: i32) -> f32 {
    value as f32
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// Made-up stats: a maximum of 120 and 5 energy a second.
    const STATS: EnergyStats = EnergyStats {
        max: 120.0,
        regen: 50.0,
    };

    fn secs(s: f64) -> Duration {
        Duration::from_secs_f64(s)
    }

    /// Energy at `value` with its clock running from `at`.
    fn at(value: i32, at: Instant) -> Energy {
        let mut energy = Energy::full(STATS);
        let _ = energy.set(value, STATS);
        energy.regenerate(at, STATS, true);
        energy
    }

    #[test]
    fn energy_regenerates_a_tenth_of_stat_5_a_second_from_its_clock() {
        let t0 = Instant::now();
        let mut energy = at(20, t0);
        energy.regenerate(t0 + secs(2.0), STATS, true);
        assert!((energy.value() - 30.0).abs() < 1e-4, "{}", energy.value());
        // Lazily: one regenerate over 3 s gives what three of a second give.
        let mut once = at(20, t0);
        let mut thrice = at(20, t0);
        once.regenerate(t0 + secs(3.0), STATS, true);
        for s in 1..=3 {
            thrice.regenerate(t0 + secs(f64::from(s)), STATS, true);
        }
        assert!((once.value() - thrice.value()).abs() < 1e-4);
        assert_eq!(once.integer(), 35);
        // A time before the clock's adds nothing and does not turn it back.
        once.regenerate(t0 + secs(1.0), STATS, true);
        assert_eq!(once.integer(), 35);
        once.regenerate(t0 + secs(4.0), STATS, true);
        assert_eq!(once.integer(), 40);
    }

    #[test]
    fn regeneration_stops_while_dead_and_starts_again_from_the_next_regenerate() {
        let t0 = Instant::now();
        let mut energy = at(20, t0);
        energy.regenerate(t0 + secs(1.0), STATS, true);
        assert_eq!(energy.integer(), 25);
        // Dead for 10 s: nothing comes back, and the dead time never counts.
        energy.regenerate(t0 + secs(2.0), STATS, false);
        energy.regenerate(t0 + secs(11.0), STATS, false);
        assert_eq!(energy.integer(), 25);
        energy.regenerate(t0 + secs(11.0), STATS, true);
        assert_eq!(energy.integer(), 25);
        energy.regenerate(t0 + secs(12.0), STATS, true);
        assert_eq!(energy.integer(), 30);
    }

    #[test]
    fn energy_stays_between_minus_75_and_the_maximum() {
        let t0 = Instant::now();
        let mut energy = at(10, t0);
        // A spend past the floor stops at −75.
        let spent = energy.spend(500.0, EnergyRule::AboveZero, STATS);
        assert_eq!(spent, Spend::Paid(Some(-75)));
        assert_eq!(energy.set(-200, STATS), None, "still −75");
        // Regeneration stops at stat 3, here a fraction above the integer maximum.
        let stats = EnergyStats {
            max: 100.25,
            ..STATS
        };
        energy.regenerate(t0 + secs(100.0), stats, true);
        assert!((energy.value() - 100.25).abs() < 1e-6, "{}", energy.value());
        // A set clamps to the integer maximum, floor(v + 0.5).
        assert_eq!(energy.set(1000, stats), None, "100.25 truncates to 100");
        assert!((energy.value() - 100.0).abs() < 1e-6);
        let rounds_up = EnergyStats {
            max: 100.5,
            ..STATS
        };
        assert_eq!(rounds_up.max_integer(), 101);
        assert_eq!(energy.refill(rounds_up), Some(101));
        // The next regenerate clamps to stat 3 itself, as the exe's next tick does.
        energy.regenerate(t0 + secs(101.0), rounds_up, true);
        assert_eq!(energy.integer(), 100);
    }

    #[test]
    fn a_negative_regeneration_stops_at_minus_75() {
        let t0 = Instant::now();
        let draining = EnergyStats {
            regen: -100.0,
            ..STATS
        };
        // 10 a second away from 20: −60 after 8 s, −75 and no lower after 10 s or 100.
        let mut energy = at(20, t0);
        energy.regenerate(t0 + secs(8.0), draining, true);
        assert_eq!(energy.integer(), -60);
        energy.regenerate(t0 + secs(10.0), draining, true);
        assert!((energy.value() + 75.0).abs() < 1e-6, "{}", energy.value());
        energy.regenerate(t0 + secs(100.0), draining, true);
        assert!((energy.value() + 75.0).abs() < 1e-6, "{}", energy.value());
        // It climbs back from the floor once stat 5 is positive again.
        energy.regenerate(t0 + secs(101.0), STATS, true);
        assert_eq!(energy.integer(), -70);
    }

    #[test]
    fn the_rules_read_the_whole_number_toward_zero() {
        let t0 = Instant::now();
        // 0.5 left: a 0x16E costing 15 is refused, a 0x10E costing 40 begins.
        let mut half = at(0, t0);
        half.regenerate(t0 + secs(0.1), STATS, true);
        assert!((half.value() - 0.5).abs() < 1e-4);
        assert!(!half.may_begin(15.0, EnergyRule::AboveZero));
        assert!(half.may_begin(40.0, EnergyRule::NotBelowZero));
        // −0.9 truncates to 0 as well: a 0x10E still begins.
        let mut debt = at(-1, t0);
        debt.regenerate(t0 + secs(0.02), STATS, true);
        assert!((debt.value() + 0.9).abs() < 1e-4, "{}", debt.value());
        assert_eq!(debt.integer(), 0);
        assert!(debt.may_begin(40.0, EnergyRule::NotBelowZero));
        // −1 and below refuse it; a cost of 0 passes either rule.
        let deeper = at(-1, t0);
        assert!(!deeper.may_begin(40.0, EnergyRule::NotBelowZero));
        assert!(deeper.may_begin(0.0, EnergyRule::NotBelowZero));
        assert!(deeper.may_begin(0.0, EnergyRule::AboveZero));
        assert!(!deeper.may_begin(15.0, EnergyRule::AboveZero));
        // A 0x10E's cost is a whole number: 0.5 is 0 and passes, 1.0 is refused.
        assert!(deeper.may_begin(0.5, EnergyRule::NotBelowZero));
        assert!(!deeper.may_begin(1.0, EnergyRule::NotBelowZero));
        // A 0x16E's float cost is not: 0.5 needs a whole number above 0.
        assert!(!deeper.may_begin(0.5, EnergyRule::AboveZero));
        assert!(
            at(1, t0).may_begin(15.0, EnergyRule::AboveZero),
            "1 is above 0"
        );
    }

    #[test]
    fn a_0x16e_or_0xba_spend_needs_a_whole_number_above_0() {
        let t0 = Instant::now();
        let mut energy = at(10, t0);
        energy.regenerate(t0 + secs(1.5), STATS, true);
        assert!((energy.value() - 17.5).abs() < 1e-4);
        // The fraction is lost: 17 − 15.
        let rule = EnergyRule::AboveZero;
        assert_eq!(energy.spend(15.0, rule, STATS), Spend::Paid(Some(2)));
        assert!((energy.value() - 2.0).abs() < 1e-6);
        // From 2 into debt, then refused there: nothing is spent and the use fails.
        assert_eq!(energy.spend(15.0, rule, STATS), Spend::Paid(Some(-13)));
        assert_eq!(energy.spend(15.0, rule, STATS), Spend::Refused);
        assert_eq!(energy.integer(), -13);
        // A cost of 0 spends nothing, keeps the fraction and lets the use go on.
        let mut fraction = at(10, t0);
        fraction.regenerate(t0 + secs(0.1), STATS, true);
        assert_eq!(fraction.spend(0.0, rule, STATS), Spend::Paid(None));
        assert!((fraction.value() - 10.5).abs() < 1e-4);
        // A float cost truncates the difference toward zero: (int) (10 − 0.5) is 9.
        assert_eq!(fraction.spend(0.5, rule, STATS), Spend::Paid(Some(9)));
        assert_eq!(Spend::Refused.changed(), None);
    }

    #[test]
    fn a_0x10e_spend_takes_its_whole_cost_always() {
        let t0 = Instant::now();
        let rule = EnergyRule::NotBelowZero;
        // 50 less a cost of 40.5 is 10, the cost truncated first.
        let mut energy = at(50, t0);
        assert_eq!(energy.spend(40.5, rule, STATS), Spend::Paid(Some(10)));
        // No guard: from 10 to −30, and on to −70.
        assert_eq!(energy.spend(40.0, rule, STATS), Spend::Paid(Some(-30)));
        assert_eq!(energy.spend(40.9, rule, STATS), Spend::Paid(Some(-70)));
        assert_eq!(energy.spend(40.0, rule, STATS), Spend::Paid(Some(-75)));
        // A cost below 1 spends only the fraction.
        let mut fraction = at(10, t0);
        fraction.regenerate(t0 + secs(0.1), STATS, true);
        assert_eq!(fraction.spend(0.5, rule, STATS), Spend::Paid(None));
        assert!((fraction.value() - 10.0).abs() < 1e-6);
    }

    #[test]
    fn a_set_reports_the_whole_number_only_when_it_changed() {
        let t0 = Instant::now();
        let mut energy = Energy::full(STATS);
        assert_eq!(energy.integer(), 120);
        assert_eq!(energy.refill(STATS), None, "already full");
        assert_eq!(energy.set(120, STATS), None);
        let rule = EnergyRule::NotBelowZero;
        assert_eq!(energy.spend(40.0, rule, STATS), Spend::Paid(Some(80)));
        // A 0x10E's spend of 0 drops the fraction and reports nothing.
        energy.regenerate(t0, STATS, true);
        energy.regenerate(t0 + secs(0.1), STATS, true);
        assert!((energy.value() - 80.5).abs() < 1e-4);
        assert_eq!(energy.spend(0.0, rule, STATS), Spend::Paid(None));
        assert!((energy.value() - 80.0).abs() < 1e-6);
        // Regeneration crosses whole numbers without a report; the next set compares with the
        // value it found, truncated.
        energy.regenerate(t0 + secs(1.1), STATS, true);
        assert_eq!(energy.integer(), 85);
        assert_eq!(energy.set(85, STATS), None);
        assert_eq!(energy.refill(STATS), Some(120));
    }

    #[test]
    fn a_rescale_keeps_the_share_of_the_old_maximum() {
        let mut energy = Energy::full(STATS);
        let spent = energy.spend(60.0, EnergyRule::AboveZero, STATS);
        assert_eq!(spent, Spend::Paid(Some(60)));
        let doubled = EnergyStats {
            max: 240.0,
            ..STATS
        };
        // 60 of 120 is half, so 120 of 240.
        assert_eq!(energy.rescale(120.0, doubled), Some(120));
        // A share that would come out below 1 is 1.
        assert_eq!(energy.set(1, doubled), Some(1));
        let small = EnergyStats { max: 10.0, ..STATS };
        assert_eq!(energy.rescale(240.0, small), None, "1 stays 1");
        // Nothing at or below 0, nor from a maximum of 0.
        assert_eq!(energy.set(0, small), Some(0));
        assert_eq!(energy.rescale(10.0, STATS), None);
        assert_eq!(energy.set(-5, small), Some(-5));
        assert_eq!(energy.rescale(10.0, STATS), None);
        assert_eq!(energy.set(5, small), Some(5));
        assert_eq!(energy.rescale(0.0, STATS), None);
        assert_eq!(energy.integer(), 5);
    }

    #[test]
    fn energy_stats_come_from_stats_3_and_5_of_a_sheet() {
        let mut base = [0.0; crate::stats::STAT_COUNT];
        base[crate::stats::MAX_ENERGY] = 90.0;
        base[ENERGY_REGEN] = 30.0;
        let stats = EnergyStats::of(&StatSheet::new(base));
        assert_eq!(
            stats,
            EnergyStats {
                max: 90.0,
                regen: 30.0
            }
        );
        assert_eq!(Energy::full(stats).integer(), 90);
        // Full is stat 3 itself, as the entry gives it, not the integer maximum.
        let fractional = EnergyStats {
            max: 100.6,
            ..stats
        };
        assert!((Energy::full(fractional).value() - 100.6).abs() < 1e-6);
        assert_eq!(fractional.max_integer(), 101);
    }
}

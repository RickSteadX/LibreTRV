//! A player's energy, the globe its abilities spend.

use std::time::Instant;

use crate::stats::{ENERGY_REGEN, StatSheet};

/// Stat 42 MaxNCharge, N-Charge's maximum.
pub const MAX_NCHARGE: usize = 42;

/// Stat 43 NChargeRegen, a tenth of which N-Charge regenerates a second.
pub const NCHARGE_REGEN: usize = 43;

/// The hotbar mode (0x5E f1) in which energy is N-Charge.
pub const NCHARGE_MODE: i64 = 3;

/// The floor of energy, the debt it may go into (`FUN_1408c2030`, `FUN_1408c2810`).
pub(crate) const MIN_ENERGY: i32 = -75;

/// Energy regenerates by stat 5 times this a second (the f32 0.1 of `FUN_1408c2810`).
pub(crate) const REGEN_SCALE: f32 = 0.1;

/// A rescaled energy is at least this (`FUN_1408c25c0`).
pub(crate) const MIN_RESCALED: f32 = 1.0;

/// Which float of the health component energy is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pool {
    /// The energy, +0x108 (0x02 f5): stats 3 and 5, `SetCombatEnergyLocal`.
    #[default]
    Energy,
    /// N-Charge, +0x138 (0x02 f21): stats 42 and 43, `SetNChargeLocal`; hotbar mode 3's.
    NCharge,
}

/// The two stats a pool follows, its maximum and its regeneration: the energy's stat 3 MaxEnergy
/// and stat 5 EnergyRegen (the stat names of `FUN_140873600`), N-Charge's stats 42 and 43.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnergyStats {
    /// The maximum, stat 3 or 42: regeneration stops here.
    pub max: f32,
    /// The regeneration, stat 5 or 43: a tenth of it comes back each second.
    pub regen: f32,
    /// The float they are of.
    pub pool: Pool,
}

impl EnergyStats {
    /// Stats 3 and 5 of `sheet`: the energy's.
    #[must_use]
    pub fn of(sheet: &StatSheet) -> Self {
        Self {
            max: sheet.max_energy(),
            regen: sheet.value(ENERGY_REGEN),
            pool: Pool::Energy,
        }
    }

    /// Stats 42 and 43 of `sheet`: N-Charge's.
    #[must_use]
    pub fn ncharge(sheet: &StatSheet) -> Self {
        Self {
            max: sheet.value(MAX_NCHARGE),
            regen: sheet.value(NCHARGE_REGEN),
            pool: Pool::NCharge,
        }
    }

    /// The stats of the pool energy is in hotbar mode `mode`: N-Charge's in mode 3
    /// of an explorer's `sheet`, the energy's otherwise.
    #[must_use]
    pub fn routed(sheet: &StatSheet, mode: i64) -> Self {
        if mode == NCHARGE_MODE && sheet.explorer() {
            Self::ncharge(sheet)
        } else {
            Self::of(sheet)
        }
    }

    /// The integer maximum a set clamps to: stat 3 as the stats' integer getter gives it,
    /// floor(v + 0.5) (`FUN_1408c0f00` through `FUN_1408f2590`).
    #[must_use]
    pub fn max_integer(self) -> i32 {
        (self.max + 0.5).floor() as i32
    }
}

/// The energy rules of a use component: the check before it begins ([`Energy::may_begin`]) and
/// its spend ([`Energy::spend`]), both on the whole number ([`Energy::integer`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnergyRule {
    /// The summon 0x16E's, the shooter 0xBA's, the thrower 0x72's and the teleport 0x78's (its f5,
    /// `FUN_14075b6f0`). They begin with a cost of 0 or less or a whole number above 0
    /// (`FUN_14079eb20`; `FUN_14078d640`, whose integer cost "below 1" is 0 or less). They spend
    /// only a cost above 0 from a whole number above 0, else fail (`FUN_14079ec80`,
    /// `FUN_14078d640`).
    AboveZero,
    /// The self-cast 0x10E's, whose cost is the item's `useCost` modifier truncated toward zero
    /// (`FUN_1407423e0` -> `FUN_1407b7620`).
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

/// One float of the health component and its regeneration's clock.
#[derive(Clone, Debug, Default, PartialEq)]
struct Float {
    /// The float the exe keeps.
    value: f32,
    /// When regeneration last brought it up to date; `None` while the clock stands (off health,
    /// or before the first regenerate).
    since: Option<Instant>,
}

impl Float {
    fn integer(&self) -> i32 {
        self.value as i32
    }

    fn regenerate(&mut self, now: Instant, stats: EnergyStats, alive: bool) {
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

    fn set(&mut self, value: i32, stats: EnergyStats) -> Option<i32> {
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
}

/// A player's energy and its N-Charge, the one routed of them current.
#[derive(Clone, Debug, PartialEq)]
pub struct Energy {
    /// The energy, +0x108.
    energy: Float,
    /// N-Charge, +0x138: `None` until its first use, which finds it full.
    ncharge: Option<Float>,
    /// The pool the last stats given were of, which [`Energy::value`], [`Energy::integer`] and
    /// [`Energy::may_begin`] read.
    current: Pool,
}

impl Energy {
    /// Full energy, stat 3 itself, as trvd's entry gives the client in 0x02 field 5 (the
    /// world join's), or full N-Charge for N-Charge's `stats`; N-Charge full at its first use.
    /// The clock starts at the first regenerate.
    #[must_use]
    pub fn full(stats: EnergyStats) -> Self {
        let full = Float {
            value: stats.max,
            since: None,
        };
        match stats.pool {
            Pool::Energy => Self {
                energy: full,
                ncharge: None,
                current: Pool::Energy,
            },
            Pool::NCharge => Self {
                energy: Float::default(),
                ncharge: Some(full),
                current: Pool::NCharge,
            },
        }
    }

    /// The float of `stats`' pool, made current; N-Charge full at its first use.
    fn float(&mut self, stats: EnergyStats) -> &mut Float {
        self.current = stats.pool;
        match stats.pool {
            Pool::Energy => &mut self.energy,
            Pool::NCharge => self.ncharge.get_or_insert(Float {
                value: stats.max,
                since: None,
            }),
        }
    }

    /// The current float.
    fn current(&self) -> &Float {
        match (self.current, &self.ncharge) {
            (Pool::NCharge, Some(ncharge)) => ncharge,
            _ => &self.energy,
        }
    }

    /// The pool the last stats given were of.
    #[must_use]
    pub fn pool(&self) -> Pool {
        self.current
    }

    /// N-Charge's value with its fraction as the last regenerate or set left it, `None` before
    /// its first use (when it is full).
    #[must_use]
    pub fn ncharge(&self) -> Option<f32> {
        self.ncharge.as_ref().map(|ncharge| ncharge.value)
    }

    /// The current value, with its fraction.
    #[must_use]
    pub fn value(&self) -> f32 {
        self.current().value
    }

    /// The whole number every check and spend reads: the current value truncated toward zero
    /// (`FUN_1408c0d20`).
    #[must_use]
    pub fn integer(&self) -> i32 {
        self.current().integer()
    }

    /// Brings the value of `stats`' pool up to `now`, the pool made current. While `alive`
    /// (current health above 0, `FUN_1408c2810`) it gains the time since its last regenerate *
    /// `stats.regen` * 0.1. It is clamped to [-75, `stats.max`], the stat itself. Otherwise
    /// its clock stops. It reports nothing: the client regenerates by itself.
    pub fn regenerate(&mut self, now: Instant, stats: EnergyStats, alive: bool) {
        self.float(stats).regenerate(now, stats, alive);
    }

    /// Whether a begin that costs `cost` passes `rule` ([`EnergyRule`]): for
    /// [`EnergyRule::NotBelowZero`] the cost is truncated toward zero first. The value is the
    /// current pool's at its last regenerate.
    #[must_use]
    pub fn may_begin(&self, cost: f32, rule: EnergyRule) -> bool {
        match rule {
            EnergyRule::AboveZero => cost <= 0.0 || self.integer() > 0,
            EnergyRule::NotBelowZero => !(whole_cost(cost) > 0 && self.integer() < 0),
        }
    }

    /// Spends `cost` by `rule` from `stats`' pool ([`EnergyRule`]): the whole number
    /// less the cost, truncated toward zero, is set, under the rule's guard. The value is the last
    /// regenerate's.
    pub fn spend(&mut self, cost: f32, rule: EnergyRule, stats: EnergyStats) -> Spend {
        let float = self.float(stats);
        match rule {
            EnergyRule::AboveZero => {
                if cost > 0.0 && float.integer() > 0 {
                    let left = (integer_value(float.integer()) - cost) as i32;
                    Spend::Paid(float.set(left, stats))
                } else if cost <= 0.0 {
                    Spend::Paid(None)
                } else {
                    Spend::Refused
                }
            }
            EnergyRule::NotBelowZero => {
                let left = float.integer().saturating_sub(whole_cost(cost));
                Spend::Paid(float.set(left, stats))
            }
        }
    }

    /// Sets `stats`' pool to `value` (`FUN_1408c2030`, `FUN_1408c2470`): below -75 it is
    /// -75, else above the integer maximum of `stats` it is that maximum. The new whole number
    /// when the old value, truncated, differs from it.
    #[must_use = "a changed whole number goes to the owner as SetCombatEnergyLocal"]
    pub fn set(&mut self, value: i32, stats: EnergyStats) -> Option<i32> {
        self.float(stats).set(value, stats)
    }

    /// Refills `stats`' pool to its integer maximum (`FUN_1408c1af0`, whose one caller in
    /// the exe is `FUN_14072f450`; nothing in trvd refills yet). The new whole number when it
    /// changed.
    #[must_use = "a changed whole number goes to the owner as SetCombatEnergyLocal"]
    pub fn refill(&mut self, stats: EnergyStats) -> Option<i32> {
        self.set(stats.max_integer(), stats)
    }

    /// `stats`' maximum changed from `old_max` to `stats.max` (`FUN_1408c25c0`): the
    /// energy's only by a modifier whose f5 holds bit 2 (module docs: no install modifier does),
    /// N-Charge's on every change of stat 42.
    #[must_use = "a changed whole number goes to the owner as SetCombatEnergyLocal"]
    pub fn rescale(&mut self, old_max: f32, stats: EnergyStats) -> Option<i32> {
        let float = self.float(stats);
        if !(old_max > 0.0 && float.value > 0.0) {
            return None;
        }
        let scaled = integer_value(float.integer()) / old_max * stats.max;
        let scaled = if scaled <= MIN_RESCALED {
            MIN_RESCALED
        } else {
            scaled
        };
        float.set(scaled as i32, stats)
    }
}

/// A 0x10E's cost as the exe takes it, truncated toward zero (`FUN_1407b7620`).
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
        pool: Pool::Energy,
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
    fn regen_tenth_of_stat_5() {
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
    fn regen_pauses_while_dead() {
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
    fn energy_clamps_to_range() {
        let t0 = Instant::now();
        let mut energy = at(10, t0);
        // A spend past the floor stops at -75.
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
    fn negative_regen_stops_at_floor() {
        let t0 = Instant::now();
        let draining = EnergyStats {
            regen: -100.0,
            ..STATS
        };
        // 10 a second away from 20: -60 after 8 s, -75 and no lower after 10 s or 100.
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
    fn whole_number_truncates() {
        let t0 = Instant::now();
        // 0.5 left: a 0x16E costing 15 is refused, a 0x10E costing 40 begins.
        let mut half = at(0, t0);
        half.regenerate(t0 + secs(0.1), STATS, true);
        assert!((half.value() - 0.5).abs() < 1e-4);
        assert!(!half.may_begin(15.0, EnergyRule::AboveZero));
        assert!(half.may_begin(40.0, EnergyRule::NotBelowZero));
        // -0.9 truncates to 0 as well: a 0x10E still begins.
        let mut debt = at(-1, t0);
        debt.regenerate(t0 + secs(0.02), STATS, true);
        assert!((debt.value() + 0.9).abs() < 1e-4, "{}", debt.value());
        assert_eq!(debt.integer(), 0);
        assert!(debt.may_begin(40.0, EnergyRule::NotBelowZero));
        // -1 and below refuse it; a cost of 0 passes either rule.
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
    fn spend_0x16e_needs_positive() {
        let t0 = Instant::now();
        let mut energy = at(10, t0);
        energy.regenerate(t0 + secs(1.5), STATS, true);
        assert!((energy.value() - 17.5).abs() < 1e-4);
        // The fraction is lost: 17 - 15.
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
        // A float cost truncates the difference toward zero: (int) (10 - 0.5) is 9.
        assert_eq!(fraction.spend(0.5, rule, STATS), Spend::Paid(Some(9)));
        assert_eq!(Spend::Refused.changed(), None);
    }

    #[test]
    fn spend_0x10e_takes_full_cost() {
        let t0 = Instant::now();
        let rule = EnergyRule::NotBelowZero;
        // 50 less a cost of 40.5 is 10, the cost truncated first.
        let mut energy = at(50, t0);
        assert_eq!(energy.spend(40.5, rule, STATS), Spend::Paid(Some(10)));
        // No guard: from 10 to -30, and on to -70.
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
    fn set_reports_whole_changes() {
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
    fn rescale_keeps_share() {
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
    fn energy_reads_stats_3_5() {
        let mut base = [0.0; crate::stats::STAT_COUNT];
        base[crate::stats::MAX_ENERGY] = 90.0;
        base[ENERGY_REGEN] = 30.0;
        let stats = EnergyStats::of(&StatSheet::new(base));
        assert_eq!(
            stats,
            EnergyStats {
                max: 90.0,
                regen: 30.0,
                pool: Pool::Energy,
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

    #[test]
    fn explorer_mode_3_routes_ncharge() {
        let mut base = [0.0; crate::stats::STAT_COUNT];
        base[crate::stats::MAX_ENERGY] = 90.0;
        base[ENERGY_REGEN] = 30.0;
        base[MAX_NCHARGE] = 110.0;
        base[NCHARGE_REGEN] = 90.0;
        let mut sheet = StatSheet::new(base);
        // Mode 3 routes to N-Charge for an explorer alone.
        assert_eq!(EnergyStats::routed(&sheet, NCHARGE_MODE).pool, Pool::Energy);
        sheet.explore(true);
        assert_eq!(EnergyStats::routed(&sheet, 0).pool, Pool::Energy);
        let (energy, ncharge) = (EnergyStats::of(&sheet), EnergyStats::routed(&sheet, 3));
        assert_eq!((ncharge.max, ncharge.regen), (110.0, 90.0));
        // N-Charge is full at its first use; a spend of it leaves the energy as it was.
        let t0 = Instant::now();
        let mut pools = Energy::full(energy);
        assert_eq!(pools.ncharge(), None);
        pools.regenerate(t0, ncharge, true);
        assert_eq!((pools.pool(), pools.integer()), (Pool::NCharge, 110));
        let spent = pools.spend(80.0, EnergyRule::NotBelowZero, ncharge);
        assert_eq!(spent, Spend::Paid(Some(30)));
        pools.regenerate(t0, energy, true);
        assert_eq!((pools.pool(), pools.integer()), (Pool::Energy, 90));
        // Each regenerates by its own stat on its own clock: 9 a second, 3 a second.
        pools.regenerate(t0 + secs(2.0), ncharge, true);
        assert_eq!(pools.integer(), 48);
        pools.regenerate(t0 + secs(2.0), energy, true);
        assert_eq!(pools.integer(), 90, "the energy was full");
        assert_eq!(pools.set(-200, ncharge), Some(-75));
        assert_eq!(pools.ncharge(), Some(-75.0));
        assert_eq!(pools.set(10, energy), Some(10));
        assert_eq!(pools.ncharge(), Some(-75.0));
    }
}

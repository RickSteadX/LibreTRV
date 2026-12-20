//! What one hit does, from the attacker's stats and the target's.

use libretrv_content::tables::DamageInfo;

use crate::stats::{STAT_COUNT, StatSheet};

/// Physical damage, the stat of damage type 0.
pub const PHYSICAL_DAMAGE: usize = 0;
/// Spell damage, the stat of damage type 1.
pub const SPELL_DAMAGE: usize = 1;
/// The critical hit chance, in tenths of a percent.
pub const CRITICAL_HIT_CHANCE: usize = 7;
/// The factor on damage taken.
pub const INCOMING_DAMAGE: usize = 11;
/// The factor on damage dealt.
pub const OUTGOING_DAMAGE: usize = 12;
/// The critical hit damage, in percent.
pub const CRITICAL_HIT_DAMAGE: usize = 22;
/// The double hit chance, in tenths of a percent.
pub const DOUBLE_HIT_CHANCE: usize = 31;
/// Light (the stat names of `FUN_140873600`).
pub const LIGHT: usize = 39;
/// The stat the light factor sets against [`LIGHT`].
pub const DARK: usize = 40;

/// Field 18's bit that leaves out the outgoing and incoming factors (`FUN_1408bfb90`).
pub const NO_DAMAGE_FACTORS: i64 = 4;

/// Damage type 4, ClassPreferred: a hit of it takes its attacker's class's preferred type
/// ([`class_preferred`]; `FUN_140765e60`, `FUN_1408bfb90`).
pub(crate) const CLASS_PREFERRED: i64 = 4;

/// The stats a hit reads of an attacker or a target: every stat of a sheet as the
/// client computes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CombatStats {
    values: [f32; STAT_COUNT],
}

impl CombatStats {
    /// The stats of `sheet`, each as [`StatSheet::value`] computes it.
    #[must_use]
    pub fn of(sheet: &StatSheet) -> Self {
        Self {
            values: sheet.values(),
        }
    }

    /// Stats of `values` (for mobs and for tests).
    #[must_use]
    pub fn from_values(values: [f32; STAT_COUNT]) -> Self {
        Self { values }
    }

    /// These stats with their factor on damage dealt ([`OUTGOING_DAMAGE`]) times `factor`: a
    /// Shadow Tower member's class bonus ([`crate::pads::Pads::class_bonus`]). The wiki's
    /// "bonus to damage" is taken to be that factor.
    #[must_use]
    pub(crate) fn dealing(mut self, factor: f32) -> Self {
        self.values[OUTGOING_DAMAGE] *= factor;
        self
    }

    /// These stats with stat `stat` at `value`; as they are past the array.
    #[must_use]
    pub(crate) fn with_stat(mut self, stat: usize, value: f32) -> Self {
        if let Some(held) = self.values.get_mut(stat) {
            *held = value;
        }
        self
    }

    /// Stat `stat`; 0 past the array, as the client's getter has none.
    #[must_use]
    pub fn stat(&self, stat: usize) -> f32 {
        self.values.get(stat).copied().unwrap_or(0.0)
    }

    /// The stat an attack of `info` adds: field 26's, else the damage type's.
    pub(crate) fn damage_stat(&self, info: &DamageInfo) -> Option<f32> {
        let stat = if info.stat == -1 {
            match info.damage_type {
                0 => PHYSICAL_DAMAGE,
                1 => SPELL_DAMAGE,
                _ => return None,
            }
        } else {
            usize::try_from(info.stat).ok()?
        };
        Some(self.stat(stat))
    }
}

/// One hit as its attacker deals it ([`damage_dealt`]), before the target's side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dealt {
    /// The share of the target's maximum health in it, which the outgoing factor leaves alone.
    pub share: i64,
    /// The whole amount.
    pub amount: i64,
    /// Whether it is critical (combat text kind 3).
    pub critical: bool,
    /// Whether it lands twice ([`DOUBLE_HIT_CHANCE`]).
    pub double: bool,
    /// Field 18 of the attack ([`NO_DAMAGE_FACTORS`]).
    pub flags: i64,
}

impl Dealt {
    /// A hit of `amount` with no share, roll or flag: a mob's swing until mobs have attacks of
    /// their own, which takes a share of the player's maximum the host chooses.
    #[cfg(test)]
    #[must_use]
    pub fn flat(amount: i64) -> Self {
        Self {
            share: 0,
            amount,
            critical: false,
            double: false,
            flags: 0,
        }
    }
}

/// Truncates `value` towards 0 into an int64, as the exe's casts do (saturating; NaN is 0).
fn whole(value: f32) -> i64 {
    value as i64
}

/// The attacker's side of a hit of `info` on a target of `target_max_health`,
/// `attacker` being the hitting entity's owner's stats (`None` for one without: the stat part,
/// the critical hit and the double hit need them).
pub fn damage_dealt(
    attacker: Option<&CombatStats>,
    info: &DamageInfo,
    target_max_health: i64,
    roll: &mut dyn FnMut() -> f32,
) -> Dealt {
    let max = target_max_health as f32;
    let share = whole(max * info.health_share);
    let mut amount = whole(max * info.health_share + info.flat as f32);
    let mut critical = false;
    let mut double = false;
    if let Some(stats) = attacker {
        if let Some(stat) = stats.damage_stat(info) {
            amount = whole(amount as f32 + stat * info.factor);
        }
        if info.critical > 0.0
            && roll() <= stats.stat(CRITICAL_HIT_CHANCE) * 0.001 + info.critical_chance
        {
            critical = true;
            let gained = amount as f32 * stats.stat(CRITICAL_HIT_DAMAGE) * 0.01 * info.critical;
            amount = whole(gained + amount as f32);
        }
        double = roll() <= stats.stat(DOUBLE_HIT_CHANCE) * 0.001;
    }
    Dealt {
        share,
        amount,
        critical,
        double,
        flags: info.flags,
    }
}

/// The target's side of `dealt`: what it takes from the target's health, at least
#[must_use]
pub fn damage_taken(
    dealt: &Dealt,
    attacker: Option<&CombatStats>,
    target: Option<&CombatStats>,
) -> i64 {
    let mut amount = dealt.amount;
    if dealt.flags & NO_DAMAGE_FACTORS == 0 {
        if let Some(attacker) = attacker {
            let part = whole((amount - dealt.share) as f32 * attacker.stat(OUTGOING_DAMAGE)).max(0);
            amount = part.saturating_add(dealt.share).max(0);
        }
        if let Some(target) = target {
            let light = light_factor(target, attacker);
            amount = whole(target.stat(INCOMING_DAMAGE) * light * amount as f32);
        }
    }
    amount.max(0)
}

/// The factor of a hit on `target` by `attacker` from their [`LIGHT`] and [`DARK`]
/// (`FUN_140931e50`). It is 1 without darkness on either side. Else the darkness one side has
/// beyond the other's is set against the other's light. That gives `4725 / (excess + 3500) - 0.35`
/// within 0 and 1, plus or minus `darkness * 0.1 / (darkness + 50000)`, at least 0.
#[must_use]
fn light_factor(target: &CombatStats, attacker: Option<&CombatStats>) -> f32 {
    let Some(attacker) = attacker else {
        return 1.0;
    };
    let mut target_dark = target.stat(DARK);
    let attacker_dark = attacker.stat(DARK);
    // `FUN_140931e50`'s pair: the value the factor shrinks with as it passes `against`, and the
    // bonus. Darker attackers hit harder unless the target's light passes their darkness; darker
    // targets take less unless the attacker's light passes theirs.
    let mut pair = None;
    if attacker_dark > 0.0 {
        let mut excess = attacker_dark;
        if target_dark > 0.0 {
            if attacker_dark <= target_dark {
                target_dark -= attacker_dark;
                excess = 0.0;
            } else {
                excess -= target_dark;
                target_dark = 0.0;
            }
        }
        if excess > 0.0 {
            pair = Some((
                target.stat(LIGHT),
                excess,
                excess * 0.1 / (excess + 50_000.0),
            ));
        }
    }
    let (passing, against, bonus) = match pair {
        Some(pair) => pair,
        None if target_dark <= 0.0 => return 1.0,
        None => (
            target_dark,
            attacker.stat(LIGHT),
            -(target_dark * 0.1 / (target_dark + 50_000.0)),
        ),
    };
    if passing <= 0.0 && against <= 0.0 {
        return 1.0;
    }
    let excess = if passing <= against {
        0.0
    } else {
        passing - against
    };
    let factor = (4725.0 / (excess + 3500.0) - 0.35).clamp(0.0, 1.0);
    (factor + bonus).max(0.0)
}

// Knockback

/// Stability, which takes from a knockback's strength (`FUN_1408c0d70` reads stat 6).
pub(crate) const STABILITY: usize = 6;

/// The velocity, in blocks a second, that a hit of `info` gives a target of `most` health and
/// `stability` whose hit took `taken`, `away` being the target's place less the attacker's; `None`
/// for none (`FUN_1408bfb90`, `FUN_1408c0d70`, `FUN_1408c1170`).
#[must_use]
pub fn knockback(
    info: &DamageInfo,
    taken: f64,
    most: f64,
    stability: f32,
    away: [f32; 3],
    velocity: [f32; 3],
) -> Option<[f32; 3]> {
    let from = info.knockback_from as f64;
    if taken < from {
        return None;
    }
    let base = info.knockback_factor * info.knockback;
    let mut strength = 0.0;
    if base > 0.0 && most > 0.0 {
        let share = (15.0 * taken / most) as f32;
        strength = (share.clamp(0.75, 1.25) * base - stability * 0.0025).max(0.0);
    }
    let strength = strength.max(info.knockback_min);
    let length = away.iter().map(|axis| axis * axis).sum::<f32>().sqrt();
    let (x, z) = (away[0] / length, away[2] / length);
    let ground = x * x + z * z;
    if !length.is_normal() || ground <= 0.001 || (strength <= 0.0 && info.knockup <= 0.0) {
        return None;
    }
    let (x, z) = (x / ground.sqrt(), z / ground.sqrt());
    let up = (0.33 * strength).min(0.66).max(info.knockup);
    let push = [5.0 * strength * x, 5.0 * up, 5.0 * strength * z];
    Some(std::array::from_fn(|k| push[k] + velocity[k]))
}

// Damage type 4

/// What damage type 4 ([`CLASS_PREFERRED`]) reads of a hit's attacker: its class's preferred
/// type, its class prefab's f18 (libretrv-content's `ClassGear::preferred_damage_type`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreferredType {
    /// No class: neither the attacker nor its owner has the class component (index 10). A type-4
    /// hit from it lands nothing (`FUN_140931d80` gives -1, and `FUN_1408bfb90` rejects a
    /// hit of type -1). A mob is such an attacker.
    Classless,
    /// A class whose prefab leaves f18 out, or one the content holds no gear table for: the
    /// class definition's default, unknown. trvd keeps the hit's type 4, which adds no stat.
    Unknown,
    /// The class's f18: 0 physical damage or 1 spell damage in 103-457.
    Of(i64),
}

/// `info` as an attacker whose class gives `preferred` deals it: damage type 4
/// ([`CLASS_PREFERRED`]) replaced by the class's preferred type, any other type as it is.
#[must_use]
pub(crate) fn class_preferred(info: &DamageInfo, preferred: PreferredType) -> Option<DamageInfo> {
    if info.damage_type != CLASS_PREFERRED {
        return Some(*info);
    }
    match preferred {
        PreferredType::Classless => None,
        PreferredType::Unknown => Some(*info),
        PreferredType::Of(damage_type) => Some(DamageInfo {
            damage_type,
            ..*info
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stats of zero but for the multipliers at 1 and `set`.
    fn stats(set: &[(usize, f32)]) -> CombatStats {
        let mut values = [0.0; STAT_COUNT];
        values[INCOMING_DAMAGE] = 1.0;
        values[OUTGOING_DAMAGE] = 1.0;
        for &(stat, value) in set {
            values[stat] = value;
        }
        CombatStats::from_values(values)
    }

    /// The knight's basic attack.
    fn knight() -> DamageInfo {
        DamageInfo {
            flat: 150,
            damage_type: 0,
            factor: 4.55,
            critical: 1.0,
            ..DamageInfo::DEFAULT
        }
    }

    /// A roll that gives `rolls` in turn and fails past them.
    fn rolls(rolls: &[f32]) -> impl FnMut() -> f32 + '_ {
        let mut next = rolls.iter();
        move || *next.next().expect("no more rolls")
    }

    #[test]
    fn hit_adds_damage_and_crit() {
        let attacker = stats(&[
            (PHYSICAL_DAMAGE, 100.0),
            (CRITICAL_HIT_CHANCE, 73.0),
            (CRITICAL_HIT_DAMAGE, 50.0),
        ]);
        // 150 + 100 * 4.55 = 605; not critical at a roll above 7.3 %.
        let plain = damage_dealt(Some(&attacker), &knight(), 1000, &mut rolls(&[0.08, 0.5]));
        assert_eq!(
            plain,
            Dealt {
                share: 0,
                amount: 605,
                critical: false,
                double: false,
                flags: 0
            }
        );
        // Critical at 0.05: 605 + 605 * 50 * 0.01 = 907.5, truncated.
        let critical = damage_dealt(Some(&attacker), &knight(), 1000, &mut rolls(&[0.05, 0.5]));
        assert_eq!((critical.amount, critical.critical), (907, true));
        assert_eq!(damage_taken(&critical, Some(&attacker), None), 907);
        // A spell attack takes spell damage, not physical.
        let spell = DamageInfo {
            damage_type: 1,
            ..knight()
        };
        let mage = stats(&[(PHYSICAL_DAMAGE, 100.0), (SPELL_DAMAGE, 20.0)]);
        assert_eq!(
            damage_dealt(Some(&mage), &spell, 1000, &mut rolls(&[0.9, 0.9])).amount,
            150 + 91
        );
        // Field 26 names the stat itself; another damage type adds none.
        let named = DamageInfo {
            stat: 14,
            factor: 0.5,
            ..knight()
        };
        let miner = stats(&[(14, 1000.0)]);
        assert_eq!(
            damage_dealt(Some(&miner), &named, 1000, &mut rolls(&[0.9, 0.9])).amount,
            650
        );
        let mining = DamageInfo {
            damage_type: 3,
            ..knight()
        };
        assert_eq!(
            damage_dealt(Some(&miner), &mining, 1000, &mut rolls(&[0.9, 0.9])).amount,
            150
        );
    }

    #[test]
    fn crit_chance_reads_field_28() {
        let attacker = stats(&[(CRITICAL_HIT_DAMAGE, 100.0)]);
        let bonus = DamageInfo {
            critical_chance: 0.5,
            ..knight()
        };
        let hit = damage_dealt(Some(&attacker), &bonus, 1000, &mut rolls(&[0.4, 0.5]));
        assert_eq!((hit.amount, hit.critical), (300, true));
        // Field 25 at 0: no critical roll at all, only the double hit's.
        let never = DamageInfo {
            critical: 0.0,
            ..bonus
        };
        let hit = damage_dealt(Some(&attacker), &never, 1000, &mut rolls(&[0.0]));
        assert_eq!((hit.amount, hit.critical), (150, false));
        // Field 25 scales the gain: 150 + 150 * 100 * 0.01 * 2.
        let double_gain = DamageInfo {
            critical: 2.0,
            ..bonus
        };
        let hit = damage_dealt(Some(&attacker), &double_gain, 1000, &mut rolls(&[0.0, 0.5]));
        assert_eq!(hit.amount, 450);
    }

    #[test]
    fn double_hit_follows_chance() {
        let sure = stats(&[(DOUBLE_HIT_CHANCE, 1000.0)]);
        let hit = damage_dealt(Some(&sure), &knight(), 1000, &mut rolls(&[0.9, 0.99]));
        assert!(hit.double);
        let never = stats(&[]);
        assert!(!damage_dealt(Some(&never), &knight(), 1000, &mut rolls(&[0.9, 0.3])).double);
        // No stats: the flat amount alone, and no roll is asked for.
        let hit = damage_dealt(None, &knight(), 1000, &mut rolls(&[]));
        assert_eq!(hit, Dealt::flat(150));
    }

    #[test]
    fn target_side_applies_factors() {
        let shared = DamageInfo {
            health_share: 0.1,
            flat: 50,
            damage_type: -1,
            ..knight()
        };
        let attacker = stats(&[(OUTGOING_DAMAGE, 1.5)]);
        let dealt = damage_dealt(Some(&attacker), &shared, 1000, &mut rolls(&[0.9, 0.9]));
        assert_eq!((dealt.share, dealt.amount), (100, 150));
        // 100 + 50 * 1.5.
        assert_eq!(damage_taken(&dealt, Some(&attacker), None), 175);
        // Then the target's incoming factor on the whole: 0.5 * 175, truncated.
        let target = stats(&[(INCOMING_DAMAGE, 0.5)]);
        assert_eq!(damage_taken(&dealt, Some(&attacker), Some(&target)), 87);
        // Field 18's bit 2 leaves both factors out.
        let unfactored = Dealt {
            flags: NO_DAMAGE_FACTORS,
            ..dealt
        };
        assert_eq!(
            damage_taken(&unfactored, Some(&attacker), Some(&target)),
            150
        );
        // Never below 0.
        let negative = stats(&[(INCOMING_DAMAGE, -2.0)]);
        assert_eq!(damage_taken(&dealt, None, Some(&negative)), 0);
        // A mob's swing: a flat share through the player's incoming factor alone.
        assert_eq!(damage_taken(&Dealt::flat(30), None, Some(&target)), 15);
    }

    #[test]
    fn light_and_darkness_set_the_factor() {
        let plain = stats(&[]);
        assert_eq!(light_factor(&plain, Some(&plain)), 1.0);
        assert_eq!(light_factor(&plain, None), 1.0);
        let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
        // A dark target hit by an attacker without light: 4725 / 4500 - 0.35, less the bonus.
        let dark = stats(&[(DARK, 1000.0)]);
        let expected = 4725.0 / 4500.0 - 0.35 - 100.0 / 51_000.0;
        assert!(close(light_factor(&dark, Some(&plain)), expected));
        // The attacker's light at the target's darkness: the factor's top, less the bonus.
        let bright = stats(&[(LIGHT, 1000.0)]);
        assert!(close(
            light_factor(&dark, Some(&bright)),
            1.0 - 100.0 / 51_000.0
        ));
        // A dark attacker on a target whose light falls short: the top, plus the bonus.
        let darker = stats(&[(DARK, 2000.0)]);
        let dim = stats(&[(LIGHT, 500.0)]);
        assert!(close(
            light_factor(&dim, Some(&darker)),
            1.0 + 200.0 / 52_000.0
        ));
        // A target whose light passes the attacker's darkness takes less.
        let lit = stats(&[(LIGHT, 4000.0)]);
        let expected = 4725.0 / 5500.0 - 0.35 + 200.0 / 52_000.0;
        assert!(close(light_factor(&lit, Some(&darker)), expected));
        // Darkness on both sides: only the excess counts.
        let both = stats(&[(DARK, 1500.0)]);
        assert!(close(
            light_factor(&both, Some(&darker)),
            light_factor(&plain, Some(&stats(&[(DARK, 500.0)])))
        ));
        assert_eq!(light_factor(&darker, Some(&darker)), 1.0);
    }

    #[test]
    fn type4_hit_takes_preferred_type() {
        let preferred = DamageInfo {
            damage_type: CLASS_PREFERRED,
            factor: 0.5,
            ..knight()
        };
        let mage = stats(&[(PHYSICAL_DAMAGE, 100.0), (SPELL_DAMAGE, 40.0)]);
        let dealt = |info: &DamageInfo| {
            damage_dealt(Some(&mage), info, 1000, &mut rolls(&[0.9, 0.9])).amount
        };
        // A class preferring spell damage: 150 + 40 * 0.5.
        let spell = class_preferred(&preferred, PreferredType::Of(1)).unwrap();
        assert_eq!(spell.damage_type, 1);
        assert_eq!(dealt(&spell), 170);
        // One preferring physical damage: 150 + 100 * 0.5.
        let physical = class_preferred(&preferred, PreferredType::Of(0)).unwrap();
        assert_eq!(dealt(&physical), 200);
        // A class without f18 keeps type 4, which adds no stat: 150.
        let unknown = class_preferred(&preferred, PreferredType::Unknown).unwrap();
        assert_eq!((unknown, dealt(&unknown)), (preferred, 150));
        // No class: nothing lands.
        assert_eq!(class_preferred(&preferred, PreferredType::Classless), None);
        // Any other type stays as it is, types 5 and 6 among them.
        for damage_type in [-1, 0, 1, 3, 5, 6] {
            let other = DamageInfo {
                damage_type,
                ..knight()
            };
            for class in [
                PreferredType::Classless,
                PreferredType::Unknown,
                PreferredType::Of(1),
            ] {
                assert_eq!(class_preferred(&other, class), Some(other));
            }
        }
    }

    #[test]
    fn knockback_is_f10_times_f9() {
        // Made-up: a hit of a tenth of 100 health (held to 1.25 * the base), along +x.
        let push = |f9: f32, f10: f32| {
            let info = DamageInfo {
                knockback: f9,
                knockback_factor: f10,
                ..DamageInfo::DEFAULT
            };
            knockback(&info, 10.0, 100.0, 0.0, [1.0, 0.0, 0.0], [0.0; 3]).map(|push| push[0])
        };
        // 5 * 1.25 * f10 * f9.
        assert_eq!(push(2.0, 0.5), Some(6.25));
        assert_eq!(push(1.0, 0.5), Some(3.125));
        // f9 0 leaves f14, here 0, and with no f23 there is no push at all.
        assert_eq!(push(0.0, 0.5), None);
    }
}

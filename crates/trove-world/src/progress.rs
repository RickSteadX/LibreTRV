//! Class levels and experience: a player's progress in each class, the experience a kill grants,
//! and the levels it gains (troved shows them with the class progression 0x14 and
//! `GrantExperience`, docs/research/ps4-stub.md section 7).
//!
//! FACT, the 103-457 client's table at 0x14135f190 (read by `FUN_140810e80`), the same as the PS4
//! server stub's (its eboot at 0x18cfbf4): the experience that takes a class from level `l` to
//! `l + 1` is [`XP_TO_NEXT`]`[l]`, and the table ends at level [`MAX_LEVEL`] with 0xFFFFFFFF. A
//! class's experience counts up from 0 in each level (0x14 field 1, "experience per class below
//! the level cap", FACT; the stub's capture: level 6, 101 into it, 1,031 in all).
//!
//! A kill of a mob grants the killer's active class [`KILL_XP`] (OBSERVED: `GrantExperience (6)`
//! on the killer in 6 of 34 of S1's kills, docs/research/s8-combat.md section 4; troved grants it
//! for every kill).

/// The highest class level (FACT: the table's last entry is 0xFFFFFFFF there).
pub const MAX_LEVEL: u32 = 30;

/// The experience that takes a class from level `l` to `l + 1`, at index `l`; index 0 is unused
/// (FACT, module docs).
pub const XP_TO_NEXT: [u32; MAX_LEVEL as usize] = [
    0, 20, 40, 120, 300, 450, 1_155, 1_500, 2_900, 3_200, 8_110, 13_300, 18_900, 24_570, 34_320,
    44_440, 55_440, 83_160, 118_800, 165_000, 327_600, 354_900, 573_300, 614_250, 826_875, 945_000,
    1_215_000, 1_485_000, 2_295_000, 2_907_000,
];

/// The experience a mob's kill grants the killer's active class (OBSERVED value, module docs).
pub const KILL_XP: u32 = 6;

/// A class's progress: its level and the experience gathered in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Progress {
    /// 1 to [`MAX_LEVEL`].
    pub level: u32,
    /// The experience into this level: below [`Progress::to_next`], 0 at [`MAX_LEVEL`].
    pub xp: u32,
}

impl Default for Progress {
    fn default() -> Self {
        Self::START
    }
}

impl Progress {
    /// A class just owned: level 1, no experience.
    pub const START: Self = Self { level: 1, xp: 0 };

    /// The progress `level` with `xp` into it as a store holds it, made sound: the level within 1
    /// to [`MAX_LEVEL`], the experience below what the level needs (0 at the cap).
    #[must_use]
    pub fn new(level: i64, xp: i64) -> Self {
        let level = u32::try_from(level.clamp(1, i64::from(MAX_LEVEL))).unwrap_or(1);
        let xp = u32::try_from(xp.max(0)).unwrap_or(u32::MAX);
        let xp = match Self::needed(level) {
            Some(need) => xp.min(need - 1),
            None => 0,
        };
        Self { level, xp }
    }

    /// The experience `level` needs to the next level; `None` at [`MAX_LEVEL`].
    #[must_use]
    pub fn needed(level: u32) -> Option<u32> {
        (level < MAX_LEVEL).then(|| XP_TO_NEXT[level as usize])
    }

    /// The experience this progress still needs to the next level; `None` at [`MAX_LEVEL`].
    #[must_use]
    pub fn to_next(self) -> Option<u32> {
        Self::needed(self.level).map(|need| need - self.xp)
    }

    /// This progress after `amount` more experience, and how many levels it gained. Experience
    /// past [`MAX_LEVEL`] is not kept.
    #[must_use]
    pub fn gain(self, amount: u32) -> (Self, u32) {
        let mut progress = self;
        let mut left = amount;
        let mut levels = 0;
        while let Some(need) = progress.to_next() {
            if left < need {
                progress.xp += left;
                return (progress, levels);
            }
            left -= need;
            progress.level += 1;
            progress.xp = 0;
            levels += 1;
        }
        (progress, levels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_gives_the_stubs_totals() {
        // The stub's capture: level 5 starts at 480 in all, level 6 at 930, level 7 at 2,085.
        let total = |level: u32| -> u32 { XP_TO_NEXT[1..level as usize].iter().sum() };
        assert_eq!((total(5), total(6), total(7)), (480, 930, 2_085));
        assert_eq!(XP_TO_NEXT[29], 2_907_000);
        assert_eq!(Progress::needed(MAX_LEVEL), None);
    }

    #[test]
    fn experience_fills_levels_in_turn_and_stops_at_the_cap() {
        let start = Progress::START;
        assert_eq!(start.gain(KILL_XP), (Progress { level: 1, xp: 6 }, 0));
        // 20 takes level 1 to 2, 40 more to 3; 5 is left.
        assert_eq!(start.gain(65), (Progress { level: 3, xp: 5 }, 2));
        assert_eq!(start.gain(20), (Progress { level: 2, xp: 0 }, 1));
        // At the cap nothing more is kept.
        let top = Progress::new(30, 0);
        assert_eq!(top.gain(1_000_000), (top, 0));
        let near = Progress::new(29, 2_906_999);
        assert_eq!(near.gain(10), (Progress { level: 30, xp: 0 }, 1));
    }

    #[test]
    fn stored_values_are_made_sound() {
        assert_eq!(Progress::new(0, -5), Progress::START);
        assert_eq!(Progress::new(99, 7), Progress { level: 30, xp: 0 });
        assert_eq!(Progress::new(1, 500), Progress { level: 1, xp: 19 });
        assert_eq!(Progress::new(6, 101), Progress { level: 6, xp: 101 });
    }
}

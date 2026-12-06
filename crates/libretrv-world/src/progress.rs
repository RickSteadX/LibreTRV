//! Class levels and experience: a player's progress in each class, the experience a kill grants,
//! and the levels it gains (trvd shows them with the class progression 0x14 and
//! `GrantExperience`, docs/research/ps4-stub.md section 7).
//!
//! FACT, the 103-457 client's table at 0x14135f190 (read by `FUN_140810e80`), the same as the PS4
//! server stub's (its eboot at 0x18cfbf4): the experience that takes a class from level `l` to
//! `l + 1` is [`XP_TO_NEXT`]`[l]`, and the table ends at level [`MAX_LEVEL`] with 0xFFFFFFFF. A
//! class's experience counts up from 0 in each level (0x14 field 1, "experience per class below
//! the level cap", FACT; the stub's capture: level 6, 101 into it, 1,031 in all).
//! A kill grants tuning.yaml's xp `kill` (OBSERVED: `GrantExperience (6)` in 6 of 34 of S1's kills,
//! docs/research/s8-combat.md section 4) × [`crate::stats::StatSheet::experience_factor`]. At the
//! cap Paragon levels count up in field 10 (the client's own words,
//! `$PlayerCommand_GetXP_Prestige_Display`: "Level: {0} - Paragon: {1} -- {2} / {3}"; FACT,
//! `FUN_140645500`), one each [`PARAGON_XP`] (FACT, `FUN_140647240`; INFERRED that kills
//! fill them at that rate), shown modulo 1,000 (FACT, `FUN_14035e840`). TRV mastery ([`Mastery`])
//! follows [`libretrv_content::tables::MasteryTable`].

use libretrv_content::tables::{ExperienceCoin, MasteryTable};

use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::inventory::InventoryRefusal;
use crate::moves::{InventoryError, inventory_events};
use crate::registry::Registry;

/// The highest class level (FACT: the table's last entry is 0xFFFFFFFF there).
pub const MAX_LEVEL: u32 = 30;

/// The experience that takes a class from level `l` to `l + 1`, at index `l`; index 0 is unused
/// (FACT).
pub const XP_TO_NEXT: [u32; MAX_LEVEL as usize] = [
    0, 20, 40, 120, 300, 450, 1_155, 1_500, 2_900, 3_200, 8_110, 13_300, 18_900, 24_570, 34_320,
    44_440, 55_440, 83_160, 118_800, 165_000, 327_600, 354_900, 573_300, 614_250, 826_875, 945_000,
    1_215_000, 1_485_000, 2_295_000, 2_907_000,
];

/// The experience of one Paragon level at the cap: the table's last step.
pub const PARAGON_XP: u32 = XP_TO_NEXT[MAX_LEVEL as usize - 1];

/// A class's progress: its level and the experience gathered in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Progress {
    /// 1 to [`MAX_LEVEL`].
    pub level: u32,
    /// The experience into this level, below [`Progress::to_next`]; at [`MAX_LEVEL`], into the
    /// next Paragon level, below [`PARAGON_XP`].
    pub xp: u32,
    /// The Paragon levels gathered at [`MAX_LEVEL`]; 0 below it.
    pub paragon: u32,
}

impl Default for Progress {
    fn default() -> Self {
        Self::START
    }
}

impl Progress {
    /// A class just owned: level 1, no experience.
    pub const START: Self = Self {
        level: 1,
        xp: 0,
        paragon: 0,
    };

    /// `level` with `xp` into it and no Paragon level, unchecked: for tests and fixtures.
    #[must_use]
    pub const fn at(level: u32, xp: u32) -> Self {
        Self {
            level,
            xp,
            paragon: 0,
        }
    }

    /// The progress `level` with `xp` into it as a store holds it, made sound: the level within 1
    /// to [`MAX_LEVEL`], the experience below what the level needs, no Paragon level.
    #[must_use]
    pub fn new(level: i64, xp: i64) -> Self {
        Self::stored(level, xp, 0)
    }

    /// [`Progress::new`] with `paragon` Paragon levels, kept at [`MAX_LEVEL`] only; at the cap
    /// the experience is below [`PARAGON_XP`].
    #[must_use]
    pub fn stored(level: i64, xp: i64, paragon: i64) -> Self {
        let level = u32::try_from(level.clamp(1, i64::from(MAX_LEVEL))).unwrap_or(1);
        let xp = u32::try_from(xp.max(0)).unwrap_or(u32::MAX);
        let need = Self::needed(level).unwrap_or(PARAGON_XP);
        let paragon = if level == MAX_LEVEL {
            u32::try_from(paragon.max(0)).unwrap_or(u32::MAX)
        } else {
            0
        };
        Self {
            level,
            xp: xp.min(need - 1),
            paragon,
        }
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

    /// This progress after `amount` more experience, and how many class levels it gained.
    /// Experience at [`MAX_LEVEL`] fills Paragon levels.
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
        let gathered = u64::from(progress.xp) + u64::from(left);
        let up = gathered / u64::from(PARAGON_XP);
        progress.paragon = progress
            .paragon
            .saturating_add(u32::try_from(up).unwrap_or(u32::MAX));
        progress.xp = u32::try_from(gathered % u64::from(PARAGON_XP)).unwrap_or(0);
        (progress, levels)
    }

    /// This progress after `amount` more experience earned in play: [`Progress::gain`], or on a
    /// `trial` class levels up to [`crate::TRIAL_LEVEL`] and no experience once there (module
    /// docs of `crate::class`). Also how many class levels it gained and how much of `amount`
    /// counted, which the player is told (`GrantExperience`; 0 at the cap, which the client
    /// shows in its trial form, `$XPGainedTrialFormat`).
    #[must_use]
    pub fn earned(self, amount: u32, trial: bool) -> (Self, u32, u32) {
        if !trial {
            let (after, levels) = self.gain(amount);
            return (after, levels, amount);
        }
        let mut progress = self;
        let mut left = amount;
        let mut levels = 0;
        while progress.level < crate::TRIAL_LEVEL {
            let Some(need) = progress.to_next() else {
                break;
            };
            if left < need {
                progress.xp += left;
                left = 0;
                break;
            }
            left -= need;
            progress.level += 1;
            progress.xp = 0;
            levels += 1;
        }
        (progress, levels, amount - left)
    }

    /// The experience this progress holds in all, from level 1 at 0: every level's below its
    /// own, the Paragon levels' and the experience into the current one.
    #[must_use]
    pub fn total(self) -> u64 {
        let below: u64 = XP_TO_NEXT[1..self.level as usize]
            .iter()
            .map(|&need| u64::from(need))
            .sum();
        below + u64::from(self.paragon) * u64::from(PARAGON_XP) + u64::from(self.xp)
    }

    /// This progress after an admin's `change` (`trvctl xp grant`, `trvctl level set`;
    /// ours), and the experience that takes it there, 0 when it goes down.
    #[must_use]
    pub fn changed(self, change: ProgressChange) -> (Self, u32) {
        match change {
            ProgressChange::Gain(amount) => {
                let (after, _) = self.gain(amount);
                let gained = after.total().saturating_sub(self.total());
                (after, u32::try_from(gained).unwrap_or(u32::MAX))
            }
            ProgressChange::SetLevel(level) => {
                // The Paragon levels stay at the cap (ours).
                let after = Self::stored(i64::from(level), 0, i64::from(self.paragon));
                let gained = after.total().saturating_sub(self.total());
                (after, u32::try_from(gained).unwrap_or(u32::MAX))
            }
        }
    }
}

/// A mastery track: TRV mastery (0x1C4, `prefabs/meta/meta.binfab`), Geode mastery (0x360,
/// `geodemeta.binfab`) or Battle Level (0x2C2, `pvpmeta.binfab`), which read alike (FACT, the
/// three components' shared layout and visitor) and each give the stats of their levels under
/// their own label.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Track {
    /// TRV mastery.
    Trv,
    /// Geode mastery.
    Geode,
    /// Battle Level, the PvP track.
    Pvp,
}

impl Track {
    /// Every track.
    pub const ALL: [Self; 3] = [Self::Trv, Self::Geode, Self::Pvp];

    /// The track's table in `content`.
    #[must_use]
    pub fn table(self, content: &crate::WorldContent) -> &MasteryTable {
        match self {
            Self::Trv => &content.mastery,
            Self::Geode => &content.geode_mastery,
            Self::Pvp => &content.pvp_mastery,
        }
    }

    /// The collectables' multipliers of the track in `content`; the TRV track's for Battle
    /// Level, whose file pays no collectable's source (FACT, its sources are 23 to 27 alone).
    #[must_use]
    pub fn multipliers(
        self,
        content: &crate::WorldContent,
    ) -> &libretrv_content::tables::Multipliers {
        match self {
            Self::Trv | Self::Pvp => &content.multipliers,
            Self::Geode => &content.geode_multipliers,
        }
    }

    /// The source its stats go under.
    #[must_use]
    pub fn source(self) -> crate::stats::Source {
        match self {
            Self::Trv => crate::stats::Source::Mastery,
            Self::Geode => crate::stats::Source::GeodeMastery,
            Self::Pvp => crate::stats::Source::PvpMastery,
        }
    }

    /// The label of its stats.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Trv => crate::stats::MASTERY_LABEL,
            Self::Geode => crate::stats::GEODE_MASTERY_LABEL,
            Self::Pvp => crate::stats::PVP_MASTERY_LABEL,
        }
    }
}

/// A player's TRV mastery ([`MasteryTable`], the install's track):
/// its level, the experience into it and the experience gathered in all (0x1C4 fields 1, 3 and 5,
/// OBSERVED forms). Level 0 is a player without mastery: the client's constructor default, no
/// 0x1C4 values and no mastery power rank. A world entry raises it to 1 ([`Mastery::entered`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mastery {
    /// 0 to the track's highest level.
    pub level: u32,
    /// The experience into the level: below what it takes to the next, 0 at the highest.
    pub xp: u32,
    /// The experience gathered in all, at least what the level and `xp` hold (OBSERVED: the
    /// official field 5 was that in 8 of 14 own entities and above it in the rest, for a reason
    /// UNKNOWN).
    pub total: u64,
}

impl Mastery {
    /// The mastery `level` with `xp` into it and `total` in all as a store holds them, made sound
    /// against `table`: the level within the track, the experience below what it takes, the
    /// total at least what both hold.
    #[must_use]
    pub fn new(level: i64, xp: i64, total: i64, table: &MasteryTable) -> Self {
        let level = u32::try_from(level.clamp(0, i64::from(table.max_level()))).unwrap_or(0);
        let xp = u32::try_from(xp.max(0)).unwrap_or(u32::MAX);
        let xp = match table.needed(level) {
            Some(need) => xp.min(need.saturating_sub(1)),
            None => 0,
        };
        let held = table.total_to(level) + u64::from(xp);
        let total = u64::try_from(total.max(0)).unwrap_or(0).max(held);
        Self { level, xp, total }
    }

    /// This mastery as a world entry leaves it against `table`: level 0 becomes 1 (FACT
    /// `FUN_1406f7120`, the authority's entry, so every official player has mastery 1 at least),
    /// with what it gathered kept; any other level, and a track without a level 1, stay.
    #[must_use]
    pub fn entered(self, table: &MasteryTable) -> Self {
        if self.level > 0 || table.max_level() == 0 {
            return self;
        }
        let total = i64::try_from(self.total).unwrap_or(i64::MAX);
        Self::new(1, 0, total, table)
    }

    /// This mastery after an admin's `change` against `table` (ours): experience fills the levels
    /// in turn, none kept past the highest; a level set starts it with no experience into it. The
    /// experience that takes it there comes too, 0 when it goes down.
    #[must_use]
    pub fn changed(self, change: ProgressChange, table: &MasteryTable) -> (Self, u32) {
        let held = |mastery: Self| table.total_to(mastery.level) + u64::from(mastery.xp);
        match change {
            ProgressChange::Gain(amount) => {
                let mut after = self;
                let mut left = amount;
                while let Some(need) = table.needed(after.level) {
                    let need = need.saturating_sub(after.xp);
                    if left < need {
                        after.xp += left;
                        left = 0;
                        break;
                    }
                    left -= need;
                    after.level += 1;
                    after.xp = 0;
                }
                let gained = amount - left;
                after.total = self.total.saturating_add(u64::from(gained));
                (after, gained)
            }
            ProgressChange::SetLevel(level) => {
                let level = level.min(table.max_level());
                let reached = table.total_to(level);
                let gained = reached.saturating_sub(held(self));
                // Up, the total grows by what it took; down, it is the level's.
                let total = if gained > 0 {
                    self.total.saturating_add(gained)
                } else {
                    reached
                };
                let after = Self {
                    level,
                    xp: 0,
                    total,
                };
                (after, u32::try_from(gained).unwrap_or(u32::MAX))
            }
        }
    }
}

/// Whether an experience coin may be used on a class at `level`: its f4 0 or less, or the class
/// below f4 and the top level at it or above (FACT, the coin's use test `FUN_1406765c0`).
#[must_use]
pub fn coin_usable(coin: ExperienceCoin, level: u32) -> bool {
    coin.below_level <= 0
        || (i64::from(level) < coin.below_level && i64::from(MAX_LEVEL) >= coin.below_level)
}

/// What `coin` used makes of `progress`, usable there ([`coin_usable`]): its f0 experience gained,
/// or for a coin of none with an f4 level (a Class Boost) that level with no experience into it.
/// Also the levels gained and the experience that took it there.
#[must_use]
pub fn coin_progress(coin: ExperienceCoin, progress: Progress) -> (Progress, u32, u32) {
    if coin.experience <= 0 && coin.below_level > 0 {
        let level = u32::try_from(coin.below_level).unwrap_or(MAX_LEVEL);
        let (after, gained) = progress.changed(ProgressChange::SetLevel(level));
        return (after, after.level.saturating_sub(progress.level), gained);
    }
    let amount = u32::try_from(coin.experience.max(0)).unwrap_or(u32::MAX);
    let (after, levels) = progress.gain(amount);
    (after, levels, amount)
}

/// An experience coin used ([`Registry::use_experience_coin`]).
#[derive(Debug)]
pub struct CoinUsed {
    /// The registry index of the container that held it.
    pub container: u32,
    /// The slots it changed and the experience it gave, as a kill's
    /// ([`WorldEvent::ExperienceGained`]), with a level up's new stats.
    pub events: Vec<Outgoing>,
}

impl Registry {
    /// The experience coin (0x2E0) `item` that `session`'s player holds where a use may take it;
    /// `None` for another item.
    #[must_use]
    pub fn experience_coin_of(&self, session: SessionId, item: i64) -> Option<ExperienceCoin> {
        self.kept_item_def(session, item)?.experience_coin
    }

    /// `session`'s player uses its experience coin `item`: one taken, and its f0 experience given
    /// to the active class as a kill's is, not boosted nor slowed (FACT text: "When consumed,
    /// immediately grants 10,000 Experience Points to your currently active class"; the Minor
    /// Experience Coin's 10,000 takes a class from level 1 to 10, as its text says). A coin of no
    /// experience with an f4 level, a Class Boost (`item/consumable/xp_level_5_set`, `_25_set`:
    /// f0 0, f4 5 or 25, FACT), sets the class to that level instead ("Sets your current class to
    /// level 25", FACT text), told as the experience that took it there (ours).
    ///
    /// # Errors
    ///
    /// [`InventoryRefusal::NoItem`] for an item that is no coin it holds, one its active class's
    /// level may not use ([`coin_usable`]), or any coin on a trial class (`$NoTrialClassError`),
    /// all of which the client tests before it sends (FACT `FUN_14024ae80`);
    /// [`InventoryError::NotInWorld`].
    pub fn use_experience_coin(
        &mut self,
        session: SessionId,
        item: i64,
    ) -> Result<CoinUsed, InventoryError> {
        let coin = (self.experience_coin_of(session, item)).ok_or(InventoryRefusal::NoItem)?;
        let player = self.player(session).ok_or(InventoryError::NotInWorld)?;
        let level = player
            .progress
            .get(&player.class)
            .copied()
            .unwrap_or_default();
        if !coin_usable(coin, level.level) || player.trial {
            return Err(InventoryRefusal::NoItem.into());
        }
        let used = EntityId(u64::try_from(item).unwrap_or_default());
        let (bag, at, _) = (player.inventory.usable(used)).ok_or(InventoryRefusal::NoItem)?;
        let mut tried = player.inventory.clone();
        let update = tried.take(bag, at, 1)?;
        let (entity, account) = (player.entity, player.account);
        let instance = (self.located_mut(session)).map_err(|_| InventoryError::NotInWorld)?;
        let others = instance.sessions().filter(|&to| to != session).collect();
        let player = instance
            .player_mut(session)
            .ok_or(InventoryError::NotInWorld)?;
        player.inventory = tried;
        let class = player.class;
        let (progress, levels, amount) = coin_progress(coin, level);
        player.progress.insert(class, progress);
        let gained = WorldEvent::ExperienceGained {
            player: entity,
            class,
            amount,
            progress,
            levels,
            kills: 0,
        };
        let mut events = inventory_events(session, entity, update.clone(), others);
        events.extend(instance.to_all(&gained));
        let quick = self.quick_slots_of(session, &update);
        self.note_inventory(account, &update, quick);
        let restat = self.restat_level_ups(&events);
        events.extend(restat);
        Ok(CoinUsed {
            container: bag.index(),
            events,
        })
    }
}

/// An admin's change of a class's progress ([`Progress::changed`]; ours).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressChange {
    /// This much more experience, levels gained as a kill's are, Paragon levels at [`MAX_LEVEL`].
    Gain(u32),
    /// This level (1 to [`MAX_LEVEL`], clamped), with no experience into it: up or down.
    SetLevel(u32),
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
    fn experience_fills_levels_in_turn_then_paragon_levels_at_the_cap() {
        let start = Progress::START;
        assert_eq!(start.gain(6), (Progress::at(1, 6), 0));
        // 20 takes level 1 to 2, 40 more to 3; 5 is left.
        assert_eq!(start.gain(65), (Progress::at(3, 5), 2));
        assert_eq!(start.gain(20), (Progress::at(2, 0), 1));
        // At the cap the experience fills Paragon levels of PARAGON_XP each.
        let top = Progress::new(30, 0);
        assert_eq!(top.gain(1_000_000), (Progress::at(30, 1_000_000), 0));
        let (after, levels) = Progress::at(30, 2_000_000).gain(2 * PARAGON_XP);
        assert_eq!((after.paragon, after.xp, levels), (2, 2_000_000, 0));
        let (after, _) = Progress::at(30, 2_000_000).gain(PARAGON_XP);
        assert_eq!((after.paragon, after.xp), (1, 2_000_000));
        let near = Progress::new(29, 2_906_999);
        assert_eq!(near.gain(10), (Progress::at(30, 9), 1));
        // Below the cap a class has none.
        assert_eq!(Progress::stored(29, 0, 4).paragon, 0);
        assert_eq!(
            Progress::stored(30, PARAGON_XP.into(), 4),
            Progress {
                paragon: 4,
                ..Progress::at(30, PARAGON_XP - 1)
            }
        );
    }

    #[test]
    fn an_admins_change_gives_the_experience_it_takes() {
        let start = Progress::START;
        assert_eq!(Progress::new(30, 0).total(), 12_119_650);
        assert_eq!(Progress::new(6, 101).total(), 1_031);
        assert_eq!(
            start.changed(ProgressChange::Gain(65)),
            (Progress::at(3, 5), 65)
        );
        // Past the cap the rest goes on into the Paragon level.
        let near = Progress::new(29, 2_906_990);
        assert_eq!(
            near.changed(ProgressChange::Gain(1_000)),
            (Progress::at(30, 990), 1_000)
        );
        // A level set keeps the Paragon levels at the cap.
        let paragon = Progress::stored(30, 5, 3);
        assert_eq!(paragon.changed(ProgressChange::SetLevel(30)).0.paragon, 3);
        assert_eq!(paragon.total(), 12_119_650 + 3 * u64::from(PARAGON_XP) + 5);
        assert_eq!(
            Progress::new(6, 1).changed(ProgressChange::SetLevel(7)),
            (Progress::at(7, 0), 1_154)
        );
        // Down: no experience, the level's start.
        assert_eq!(
            Progress::new(10, 7).changed(ProgressChange::SetLevel(2)),
            (Progress::at(2, 0), 0)
        );
        assert_eq!(
            start.changed(ProgressChange::SetLevel(99)),
            (Progress::new(30, 0), 12_119_650)
        );
    }

    #[test]
    fn mastery_fills_the_tracks_levels_and_stops_at_its_top() {
        // Levels 0 to 4 taking 0, 0, 25, 25 and 50 (level 1 at no experience).
        let table = MasteryTable {
            deltas: vec![0, 0, 25, 25, 50],
            level_rewards: vec![Vec::new(); 5],
            ..MasteryTable::default()
        };
        let none = Mastery::default();
        let (one, gained) = none.changed(ProgressChange::Gain(10), &table);
        assert_eq!(
            (one, gained),
            (
                Mastery {
                    level: 1,
                    xp: 10,
                    total: 10
                },
                10
            )
        );
        let (up, gained) = one.changed(ProgressChange::Gain(40), &table);
        assert_eq!(
            (up, gained),
            (
                Mastery {
                    level: 3,
                    xp: 0,
                    total: 50
                },
                40
            )
        );
        // Past the top only what it took is counted.
        let (top, gained) = up.changed(ProgressChange::Gain(1_000), &table);
        assert_eq!(
            (top, gained),
            (
                Mastery {
                    level: 4,
                    xp: 0,
                    total: 100
                },
                50
            )
        );
        assert_eq!(top.changed(ProgressChange::Gain(5), &table).1, 0);
        // A level set: up by what it takes, down to the level's own total.
        assert_eq!(
            one.changed(ProgressChange::SetLevel(3), &table),
            (
                Mastery {
                    level: 3,
                    xp: 0,
                    total: 50
                },
                40
            )
        );
        assert_eq!(
            top.changed(ProgressChange::SetLevel(2), &table),
            (
                Mastery {
                    level: 2,
                    xp: 0,
                    total: 25
                },
                0
            )
        );
        assert_eq!(
            none.changed(ProgressChange::SetLevel(99), &table).0.level,
            4
        );
        // Stored values are made sound.
        assert_eq!(
            Mastery::new(9, 99, 0, &table),
            Mastery {
                level: 4,
                xp: 0,
                total: 100
            }
        );
        assert_eq!(
            Mastery::new(2, 30, 7, &table),
            Mastery {
                level: 2,
                xp: 24,
                total: 49
            }
        );
        assert_eq!(Mastery::new(-1, -1, -1, &table), Mastery::default());
    }

    #[test]
    fn an_experience_coins_level_gate_follows_the_exe() {
        // The Minor Experience Coin: 10,000, any level (FACT, its 0x2E0 s1 f0 and f4).
        let coin = ExperienceCoin {
            experience: 10_000,
            below_level: 0,
        };
        assert!(coin_usable(coin, 1) && coin_usable(coin, MAX_LEVEL));
        let (after, levels) = Progress::START.gain(10_000);
        // Levels 1 to 10 take 9,685; 315 is left into level 10.
        assert_eq!((after, levels), (Progress::at(10, 315), 9));
        // A coin for classes below level 10 only.
        let capped = ExperienceCoin {
            below_level: 10,
            ..coin
        };
        assert!(coin_usable(capped, 9) && !coin_usable(capped, 10));
    }

    #[test]
    fn stored_values_are_made_sound() {
        assert_eq!(Progress::new(0, -5), Progress::START);
        assert_eq!(Progress::new(99, 7), Progress::at(30, 7));
        assert_eq!(Progress::new(1, 500), Progress::at(1, 19));
        assert_eq!(Progress::new(6, 101), Progress::at(6, 101));
    }
}

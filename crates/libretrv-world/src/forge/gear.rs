//! What the gear forges do to a piece: which types it allows (FACT, 0x100's rule, `FUN_14078a5e0`)
//! and what each changes. Its amounts then follow by the client's own formula
//! ([`GearData::restat`]), which the window's preview uses too.

use libretrv_content::tables::{ItemDef, StatRoll, item_rarity, slot_type, upgrade_type};

use crate::WorldContent;
use crate::data::Gear;
use crate::gear::{
    Dice, GearKind, LEVEL_MAX, SECONDARIES_MAX, StatKind, draw, level_offset, required_level,
    secondary_groups, top_of,
};
use crate::inventory::{GearData, ItemData};

/// The most boosts a roll takes (FACT, `FUN_14078a5e0` case 5).
const BOOSTS_MAX: i64 = 2;

/// A Tome needs the piece's 0x100 field 1 above this (FACT, `FUN_14078a5e0` case 2).
const LEVEL_OFFSET_MIN: i64 = -10;

/// A request's upgrade type, whether the player owns an aura, and the Chaos Forge's event
/// (`crate::forge::UpgradeRequest`).
pub(super) type Asked<'a> = (i64, &'a dyn Fn(&str) -> bool, Option<i64>);

/// Whether `piece` of `def` allows `upgrade`: AddStat while a stat of its next place is free
/// ([`addable`]; FACT fewer than 3 secondaries, case 0), AddQuality below 5 stars (case 1),
/// ReduceMinimumLevel while its 0x100 field 1 is above −10 and the level it asks for above 1 (case
/// 2), IncreaseRarity at 5 stars of the one rarity the upgrade table steps from (case 3),
/// PickNewStats with a roll after the Chaos Forge's kept ones ([`rerolled_from`], with the Chaos
/// Forge's event `chaos` when live; FACT more than 2 rolls, case 4) on a kind of gear the rules know, AddStatBonus while a roll has fewer than 2
/// boosts (case 5), PickNewParticles on a weapon above Shadow5 or a hat above Radiant1 (case 6)
/// with an aura to go to ([`super::AuraBook::next`]); false for the types trvd does not forge.
pub(super) fn allows(
    piece: &GearData,
    def: &ItemDef,
    (upgrade, owns_aura, chaos): Asked<'_>,
    content: &WorldContent,
) -> bool {
    match upgrade {
        upgrade_type::ADD_STAT => !addable(piece, def).is_empty(),
        upgrade_type::ADD_QUALITY => piece.level < LEVEL_MAX,
        upgrade_type::REDUCE_MINIMUM_LEVEL => {
            let needs = required_level(def, &ItemData::Gear(piece.clone()));
            level_offset(def, piece.level_requirement) > LEVEL_OFFSET_MIN && needs > 1
        }
        upgrade_type::INCREASE_RARITY => {
            piece.rarity == content.upgrades.rarity_from && piece.level == LEVEL_MAX
        }
        upgrade_type::PICK_NEW_STATS => {
            GearKind::of(def.item_type).is_some() && piece.rolls.len() > rerolled_from(piece, chaos)
        }
        upgrade_type::ADD_STAT_BONUS => piece.rolls.iter().any(|roll| roll.boosts < BOOSTS_MAX),
        upgrade_type::PICK_NEW_PARTICLES => {
            let above = match def.equip.as_ref().map(|equip| equip.slot_type) {
                Some(slot_type::WEAPON) => item_rarity::SHADOW5,
                Some(slot_type::HAT) => item_rarity::RADIANT1,
                _ => return false,
            };
            piece.rarity > above && content.auras.next(def, piece, owns_aura).is_some()
        }
        _ => false,
    }
}

/// `upgrade`, which `piece` of `def` allows ([`allows`]), done to it: AddStat appends a stat of
/// [`addable`] drawn from `dice`, its value drawn as a new roll's, with no boost; AddQuality adds a
/// star; ReduceMinimumLevel gives the piece its 0x100 field 1, one below its own or else its
/// prefab's (INFERRED from the rule; WIKI −1 a Tome); IncreaseRarity raises the rarity and starts
/// the stars again, each roll's 0-star value its old 5-star value (OBSERVED, 44 of 44 groups), its
/// new 5-star value as a new roll's ([`top_of`]), so its amount and the power rank stay;
/// PickNewStats draws its last stats anew from `dice` ([`pick_new_stats`]); AddStatBonus boosts one
/// roll of fewer than 2 boosts drawn from `dice` (WIKI a random stat); PickNewParticles puts on the
/// next aura its player owns (`owns_aura`, [`super::AuraBook::next`]).
pub(super) fn apply(
    piece: &mut GearData,
    def: &ItemDef,
    (upgrade, owns_aura, chaos): Asked<'_>,
    dice: &mut Dice,
    content: &WorldContent,
) {
    let tuning = &content.data.tuning().gear;
    match upgrade {
        upgrade_type::ADD_STAT => {
            if let Some(&stat) = dice.pick(&addable(piece, def)) {
                let value = draw(stat, def.item_type, piece.rarity, dice, tuning);
                piece.rolls.push(StatRoll {
                    stat: stat.stat,
                    op: stat.op,
                    boosts: 0,
                    value,
                    top: top_of(value, stat, def.item_type, piece.rarity, tuning),
                });
                piece.secondaries =
                    i64::try_from(piece.rolls.len() - piece.leading()).unwrap_or_default();
            }
        }
        upgrade_type::ADD_QUALITY => piece.level += 1,
        upgrade_type::REDUCE_MINIMUM_LEVEL => {
            piece.level_requirement = Some(level_offset(def, piece.level_requirement) - 1);
        }
        upgrade_type::INCREASE_RARITY => {
            piece.rarity += 1;
            piece.level = 0;
            for roll in &mut piece.rolls {
                roll.value = roll.top;
                roll.top = top_of(
                    roll.value,
                    kind_of(roll),
                    def.item_type,
                    piece.rarity,
                    tuning,
                );
            }
        }
        upgrade_type::PICK_NEW_STATS => {
            pick_new_stats(piece, (def.item_type, chaos), dice, tuning);
        }
        upgrade_type::ADD_STAT_BONUS => {
            let open: Vec<usize> = (0..piece.rolls.len())
                .filter(|&at| piece.rolls[at].boosts < BOOSTS_MAX)
                .collect();
            if let Some(&at) = dice.pick(&open) {
                piece.rolls[at].boosts += 1;
            }
        }
        upgrade_type::PICK_NEW_PARTICLES => {
            if let Some(aura) = content.auras.next(def, piece, owns_aura) {
                (piece.aura, piece.effects) = (Some(aura.collectable), Some(aura.particles));
            }
        }
        _ => {}
    }
    piece.restat();
}

/// What a roll names.
fn kind_of(roll: &StatRoll) -> StatKind {
    StatKind {
        stat: roll.stat,
        op: roll.op,
    }
}

/// The stats AddStat may give `piece` of `def`: while it has fewer than 3 secondaries, which 0x100
/// field 3 counts, those of its next place's group in the alternation new pieces roll by
/// ([`secondary_groups`], OBSERVED) that it does not hold; none for a kind of gear the rules do not
/// know.
fn addable(piece: &GearData, def: &ItemDef) -> Vec<StatKind> {
    let place = piece.rolls.len() - piece.leading();
    let Some(kind) = GearKind::of(def.item_type).filter(|_| place < SECONDARIES_MAX) else {
        return Vec::new();
    };
    let held: Vec<StatKind> = piece.rolls.iter().map(kind_of).collect();
    secondary_groups(kind, piece.rarity)[place % 2]
        .iter()
        .copied()
        .filter(|stat| !held.contains(stat))
        .collect()
}

/// The first roll the Chaos Forge changes: the one after its window's kept rows, which are as many
/// as the leading rolls and one more (FACT, `setNumChaosSlots (n + 1)`, `FUN_14078a830`, and
/// Forge.swf's `setChaosForgeRightStatRows`), so a piece without light keeps its first two stats;
/// while its event's field 0 `x` is live, n − x + 3 (FACT, `FUN_140337d40` with the latest live
/// `itemupgradepicknewstats` event, `FUN_140333320`), never fewer than the leading rolls (ours:
/// their stats are no secondary group's).
fn rerolled_from(piece: &GearData, chaos: Option<i64>) -> usize {
    let leading = piece.leading();
    match chaos {
        None => leading + 1,
        Some(x) => {
            let kept = i64::try_from(leading).map_or(i64::MAX, |n| n.saturating_add(3) - x);
            usize::try_from(kept).unwrap_or(0).max(leading)
        }
    }
}

/// PickNewStats on `piece` of `item_type`: each roll from [`rerolled_from`] takes a stat of its
/// place's group in the alternation new pieces roll by ([`secondary_groups`], OBSERVED) that no
/// earlier roll holds, maybe its own again (ours, the largest pool), and a value drawn as a new
/// roll's. Its boosts carry over (WIKI Chaos Forge) and the piece's stars stay, so the stat's
/// amount is at them at once. Nothing for a kind of gear the rules do not know.
fn pick_new_stats(
    piece: &mut GearData,
    (item_type, chaos): (i64, Option<i64>),
    dice: &mut Dice,
    tuning: &Gear,
) {
    let Some(kind) = GearKind::of(item_type) else {
        return;
    };
    let (rarity, leading) = (piece.rarity, piece.leading());
    let groups = secondary_groups(kind, rarity);
    for at in rerolled_from(piece, chaos)..piece.rolls.len() {
        let held: Vec<StatKind> = piece.rolls[..at].iter().map(kind_of).collect();
        let free: Vec<StatKind> = groups[(at - leading) % 2]
            .iter()
            .copied()
            .filter(|stat| !held.contains(stat))
            .collect();
        let Some(&stat) = dice.pick(&free) else {
            continue;
        };
        let roll = &mut piece.rolls[at];
        (roll.stat, roll.op) = (stat.stat, stat.op);
        roll.value = draw(stat, item_type, rarity, dice, tuning);
        roll.top = top_of(roll.value, stat, item_type, rarity, tuning);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Chaos Forge's event moves its kept rows down by one: a piece without light keeps its
    /// primary and its first secondary, during the event its primary alone, never fewer.
    #[test]
    fn the_chaos_forge_event_changes_the_second_stat_too() {
        let roll = StatRoll {
            stat: 0,
            op: 1,
            boosts: 0,
            value: 0.0,
            top: 0.0,
        };
        let piece = GearData {
            rolls: vec![roll; 4],
            ..GearData::default()
        };
        assert_eq!(rerolled_from(&piece, None), 2);
        assert_eq!(rerolled_from(&piece, Some(3)), 1);
        assert_eq!(
            rerolled_from(&piece, Some(9)),
            1,
            "never into the leading rolls"
        );
    }
}

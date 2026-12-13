//! A mob's modifier sheet: the entries of its stats component's 0x0E field 1 with their keys, as
//! its players' clients hold them (the note: docs/research/abilities-icemage.md section 3.6).
//!
//! The sheet holds slows and mods under one count, the map's size: the walking slow
//! ([`WALK_SLOW_KEY`]), a shot's slow ([`CAST_SLOW_KEY`]), a key's slow (from `FIRST_EFFECT_KEY`
//! up, f3 `KEY_SLOW_LABEL`, at each `movespeed_N` but 100; OBSERVED 103-463 capture,
//! every Titan's uses), a following minion's speed (f1 2 Set, f2 10 × its owner's speed, f3
//! `MATCH_LABEL`; OBSERVED, the phoenix's), and the mods of its effects and timed uses under fresh
//! keys from `FIRST_EFFECT_KEY`. The slows are written as trvd's `protocol::mob_pace`, `mob_cast`
//! and `mob_state` write them (OBSERVED forms, docs/research/s8-mob-motion.md section 3.3 and
//! s8-mob-attacks.md section 8.2) and followed from the events that tell them (`MobSheet::follow`);
//! an effect's mods change it through `MobSheet::set_effect` ([`SheetChange`]; OBSERVED form: the
//! ice mage's `icemagebasic` and `stuneffect` in the mobs' 0x0E, note section 3.6). Each event
//! carries the map's size after it, which an encoder takes from the event, never from the sheet.
//!
//! A mob's speed is stat 8 × 0.1 times the MovementSpeed multipliers of its sheet (INFERRED: the
//! client moves a creature at the speed its stats and modifiers give it,
//! docs/research/s8-mob-attacks.md section 8.2). Its mind already moves at its kind's speed times
//! its own slows (its walking speed is 6.8 × 0.3), so it takes the effects' part alone,
//! [`MobSheet::movement_factor`], the client's recompute of stat 8 (FACT `FUN_1408f35b0`) over the
//! effects' entries, exact for the first stage's mods (ours for a second stage's). Its hits and
//! most health read the sheet's [`MobSheet::value`].

use std::collections::BTreeMap;

use libretrv_content::tables::Modifier;

use crate::data::Ai;
use crate::events::{EntityId, WorldEvent};
use crate::stats::{STAT_COUNT, Source, StatSheet};

/// The walking slow's key in the map: 0, the activation's (OBSERVED); a shooter's pace takes it
/// too (ours: the official server put a shooter's ×0.4 under a new key at its first shot, and a
/// key names the entry, s8-mob-attacks section 8.2).
pub const WALK_SLOW_KEY: u64 = 0;

/// A shot's slow's key: 1, the one the official server gave a firefly's first shot (OBSERVED);
/// later shots take it again (ours: the official server's took fresh keys).
pub const CAST_SLOW_KEY: u64 = 1;

/// A heal's key: 1, the walking slow's next (OBSERVED: aw and na, 115 of 176 heals at keys 0 and
/// 1, the others one key on as their sheets held more); a shot's slow, which shares it, is off
/// by then, as the give-up took it off.
pub const HEAL_KEY: u64 = 1;

/// A heal's label (OBSERVED, docs/research/s8-mob-motion.md section 6.3).
pub(crate) const HEAL_LABEL: &str = "HealingState";

/// The first key an effect's mod takes; each takes a fresh one above it (ours: the keys name the
/// entries, and the slows hold theirs).
pub(crate) const FIRST_EFFECT_KEY: u64 = 2;

/// The walking slow's label (OBSERVED).
pub(crate) const WALK_SLOW_LABEL: &str = "npcmovement";

/// A key's slow's label: 9 characters, masked in the 103-463 capture (OBSERVED); INFERRED
/// `movespeed`, which an attack's slow carried in the s8 capture (s8-mob-attacks section 2.2).
pub(crate) const KEY_SLOW_LABEL: &str = "movespeed";

/// A following minion's speed's label (OBSERVED, an ally's and the phoenix's).
pub const MATCH_LABEL: &str = "MatchOwnerSpeed";

/// The walking slow's f5 (OBSERVED: 51 in every one; meaning UNKNOWN).
pub(crate) const WALK_SLOW_FLAGS: i64 = 51;

/// The source of an entry that has none, f4 −1 (OBSERVED: the `npcmovement` slow's).
pub(crate) const NO_SOURCE: i64 = -1;

/// The stat the slows act on: 8, `MovementSpeed` (OBSERVED in every slow; FACT, the stat names of
/// `FUN_140873600`).
pub(crate) const MOVEMENT_SPEED: usize = 8;

/// One entry of a mob's sheet: the modifier and its source entity, f4.
#[derive(Debug, Clone, PartialEq)]
pub struct MobModifier {
    /// The modifier, f0 to f3 and f5 to f8.
    pub modifier: Modifier,
    /// Its source, f4, an id's eight bytes as the schema's int64: the effect, the holder, the
    /// mob's ability, or `NO_SOURCE`.
    pub source: i64,
}

/// The context flag (ModData f5) of a MaxHealth modifier whose coming or going rescales its
/// holder's health, keeping its share of its most (FACT: 35 such modifiers in the install, the
/// world bosses' and hydras' health buffs among them; INFERRED the share kept, as the exe's energy,
/// `FUN_1408c25c0`); any other leaves its health within its most.
pub const RESCALES_HEALTH: i64 = 4;

/// Whether `modifier` rescales its holder's health ([`RESCALES_HEALTH`]).
#[must_use]
pub fn rescales(modifier: &Modifier) -> bool {
    modifier.stat == crate::stats::MAX_HEALTH as i64 && modifier.flags & RESCALES_HEALTH != 0
}

/// What a change of a mob's sheet did, for its 0x0E delta.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SheetChange {
    /// The entries added, in key order.
    pub added: Vec<(u64, MobModifier)>,
    /// The keys removed, in key order.
    pub removed: Vec<u64>,
    /// How many entries the sheet holds after the change, the map's count.
    pub size: usize,
}

impl SheetChange {
    /// Whether nothing changed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty()
    }
}

/// A mob's modifier sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct MobSheet {
    entries: BTreeMap<u64, MobModifier>,
    /// The keys each effect's mods hold.
    effects: BTreeMap<EntityId, Vec<u64>>,
    /// The key its key's slow holds.
    key_slow: Option<u64>,
    /// The key a following minion's `MatchOwnerSpeed` holds.
    matched: Option<u64>,
    next_key: u64,
    /// The mob's walking slow and its stat 8 without modifiers ([`Ai`]).
    walk_slow: f32,
    speed: f32,
}

/// A slow of `factor` on stat 8: op 4, Multiply, as every slow is written (OBSERVED).
pub(crate) fn slow(factor: f32, label: &str, flags: i64) -> Modifier {
    Modifier {
        stat: MOVEMENT_SPEED as i64,
        op: crate::stats::op::MULTIPLY,
        amount: factor,
        label: label.to_owned(),
        flags,
        depth_factor: 0.0,
        depth_mode: 0,
        added: 0.0,
    }
}

impl MobSheet {
    /// A newborn mob's sheet: its activation's walking slow, ×`ai.walk_slow` (OBSERVED: the
    /// activation trvd sends holds it).
    #[must_use]
    pub fn new(ai: &Ai) -> Self {
        let mut sheet = Self {
            entries: BTreeMap::new(),
            effects: BTreeMap::new(),
            key_slow: None,
            matched: None,
            next_key: FIRST_EFFECT_KEY,
            walk_slow: ai.walk_slow,
            speed: ai.speed,
        };
        sheet.walk(Some(ai.walk_slow));
        sheet
    }

    /// A newborn mob's sheet whose brain never walks, a `turret`'s or an `immobile`'s
    /// ([`crate::mobs::Stance`]): no walking slow, as its activation holds none (OBSERVED delves
    /// capture: 118 of 118 turrets' and 10 of 10 NPCs' activations without 0x0E).
    #[must_use]
    pub fn standing(ai: &Ai) -> Self {
        let mut sheet = Self::new(ai);
        sheet.walk(None);
        sheet
    }

    /// A newborn minion's sheet, its 0x0E as its birth tells it: the entries `born` of its spawn's
    /// f14 (`walker::mods_told`), which its birth stats hold already, so no stat reads them
    /// (no double count), and its stat 8 `speed`. A walker's slows are its mind's (`walker`).
    pub(crate) fn minion(speed: f32, born: &[(u64, MobModifier)]) -> Self {
        let next_key = born.last().map_or(FIRST_EFFECT_KEY, |(key, _)| key + 1);
        Self {
            entries: born.iter().cloned().collect(),
            effects: BTreeMap::new(),
            key_slow: None,
            matched: None,
            next_key,
            walk_slow: 1.0,
            speed,
        }
    }

    /// The entries, by key.
    #[must_use]
    pub fn entries(&self) -> &BTreeMap<u64, MobModifier> {
        &self.entries
    }

    /// How many entries it holds, the map's count.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether it holds none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The keys the effect `effect`'s mods hold, in key order; empty for an effect with none here.
    #[must_use]
    pub fn effect_keys(&self, effect: EntityId) -> &[u64] {
        self.effects.get(&effect).map_or(&[], Vec::as_slice)
    }

    /// How many entries it would hold with the effects' mods and the key's slow it holds and the
    /// slows `walking` and `casting` on: the count a player who comes later is told with the
    /// slows, one by one ([`crate::Registry::show_mobs`]).
    #[must_use]
    pub fn size_with(&self, walking: bool, casting: bool) -> usize {
        self.effects.values().map(Vec::len).sum::<usize>()
            + usize::from(self.key_slow.is_some())
            + usize::from(walking)
            + usize::from(casting)
    }

    /// The key's slow of the mob `mob` at `factor` under a fresh key, the one before removed, or
    /// off: what changed, with the map's size after it; `None` for nothing.
    pub(crate) fn key_slow(&mut self, factor: Option<f32>, mob: EntityId) -> Option<SheetChange> {
        let entry = factor.map(|factor| MobModifier {
            modifier: slow(factor, KEY_SLOW_LABEL, Modifier::DEFAULT_FLAGS),
            // The id's eight bytes as they are.
            source: mob.0 as i64,
        });
        let held = self.key_slow.take();
        let (key, change) = self.rekey(held, entry);
        self.key_slow = key;
        change
    }

    /// The following minion `minion`'s `MatchOwnerSpeed`, its owner's `speed` in blocks a second
    /// set on its stat 8, ×10 as an ally's (OBSERVED), under a fresh key, the one before removed,
    /// or off: what changed; `None` for nothing. Its mind paces itself by its owner, so the
    /// speed's factor leaves it out.
    pub(crate) fn match_speed(
        &mut self,
        speed: Option<f32>,
        minion: EntityId,
    ) -> Option<SheetChange> {
        let entry = speed.map(|speed| MobModifier {
            modifier: Modifier {
                op: crate::stats::op::SET,
                amount: speed * 10.0,
                ..slow(0.0, MATCH_LABEL, WALK_SLOW_FLAGS)
            },
            // The id's eight bytes as they are.
            source: minion.0 as i64,
        });
        let held = self.matched.take();
        let (key, change) = self.rekey(held, entry);
        self.matched = key;
        change
    }

    /// The owner's speed its `MatchOwnerSpeed` sets, in blocks a second, while it holds one.
    pub(crate) fn matched(&self) -> Option<f32> {
        let entry = self.entries.get(&self.matched?)?;
        Some(entry.modifier.amount / 10.0)
    }

    /// `entry` under a fresh key in place of the one `held` keys: the new key and what changed.
    fn rekey(
        &mut self,
        held: Option<u64>,
        entry: Option<MobModifier>,
    ) -> (Option<u64>, Option<SheetChange>) {
        let removed: Vec<u64> = held.into_iter().collect();
        for key in &removed {
            self.entries.remove(key);
        }
        let added = entry.map(|entry| {
            let key = self.next_key;
            self.next_key += 1;
            self.entries.insert(key, entry.clone());
            (key, entry)
        });
        let key = added.as_ref().map(|(key, _)| *key);
        let change = SheetChange {
            added: added.into_iter().collect(),
            removed,
            size: self.entries.len(),
        };
        (key, (!change.is_empty()).then_some(change))
    }

    /// The walking slow at `factor`, or off.
    fn walk(&mut self, factor: Option<f32>) {
        match factor {
            Some(factor) => {
                self.entries.insert(
                    WALK_SLOW_KEY,
                    MobModifier {
                        modifier: slow(factor, WALK_SLOW_LABEL, WALK_SLOW_FLAGS),
                        source: NO_SOURCE,
                    },
                );
            }
            None => {
                self.entries.remove(&WALK_SLOW_KEY);
            }
        }
    }

    /// A shot's slow at `factor` from the mob's ability `ability`, or off.
    fn cast(&mut self, factor: Option<f32>, ability: EntityId) {
        match factor {
            Some(factor) => {
                self.entries.insert(
                    CAST_SLOW_KEY,
                    MobModifier {
                        modifier: slow(factor, "", Modifier::DEFAULT_FLAGS),
                        // The id's eight bytes as they are.
                        source: ability.0 as i64,
                    },
                );
            }
            None => {
                self.entries.remove(&CAST_SLOW_KEY);
            }
        }
    }

    /// Follows `event`, one the players are told about this mob, for the slows it changes:
    /// a chase's state, a provoking hit and the activation of one born fighting take the
    /// walking slow off, a give-up's puts it on at its walking slow, a pace and a shooter's shot
    /// set theirs, and these two take the sheet's size after them into their `size`. Any other
    /// event changes nothing, and nothing is told: the event itself carries the change to the
    /// players.
    pub(crate) fn follow(&mut self, event: &mut WorldEvent) {
        match event {
            WorldEvent::MobState { state, .. } => match state {
                crate::mobs::MobState::Chase { .. } => self.walk(None),
                crate::mobs::MobState::GiveUp => self.walk(Some(self.walk_slow)),
                crate::mobs::MobState::Escape { pace } | crate::mobs::MobState::Calm { pace } => {
                    self.walk(Some(*pace));
                }
                crate::mobs::MobState::Idle
                | crate::mobs::MobState::Follow
                | crate::mobs::MobState::Dead => {}
            },
            WorldEvent::MobHit { provoked: true, .. }
            | WorldEvent::MobActivated { fighting: true, .. } => self.walk(None),
            WorldEvent::MobPace { slow, size, .. } => {
                self.walk(*slow);
                *size = self.len();
            }
            WorldEvent::MobCast {
                ability,
                slow,
                size,
                ..
            } => {
                self.cast(*slow, *ability);
                *size = self.len();
            }
            WorldEvent::MobHealing { mob, regen, size } => {
                match regen {
                    Some(regen) => {
                        self.walk(Some(0.0));
                        let heal = Modifier {
                            stat: crate::stats::HEALTH_REGEN as i64,
                            op: crate::stats::op::ADD,
                            ..slow(*regen, HEAL_LABEL, WALK_SLOW_FLAGS)
                        };
                        // The mob's id's eight bytes as they are (OBSERVED: f4 the mob's own).
                        let source = mob.0 as i64;
                        let entry = MobModifier {
                            modifier: heal,
                            source,
                        };
                        self.entries.insert(HEAL_KEY, entry);
                    }
                    None => {
                        self.entries.remove(&HEAL_KEY);
                    }
                }
                *size = self.len();
            }
            WorldEvent::MobHealed { size, .. } => {
                self.walk(Some(self.walk_slow));
                self.entries.remove(&HEAL_KEY);
                *size = self.len();
            }
            _ => {}
        }
    }

    /// Replaces the effect `effect`'s mods, or a timed use's by its ability's id, with `mods`, each
    /// under a fresh key (none removes them): what changed, with the map's size after it.
    /// Whether the effect `effect`'s entries hold a MaxHealth modifier that rescales the mob's
    /// health ([`RESCALES_HEALTH`]).
    #[must_use]
    pub(crate) fn rescales(&self, effect: EntityId) -> bool {
        let keys = self.effects.get(&effect).into_iter().flatten();
        let mut entries = keys.filter_map(|key| self.entries.get(key));
        entries.any(|entry| rescales(&entry.modifier))
    }

    pub(crate) fn set_effect(&mut self, effect: EntityId, mods: Vec<MobModifier>) -> SheetChange {
        let removed = self.effects.remove(&effect).unwrap_or_default();
        for key in &removed {
            self.entries.remove(key);
        }
        let mut added = Vec::with_capacity(mods.len());
        for entry in mods {
            let key = self.next_key;
            self.next_key += 1;
            self.entries.insert(key, entry.clone());
            added.push((key, entry));
        }
        if !added.is_empty() {
            self.effects
                .insert(effect, added.iter().map(|(key, _)| *key).collect());
        }
        SheetChange {
            added,
            removed,
            size: self.entries.len(),
        }
    }

    /// The factor the effects' mods put on the mob's speed: stat 8 as the client
    /// recomputes it over the mob's stat 8 with the effects' entries alone, over that stat; 1 with
    /// none, never below 0.
    #[must_use]
    pub fn movement_factor(&self) -> f32 {
        if self.effects.is_empty() {
            return 1.0;
        }
        let factor = self.value(MOVEMENT_SPEED, self.speed) / self.speed;
        if factor.is_finite() {
            factor.max(0.0)
        } else {
            1.0
        }
    }

    /// Stat `stat` as the client recomputes it over `base` with the effects' entries alone
    /// ([`crate::stats::StatSheet::value`]).
    #[must_use]
    pub fn value(&self, stat: usize, base: f32) -> f32 {
        let mut values = [0.0; STAT_COUNT];
        values[stat] = base;
        self.effects_over(values).value(stat)
    }

    /// The mob's most health over `base`, its own, with the effects' entries alone: recomputed in
    /// f64 with no bound ([`crate::stats::StatSheet::unbounded`]), to a whole point where they
    /// change it (ours: the official health is whole, OBSERVED 103-463 capture).
    #[must_use]
    pub fn most(&self, base: f64) -> f64 {
        let sheet = self.effects_over([0.0; STAT_COUNT]);
        let most = sheet.unbounded(crate::stats::MAX_HEALTH, base);
        if most == base { base } else { most.round() }
    }

    /// A sheet of the stats `values` under the effects' entries alone.
    fn effects_over(&self, values: [f32; STAT_COUNT]) -> StatSheet {
        let mut stats = StatSheet::new(values);
        for (effect, keys) in &self.effects {
            let mods = keys
                .iter()
                .filter_map(|key| self.entries.get(key))
                .map(|entry| entry.modifier.clone())
                .collect();
            stats.set(Source::Effect(effect.0), mods);
        }
        stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::HitKind;
    use crate::mobs::MobState;

    fn ai() -> &'static Ai {
        &crate::data::Data::builtin().tuning().ai
    }

    const MOB: EntityId = EntityId(7_001);
    const ABILITY: EntityId = EntityId(7_002);

    /// A made-up snare's entry: MovementSpeed × `factor`, labelled, with the holder as source.
    fn snare(factor: f32) -> MobModifier {
        MobModifier {
            modifier: slow(factor, "testsnare", Modifier::DEFAULT_FLAGS),
            source: MOB.0 as i64,
        }
    }

    fn pace(slow: Option<f32>, casting: bool) -> WorldEvent {
        WorldEvent::MobPace {
            mob: MOB,
            slow,
            casting,
            size: 0,
        }
    }

    fn cast(slow: Option<f32>, walking: bool) -> WorldEvent {
        WorldEvent::MobCast {
            mob: MOB,
            ability: ABILITY,
            slow,
            walking,
            size: 0,
        }
    }

    /// The size `event` carries, a slow's.
    fn size(event: &WorldEvent) -> usize {
        match event {
            WorldEvent::MobPace { size, .. } | WorldEvent::MobCast { size, .. } => *size,
            other => panic!("{other:?}"),
        }
    }

    /// A player's hit on the mob, `provoked` or not.
    fn hit(provoked: bool) -> WorldEvent {
        WorldEvent::MobHit {
            mob: MOB,
            attacker: EntityId(9),
            kind: HitKind::Ability,
            health_after: 1.0,
            died: false,
            provoked,
            amount: 1.0,
            critical: false,
            text: 1,
            yaw: 0.0,
            stopped: None,
            form: crate::combat::HitForm::Direct,
            owner: None,
            creature: true,
        }
    }

    #[test]
    fn a_newborn_sheet_holds_the_activations_walking_slow_under_key_0() {
        let sheet = MobSheet::new(ai());
        assert_eq!(sheet.len(), 1);
        let walk = &sheet.entries()[&WALK_SLOW_KEY];
        assert_eq!(walk.modifier.amount, ai().walk_slow);
        assert_eq!(walk.modifier.label, WALK_SLOW_LABEL);
        assert_eq!(walk.modifier.flags, WALK_SLOW_FLAGS);
        assert_eq!(walk.source, NO_SOURCE);
        assert_eq!(sheet.movement_factor(), 1.0);
    }

    #[test]
    fn the_sheet_follows_the_slows_the_players_are_told() {
        let mut sheet = MobSheet::new(ai());
        sheet.follow(&mut WorldEvent::MobState {
            mob: MOB,
            state: MobState::Chase {
                target: EntityId(9),
            },
        });
        assert!(sheet.is_empty());
        let mut paced = pace(Some(0.4), false);
        sheet.follow(&mut paced);
        assert_eq!(size(&paced), 1);
        let mut shot = cast(Some(0.6), true);
        sheet.follow(&mut shot);
        assert_eq!(size(&shot), 2);
        assert_eq!(sheet.len(), 2);
        assert_eq!(sheet.entries()[&WALK_SLOW_KEY].modifier.amount, 0.4);
        let cast_slow = &sheet.entries()[&CAST_SLOW_KEY];
        assert_eq!(cast_slow.source, ABILITY.0 as i64);
        assert!(cast_slow.modifier.label.is_empty());
        let mut over = cast(None, true);
        sheet.follow(&mut over);
        assert_eq!(size(&over), 1);
        sheet.follow(&mut WorldEvent::MobState {
            mob: MOB,
            state: MobState::GiveUp,
        });
        assert_eq!(sheet.len(), 1);
        assert_eq!(
            sheet.entries()[&WALK_SLOW_KEY].modifier.amount,
            ai().walk_slow
        );
        // The slows are no effect's: the speed's factor stays 1.
        assert_eq!(sheet.movement_factor(), 1.0);
    }

    #[test]
    fn a_provoking_hit_takes_the_walking_slow_off_and_another_hit_leaves_it() {
        let mut sheet = MobSheet::new(ai());
        sheet.follow(&mut hit(false));
        assert!(sheet.entries().contains_key(&WALK_SLOW_KEY));
        sheet.follow(&mut hit(true));
        assert!(!sheet.entries().contains_key(&WALK_SLOW_KEY));
        assert!(sheet.is_empty());
    }

    #[test]
    fn a_slows_size_counts_the_effects_mods_on_the_sheet_then() {
        let mut sheet = MobSheet::new(ai());
        sheet.set_effect(EntityId(50), vec![snare(0.5), snare(0.9)]);
        let mut shot = cast(Some(0.6), true);
        sheet.follow(&mut shot);
        assert_eq!(size(&shot), 4);
        assert_eq!(sheet.size_with(true, true), 4);
        assert_eq!(sheet.size_with(false, false), 2);
        // The snare's end changes the sheet, not the size the shot was told with.
        sheet.set_effect(EntityId(50), Vec::new());
        assert_eq!(size(&shot), 4);
        let mut paced = pace(None, true);
        sheet.follow(&mut paced);
        assert_eq!(size(&paced), 1);
    }

    #[test]
    fn an_effects_mods_take_fresh_keys_above_the_slows_and_count_with_them() {
        let mut sheet = MobSheet::new(ai());
        sheet.follow(&mut cast(Some(0.6), true));
        let added = sheet.set_effect(EntityId(50), vec![snare(0.5)]);
        assert_eq!(added.added.len(), 1);
        assert_eq!(added.added[0].0, FIRST_EFFECT_KEY);
        assert!(added.removed.is_empty());
        assert_eq!(added.size, 3);
        assert_eq!(sheet.effect_keys(EntityId(50)), [FIRST_EFFECT_KEY]);
        assert!((sheet.movement_factor() - 0.5).abs() < 1e-6);
        // A second effect multiplies in; the first's end takes its key alone away.
        sheet.set_effect(EntityId(51), vec![snare(0.5)]);
        assert!((sheet.movement_factor() - 0.25).abs() < 1e-6);
        let gone = sheet.set_effect(EntityId(50), Vec::new());
        assert_eq!(gone.removed, [FIRST_EFFECT_KEY]);
        assert!(gone.added.is_empty());
        assert_eq!(gone.size, 3);
        assert!((sheet.movement_factor() - 0.5).abs() < 1e-6);
    }
}

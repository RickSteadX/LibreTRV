//! What a player who comes later is shown of the effects held (the follow-ups of
//! docs/abilities-plan.md steps 3 and 4): every player present and every mob were told of each
//! effect as it came, and the one who enters after it came is told it now, alone, before anything
//! that counts the entries it put on its holder's 0x0E.
//!
//! | Holder | Where the instance shows it | What the newcomer is told |
//! |---|---|---|
//! | a player present | its join (`Instance::join`), after the players present and the cornerstones | per effect it holds, in id order, its [`WorldEvent::EffectAdded`], then its mods' [`WorldEvent::EffectStatsChanged`] in the effect form (the keys the player's sheet holds them under, the whole sheet's size, below) |
//! | a live mob | `Instance::show_mobs`, after the mob's birth and activation, before its moves, its state, its slows and its health | per effect it holds, in id order, its [`WorldEvent::EffectAdded`], then one [`WorldEvent::MobSheetChanged`] whose added entries are every effect or timed use entry of the mob's sheet with its key but those its spawn carries (its own effects', `Sim::own_born`), and whose size counts them with the activation's walking slow (`MobSheet::size_with`), the one entry the newcomer's client holds then |
//!
//! Each add is the one the players present were told, with the effect's start (its last
//! refresh's, which the refresh's 0x102 patch gave them), its map, caster, source, `transient` and
//! next tick where set as they stand now (ours: the effect store keeps no other copy of them). The
//! caster's team is the caster's now, so a caster gone counts as a player's (ours; the add of its
//! time gave a mob's). An effect the players were not told of (`SERVER_ONLY`) is shown nothing
//! but a player's mods, which they were told. An ability entity's effects go with its spawn, which
//! is step 6's (plan step 7: its 0x102 f1, the effects it holds from its birth). How troved's host
//! sends these to the newcomer is plan step 8's.
//!
//! A player's [`WorldEvent::EffectStatsChanged`] carries the size of the player's whole sheet
//! (`StatSheet::modifiers`' count: the class's, the gear's, the gems', the armour's, the casts'
//! and the effects' entries), as every stats change to the players present does
//! (`StatSheet::set`): trove-world does not know what a viewer's client holds of another player's
//! sheet. That is not the count the newcomer's client holds after it: the others' entity troved
//! builds today carries the base stats alone and no modifiers (`WorldHost::shown_profile`), so
//! that client holds only what the changes after its arrival add, a gap the viewers'
//! [`WorldEvent::StatsChanged`] has too. Plan step 8 settles the count: either the size shown to
//! a viewer becomes the count that viewer holds, or the others' entity carries the stats sheet
//! and the whole sheet's count stays.

use trove_content::tables::Modifier;

use crate::entities::Entities;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::Instance;
use crate::mobs::Mind;
use crate::mobs::sheet::{FIRST_EFFECT_KEY, SheetChange};
use crate::stats::{Source, StatChange};

use super::{Effect, EffectStore, mods_source, stat_effect};

/// The add of the held `effect` as a newcomer is told it (module docs).
fn added(ents: &Entities, effect: &Effect) -> WorldEvent {
    // A player's or a mob's effect came from its caster, as its own add said; an ability
    // entity's go with its spawn (module docs).
    WorldEvent::EffectAdded {
        holder: effect.holder,
        effect: effect.id,
        map: effect.map,
        prefab: effect.prefab.clone(),
        component: effect.component,
        source: effect.source,
        caster: effect.caster,
        team: ents.team(effect.caster),
        start: effect.start,
        transient: effect.transient,
        next_tick: effect.state.next_tick,
        from: effect.caster,
    }
}

/// The effects `holder` holds that the players were told of, in id order.
fn told(store: &EffectStore, holder: EntityId) -> impl Iterator<Item = &Effect> {
    store.on(holder).filter(|effect| effect.told)
}

impl Instance {
    /// What a player who comes later is shown of the effects the mob `entity` of `mind` holds,
    /// after its birth and its activation (module docs): each add, then the effects' entries of its
    /// sheet with their count. Nothing for a mob that holds none.
    pub(crate) fn shown_mob_effects(&self, entity: EntityId, mind: &Mind) -> Vec<WorldEvent> {
        let sim = &self.sim;
        let mut shown: Vec<WorldEvent> = told(&sim.effects, entity)
            .map(|effect| added(&sim.ents, effect))
            .collect();
        // Above the slows' keys, the effects' and the timed uses' (`MobSheet::set_effect`), but
        // those its spawn carries (`Sim::own_born`).
        let entries = mind.sheet.entries().range(FIRST_EFFECT_KEY..);
        let entries = entries.filter(|(key, _)| !mind.view.mods.iter().any(|(own, _)| own == *key));
        let entries: Vec<_> = entries.map(|(key, entry)| (*key, entry.clone())).collect();
        if !entries.is_empty() {
            shown.push(WorldEvent::MobSheetChanged {
                mob: entity,
                change: SheetChange {
                    added: entries,
                    removed: Vec::new(),
                    // The activation's walking slow and the effects' entries (module docs).
                    size: mind.sheet.size_with(true, false),
                },
            });
        }
        shown
    }

    /// What `to`, a player who comes later, is shown of the effects the players present hold
    /// (module docs): per player in session order and per effect in id order, its add if told and
    /// its mods. `to`'s own player is left out.
    pub(crate) fn shown_player_effects(&self, to: SessionId) -> Vec<Outgoing> {
        let sim = &self.sim;
        let mut shown = Vec::new();
        for (&session, player) in &sim.players {
            if session == to {
                continue;
            }
            for effect in sim.effects.on(player.entity) {
                if effect.told {
                    shown.push(Outgoing::new(to, added(&sim.ents, effect)));
                }
                let sheet = &player.stats;
                let entries: Vec<(u64, Modifier)> = sheet
                    .modifiers()
                    .iter()
                    .filter(|(key, _)| sheet.source_of(**key) == Some(Source::Effect(effect.id.0)))
                    .map(|(key, modifier)| (*key, modifier.clone()))
                    .collect();
                if entries.is_empty() {
                    continue;
                }
                let source = sim
                    .content
                    .prefabs
                    .get(&effect.prefab)
                    .and_then(stat_effect)
                    .map_or(effect.id, |stats| {
                        mods_source(stats, effect.holder, effect.id)
                    });
                let event = WorldEvent::EffectStatsChanged {
                    player: player.entity,
                    effect: effect.id,
                    source,
                    change: StatChange {
                        removed: Vec::new(),
                        added: entries,
                        context: None,
                        // The whole sheet's count, as every stats change's (module docs).
                        size: sheet.modifiers().len(),
                    },
                };
                shown.push(Outgoing::new(to, event));
            }
        }
        shown
    }
}

#[cfg(test)]
mod tests;

//! What a player who comes later is shown of the effects held (the follow-ups of
//! docs/abilities-plan.md steps 3 and 4): every player present and every mob were told of each
//! effect as it came, and the one who enters after it came is told it now, alone, before anything
//! that counts the entries it put on its holder's 0x0E.
//!
//! A player present's effects are shown at its join (`Instance::join`), a live mob's in
//! `Instance::show_mobs`: each held effect's [`WorldEvent::EffectAdded`] in id order, then its mods
//! ([`WorldEvent::EffectStatsChanged`], or one [`WorldEvent::MobSheetChanged`] sized by
//! `MobSheet::size_with`). Each add is as the players present were told it, as it stands now
//! (ours), and a `SERVER_ONLY` one shows a player's mods alone. A player's
//! [`WorldEvent::EffectStatsChanged`] carries its whole sheet's size, which is not what a viewer's
//! client holds of it (plan step 8 settles the count).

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
    // entity's go with its spawn.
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
                    // The activation's walking slow and the effects' entries.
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

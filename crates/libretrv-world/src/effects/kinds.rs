//! Where the kinds' own rules meet the store: the state each kind keeps on a held effect, and the
//! start and end of a stun ([`super::stun`]) and of a damage over time ([`super::dot`]) at the
//! store's add and end, a taunt's end ([`super::taunt`]), those of fuel tiers, which follow their
//! pool's changes too, and those of an energy set (0x7D8), each a set of its player holder's
//! energy, told to it when the whole number changed and heard by its triggers then, its start's
//! heard always (ours: a switch back in at 0 energy ends a form left on), its end at a bulk end, a
//! class switch's, a death's or a leave's, setting nothing (ours: a class switch leaves the next
//! class its energy), and of a grapple's attach (0x27E), which holds its owner's grapple
//! (`Sim::hold_grapple`), and the starts of a ride trigger (0x5A) and a block trigger (0x310),
//! their fires at their adds (`super::trigger`). A cooldown watcher (0x2B0) on a player hears, at
//! the effects' next tick, its add while the cooldown of its key runs, no charge and time left, and
//! each start of it, which apply its s1 through CanApply, cast as s1 says, its child, and each
//! completion, which ends its children, told, in the order the cooldowns went (FACT
//! `FUN_14065dae0`, `FUN_14065c660`, `FUN_14065d930`, the listener slots `0x14065d830` and
//! `0x14065d7b0`; the key compared as [`prefab_key`]s, the exe's without case); a mob's hears
//! nothing (FACT: it needs 0x112). A shield ([`super::shield`]) needs no start of its own beyond
//! its state: it acts in the instance's hit application, as a death-save block (0x2C4) does in
//! `Sim::wound`. A player's first no-ride (0x300) and the end of its last tell it
//! [`WorldEvent::RideBlocked`], which trvd keeps its rides to.
//! A tier manager (0x37E) puts on and takes off its tiers' effects as fuel tiers do, and its end
//! ends them ([`super::tiers`]).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{
    Applies, BLOCK_TRIGGER_COMPONENT, COOLDOWN_WATCH_COMPONENT, EffectDetail, FuelTiers,
    NO_RIDE_COMPONENT, POLYMORPH_FREE_USE_SLOTS, Polymorph, Prefab, RIDE_TRIGGER_COMPONENT,
    SLOT_SWAP_COMPONENT, SetEnergy, SlotHide, TIER_MANAGER_COMPONENT, Taunt, TextKey, prefab_key,
};

use super::{Ask, Effect, KindState, NO_INTERACTION_DESPAWN, Outcome, Refresh, Via};
use crate::cooldowns::Watched;
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::instance::{Landed, Sim};

impl KindState {
    /// The state of an effect of kind `detail` added at `start`: a damage over time's first tick
    /// ([`super::dot::first_tick`]), a stun holding, a shield registered with no hit counted, a
    /// periodic self-apply's, spawner's or converter's first fire ([`super::periodic`]) or a
    /// drain's first take, at its start ([`super::drain`]), a taunt's first find
    /// ([`super::taunt`]), a scale by health's factor (`super::scale`).
    #[must_use]
    pub(crate) fn starting(found: &Prefab, start: Instant) -> Self {
        let Some(component) = &found.effect else {
            return Self::default();
        };
        match &component.detail {
            EffectDetail::Damage(damage) => Self {
                next_tick: super::dot::first_tick(damage, start),
                ..Self::default()
            },
            EffectDetail::Stun(_) => Self {
                stunned: true,
                ..Self::default()
            },
            EffectDetail::Taunt(taunt) if taunt.taunter == Taunt::OWNER => match found.finder {
                Some(_) => Self {
                    turned: Some(Vec::new()),
                    next_fire: Some(start),
                    ..Self::default()
                },
                None => Self {
                    taunts: true,
                    ..Self::default()
                },
            },
            EffectDetail::Shield { .. } => Self {
                shield_hits: Some(0),
                ..Self::default()
            },
            EffectDetail::DamageModifier(modifier) if modifier.capacity > 0.0 => Self {
                absorbed: Some(0.0),
                ..Self::default()
            },
            EffectDetail::Periodic(periodic) => Self {
                next_fire: super::periodic::first_fire(periodic, start),
                ..Self::default()
            },
            EffectDetail::Pulse(pulse) => Self {
                next_fire: super::periodic::first_pulse(pulse, start),
                ..Self::default()
            },
            EffectDetail::Drain(_) | EffectDetail::Convert(_) => Self {
                next_fire: Some(start),
                ..Self::default()
            },
            EffectDetail::Scale(scale) => Self {
                scale: Some(scale.factor),
                ..Self::default()
            },
            EffectDetail::Resize {
                factor,
                other_parts: false,
            } => Self {
                scale: Some(*factor),
                ..Self::default()
            },
            EffectDetail::Resize {
                factor,
                other_parts: true,
            } => Self {
                head_scale: Some(*factor),
                ..Self::default()
            },
            _ => Self::default(),
        }
    }
}

impl Sim {
    /// The text keys `holder`'s held 0x278s name, in the order they went on.
    pub(crate) fn worn_keys(&self, holder: EntityId) -> Vec<TextKey> {
        self.effects
            .on(holder)
            .filter_map(|effect| self.content.prefabs.get(&effect.prefab)?.effect.as_ref())
            .filter_map(|found| match &found.detail {
                EffectDetail::Keys(keys) => Some(keys.iter().cloned()),
                _ => None,
            })
            .flatten()
            .collect()
    }

    /// The reason bits `holder`'s held 0x298s and polymorphs, and the 0x216s of the ability
    /// entities that hide on it, set in its slot type `slot`'s hide flags.
    pub(crate) fn hide_mask(&self, holder: EntityId, slot: i64) -> i64 {
        let entities = self.ents.hide.values().filter(|(on, _)| *on == holder);
        self.effects
            .on(holder)
            .flat_map(|effect| self.slot_hides(effect))
            .chain(entities.map(|(_, hide)| *hide))
            .filter(|hide| hide.slot == slot)
            .fold(0, |mask, hide| mask | hide.reason)
    }

    /// The hides `effect` holds: a 0x298's, or a polymorph's ([`Polymorph::slot_hides`]).
    fn slot_hides(&self, effect: &Effect) -> Vec<SlotHide> {
        let prefab = self.content.prefabs.get(&effect.prefab);
        match prefab.and_then(|prefab| Some(&prefab.effect.as_ref()?.detail)) {
            Some(EffectDetail::SlotHide(hide)) => vec![*hide],
            Some(EffectDetail::Polymorph(form)) => form.slot_hides().collect(),
            _ => Vec::new(),
        }
    }

    /// The polymorph `holder` wears, its newest held one the engine runs (FACT `FUN_14072afc0`
    /// writes its rig over the last).
    #[must_use]
    pub(crate) fn form(&self, holder: EntityId) -> Option<&Polymorph> {
        let forms = self.effects.on(holder).filter_map(|effect| {
            let form = self.content.prefabs.get(&effect.prefab)?.polymorph()?;
            Some(form).filter(|form| !form.unread)
        });
        forms.last()
    }

    /// Whether `effect`, past its end, is a polymorph its player holder keeps: while the player is
    /// mounted, or runs a live use whose slot type is not one of [`POLYMORPH_FREE_USE_SLOTS`]
    /// (FACT `FUN_14072b8d0`; its third hold, fishing, trvd keeps no state of; ours: a use of no
    /// slot type holds nothing).
    pub(crate) fn holds_form(&self, effect: &Effect) -> bool {
        let form = self
            .content
            .prefabs
            .get(&effect.prefab)
            .and_then(Prefab::polymorph);
        let Some((_, player)) = form.and_then(|_| self.player_of(effect.holder)) else {
            return false;
        };
        let holds = |running: &crate::abilities::Running| {
            let ability = self.content.abilities.get(&running.path);
            let slot_type = ability.and_then(|ability| ability.slot_type);
            slot_type.is_some_and(|slot_type| !POLYMORPH_FREE_USE_SLOTS.contains(&slot_type))
        };
        player.ride.mounted || player.interaction().live().is_some_and(holds)
    }

    /// Tells every player the hide flags that the 0x298 or polymorph `effect` just changed on its
    /// player.
    fn tell_slot_hide(&self, effect: &Effect, events: &mut Vec<Outgoing>) {
        for hide in self.slot_hides(effect) {
            events.extend(self.tell_hidden(effect.holder, hide.slot));
        }
    }

    /// Tells every player the hide flags of `holder`'s slot type `slot`, when `holder` is a player.
    pub(crate) fn tell_hidden(&self, holder: EntityId, slot: i64) -> Vec<Outgoing> {
        if !self.ents.session.contains_key(&holder) {
            return Vec::new();
        }
        let mask = self.hide_mask(holder, slot);
        let event = WorldEvent::SlotHidden {
            player: holder,
            slot,
            mask,
        };
        self.to_all(&event)
    }

    /// A begin of `holder`'s item of `slot_type`: each slot swap it holds that plays that slot type
    /// with its f2 gives the picker back (module docs).
    pub(crate) fn give_back_swaps(&mut self, holder: EntityId, slot_type: i64) {
        let gives_back = |prefab: &str| {
            let swap = self.content.prefabs.get(prefab).and_then(Prefab::slot_swap);
            swap.is_some_and(|swap| swap.ends_at_begin && swap.plays == slot_type)
        };
        let given: Vec<EntityId> = self
            .effects
            .on(holder)
            .filter(|held| gives_back(&held.prefab))
            .map(|held| held.id)
            .collect();
        for id in given {
            if let Some(held) = self.effects.get_mut(id) {
                held.state.given_back = true;
            }
        }
    }

    /// A begin of `holder`'s item `item`: unless the item catalog tags it
    /// [`NO_INTERACTION_DESPAWN`], each held 0x5C with s1.f6 ends at the next tick (module docs;
    /// an item the catalog lacks holds no tag).
    pub(crate) fn despawn_at_begin(&mut self, holder: EntityId, item: &str) {
        let item = self.content.items.get(&prefab_key(item));
        let tags = item.map_or(&[][..], |def| &def.tags[..]);
        if tags
            .iter()
            .any(|tag| tag.eq_ignore_ascii_case(NO_INTERACTION_DESPAWN))
        {
            return;
        }
        let ends = |prefab: &str| {
            let found = self.content.prefabs.get(prefab);
            matches!(found.and_then(|found| Some(&found.effect.as_ref()?.detail)),
                Some(EffectDetail::Apply(list)) if list.ends_at_begin)
        };
        let ending: Vec<EntityId> = self
            .effects
            .on(holder)
            .filter(|held| ends(&held.prefab))
            .map(|held| held.id)
            .collect();
        for id in ending {
            if let Some(held) = self.effects.get_mut(id) {
                held.state.despawning = true;
            }
        }
    }

    /// A told `change`, old to new, of `holder`'s pool of `kind`: each fuel tiers of that type it
    /// holds follows it (module docs).
    pub(crate) fn follow_tiers(
        &mut self,
        (holder, kind): (EntityId, u32),
        change: (f32, f32),
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let following: Vec<(EntityId, &FuelTiers)> = (self.effects.on(holder))
            .filter_map(|held| Some((held.id, content.prefabs.get(&held.prefab)?.fuel_tiers()?)))
            .filter(|(_, tiers)| tiers.kind == kind)
            .collect();
        let mut events = Vec::new();
        for (id, tiers) in following {
            self.cross_tiers(id, tiers, change, now, &mut events);
        }
        events
    }

    /// The listener of the fuel tiers `id` at a change from `old` to `new` (FACT `FUN_1406dea80`): a
    /// tier whose level the change crosses up, or one below `old` it falls to, goes on; with s1.f2
    /// each such tier, else the last of them with every other off, and a drop takes off a tier
    /// above `new`.
    fn cross_tiers(
        &mut self,
        id: EntityId,
        tiers: &FuelTiers,
        (old, new): (f32, f32),
        now: Instant,
        events: &mut Vec<Outgoing>,
    ) {
        let mut last = None;
        for (index, (level, effects)) in tiers.tiers.iter().enumerate() {
            if new < *level {
                if !tiers.cumulative && new < old {
                    self.take_off_tier(id, index, events);
                }
            } else if (old < new && old < *level) || (new < old && *level < old) {
                if tiers.cumulative {
                    self.put_on_tier(id, index, effects, now, events);
                } else {
                    last = Some(index);
                }
            }
        }
        if let Some(last) = last {
            self.put_on_tier(id, last, &tiers.tiers[last].1, now, events);
            for index in (0..tiers.tiers.len()).filter(|index| *index != last) {
                self.take_off_tier(id, index, events);
            }
        }
    }

    /// Puts on the tier `index`'s `effects` of the fuel tiers or tier manager `id`, each as a
    /// hit's, cast by its holder from `id` (FACT `FUN_1406deda0` → `FUN_1406c21c0`), its child, so
    /// that a stats one tells its mods alone (`super`); their spawns wait for the tick
    /// ([`crate::fuel`]).
    pub(super) fn put_on_tier(
        &mut self,
        id: EntityId,
        index: usize,
        effects: &[String],
        now: Instant,
        events: &mut Vec<Outgoing>,
    ) {
        let Some(holder) = self.effects.get(id).map(|tiers| tiers.holder) else {
            return;
        };
        let mut put = Vec::new();
        for path in effects {
            // The id's eight bytes as they are.
            let ask = Ask {
                holder,
                caster: holder,
                source: Some(id.0 as i64),
                refresh: Refresh::Caster,
                parent: Some(id),
            };
            let applied = self.apply_asked(ask, path, Via::Hit, now);
            if let Some(Outcome::Added(effect) | Outcome::Refreshed(effect)) = applied.outcome() {
                put.push(*effect);
            }
            events.extend(applied.events);
            self.fuel.spawns.extend(applied.spawns);
        }
        if let Some(tiers) = self.effects.get_mut(id) {
            tiers.state.tiers.entry(index).or_default().extend(put);
        }
    }

    /// Takes off what the tier `index` of the fuel tiers or tier manager `id` put on (FACT
    /// `FUN_1406debf0`).
    pub(super) fn take_off_tier(&mut self, id: EntityId, index: usize, events: &mut Vec<Outgoing>) {
        let put = (self.effects.get_mut(id)).and_then(|tiers| tiers.state.tiers.remove(&index));
        for effect in put.into_iter().flatten() {
            self.end_effect(effect, true, events);
        }
    }

    /// The held fuel tiers `id` applied again at `now` (ours): what its
    /// tiers put on comes off and its start runs again, so that the tier its pool meets goes on
    /// fresh.
    pub(super) fn restart_tiers(&mut self, id: EntityId, now: Instant, events: &mut Vec<Outgoing>) {
        let content = Arc::clone(&self.content);
        let Some(effect) = self.effects.get(id) else {
            return;
        };
        let holder = effect.holder;
        let on: Vec<usize> = effect.state.tiers.keys().copied().collect();
        let Some(tiers) = (content.prefabs.get(&effect.prefab)).and_then(Prefab::fuel_tiers) else {
            return;
        };
        for index in on {
            self.take_off_tier(id, index, events);
        }
        let amount = self.fuel.amount(holder, tiers.kind);
        self.cross_tiers(id, tiers, (-1.0, amount), now, events);
    }

    /// Whether `holder` holds fuel tiers with s1.f4 one of whose tiers is on, so that it begins
    /// nothing (FACT `FUN_1406deda0`; until the tier comes off, INFERRED).
    pub(crate) fn tiers_hold(&self, holder: EntityId) -> bool {
        let holds = |prefab: &str| {
            let tiers = (self.content.prefabs.get(prefab)).and_then(Prefab::fuel_tiers);
            tiers.is_some_and(|tiers| tiers.holds_begins)
        };
        (self.effects.on(holder)).any(|held| !held.state.tiers.is_empty() && holds(&held.prefab))
    }

    /// The kind's start of the effect `id` just added to its holder, at `now`.
    pub(super) fn kind_started(&mut self, id: EntityId, now: Instant, events: &mut Vec<Outgoing>) {
        let Some(effect) = self.effects.get(id).cloned() else {
            return;
        };
        let content = Arc::clone(&self.content);
        if let Some(tiers) = (content.prefabs.get(&effect.prefab)).and_then(Prefab::fuel_tiers) {
            let amount = self.fuel.amount(effect.holder, tiers.kind);
            self.cross_tiers(id, tiers, (-1.0, amount), now, events);
        }
        if effect.component == SLOT_SWAP_COMPONENT {
            let others: Vec<EntityId> = self
                .effects
                .on(effect.holder)
                .filter(|other| other.component == SLOT_SWAP_COMPONENT && other.id != id)
                .map(|other| other.id)
                .collect();
            for other in others {
                self.end_effect(other, true, events);
            }
        }
        if effect.state.stunned {
            self.start_stun(id, effect.holder, now, events);
        }
        if effect.component == super::dot::DAMAGE_OVER_TIME {
            self.start_damage(&effect);
        }
        if let Some(set) = energy_set(content.prefabs.get(&effect.prefab)) {
            self.set_energy(effect.holder, set.at_start(), Some(now), events);
        }
        if effect.component == COOLDOWN_WATCH_COMPONENT {
            self.watch_added(&effect);
        }
        if effect.component == TIER_MANAGER_COMPONENT {
            self.effects.managers_added.push(id);
        }
        self.tell_slot_hide(&effect, events);
        self.tell_resized(&effect, events);
        self.scale_started(&effect, events);
        self.tell_ride_block(&effect, true, events);
        self.hold_grapple(&effect, now);
        let fired = match effect.component {
            RIDE_TRIGGER_COMPONENT => self.ride_added(id, now),
            BLOCK_TRIGGER_COMPONENT => self.run_blocks(id, now),
            _ => Landed::default(),
        };
        events.extend(fired.events);
        self.effects.spawns.extend(fired.spawns);
    }

    /// Sets the energy of `holder`, where it is a player, to `value` (module docs): at a start, at
    /// `start`, heard whether it changed or not; at an end, as the tick left it.
    fn set_energy(
        &mut self,
        holder: EntityId,
        value: i32,
        start: Option<Instant>,
        events: &mut Vec<Outgoing>,
    ) {
        let session = self.ents.session.get(&holder).copied();
        let Some((session, player)) =
            session.and_then(|session| Some((session, self.players.get_mut(&session)?)))
        else {
            return;
        };
        let stats = player.energy_stats();
        let energy = match start {
            Some(now) => player.energy(now),
            None => player.energy_as_ticked(),
        };
        let changed = energy.set(value, stats);
        let whole = energy.integer();
        if let Some(energy) = changed {
            let set = WorldEvent::EnergySet {
                player: holder,
                energy,
            };
            events.push(Outgoing::new(session, set));
        }
        if changed.is_some() || start.is_some() {
            self.hear_energy(holder, whole, stats.max_integer());
        }
    }

    /// The kind's end of `effect`, just taken from the store, told or silent.
    pub(super) fn kind_ended(&mut self, effect: &Effect, told: bool, events: &mut Vec<Outgoing>) {
        if effect.state.stunned {
            self.end_stun(effect, told, events);
        }
        if effect.state.taunts || effect.state.turned.is_some() {
            self.end_taunt(effect);
        }
        if effect.component == super::dot::DAMAGE_OVER_TIME {
            self.end_damage(effect, told);
        }
        let tiers = (self.content.prefabs.get(&effect.prefab)).and_then(Prefab::fuel_tiers);
        if tiers.is_some_and(|tiers| tiers.ends_tiers) || effect.component == TIER_MANAGER_COMPONENT
        {
            for put in effect.state.tiers.values().flatten() {
                self.end_effect(*put, told, events);
            }
        }
        let set = energy_set(self.content.prefabs.get(&effect.prefab));
        if let Some(set) = set.filter(|_| !self.effects.bulk) {
            self.set_energy(effect.holder, set.at_end(), None, events);
        }
        if told {
            self.tell_slot_hide(effect, events);
            self.tell_resized(effect, events);
        }
        self.tell_ride_block(effect, false, events);
    }

    /// Tells the player holder of the no-ride `effect`, just added (`on`) or ended, that its rides
    /// are blocked, when it is its first held one, or free, when none is left: on every end path,
    /// a silent one too, whose gone session drops it.
    fn tell_ride_block(&self, effect: &Effect, on: bool, events: &mut Vec<Outgoing>) {
        if effect.component != NO_RIDE_COMPONENT {
            return;
        }
        let Some(&session) = self.ents.session.get(&effect.holder) else {
            return;
        };
        let held = (self.effects.on(effect.holder))
            .filter(|held| held.component == NO_RIDE_COMPONENT)
            .count();
        if held == usize::from(on) {
            let player = effect.holder;
            events.push(Outgoing::new(
                session,
                WorldEvent::RideBlocked { player, on },
            ));
        }
    }

    /// The cooldown watcher `watcher` just added: due at the next tick when its player holder's
    /// cooldown of its key runs, and deaf to what that cooldown did before it (module docs).
    fn watch_added(&mut self, watcher: &Effect) {
        let Some((_, key)) = watch_of(self.content.prefabs.get(&watcher.prefab)) else {
            return;
        };
        let Some((_, player)) = self.player_of(watcher.holder) else {
            return;
        };
        let cooldowns = player.cooldowns();
        let running =
            (cooldowns.iter()).any(|(path, _)| prefab_key(path) == key && !cooldowns.ready(path));
        let before = cooldowns.unheard();
        self.effects.watches.push((watcher.id, running, before));
    }

    /// The cooldown watchers' part of the effects' tick at `now` (module docs): what their fires
    /// and ends tell; their spawns wait for the tick's.
    pub(super) fn hear_cooldowns(&mut self, now: Instant) -> Vec<Outgoing> {
        let mut watched: BTreeMap<EntityId, Vec<Watched>> = BTreeMap::new();
        for player in self.players.values_mut() {
            let heard = player.cooldowns_mut().take_watched();
            if !heard.is_empty() {
                watched.insert(player.entity, heard);
            }
        }
        let added = std::mem::take(&mut self.effects.watches);
        if watched.is_empty() && added.iter().all(|(_, due, _)| !due) {
            return Vec::new();
        }
        let watchers: Vec<(EntityId, EntityId, String)> = (self.effects.iter())
            .filter(|held| held.component == COOLDOWN_WATCH_COMPONENT)
            .map(|held| (held.id, held.holder, held.prefab.clone()))
            .collect();
        let content = Arc::clone(&self.content);
        let mut events = Vec::new();
        for (watcher, holder, prefab) in watchers {
            let Some((applies, key)) = watch_of(content.prefabs.get(&prefab)) else {
                continue;
            };
            let new = added.iter().find(|(id, ..)| *id == watcher);
            let (due, before) = new.map_or((false, 0), |(_, due, before)| (*due, *before));
            let due = due.then(|| Watched::Started(key.to_owned()));
            let heard = watched.get(&holder).map_or(&[][..], |heard| heard);
            let heard = heard.get(before..).unwrap_or_default();
            for did in due.iter().chain(heard) {
                if self.effects.get(watcher).is_none() {
                    break;
                }
                match did {
                    Watched::Started(path) if prefab_key(path) == key => {
                        self.fire_watch((watcher, holder), applies, now, &mut events);
                    }
                    Watched::Completed(path) if prefab_key(path) == key => {
                        let applied = (self.effects.on(holder))
                            .filter(|effect| effect.parent == Some(watcher))
                            .map(|effect| effect.id)
                            .collect();
                        events.extend(self.end_effects(applied, true));
                    }
                    _ => {}
                }
            }
        }
        events
    }

    /// The fire of the cooldown watcher `watcher` on `holder` at `now`: `applies` goes on it
    /// through CanApply, its child (module docs).
    fn fire_watch(
        &mut self,
        (watcher, holder): (EntityId, EntityId),
        applies: &Applies,
        now: Instant,
        events: &mut Vec<Outgoing>,
    ) {
        let content = Arc::clone(&self.content);
        let path = &applies.effect;
        let Some(effect) = content.prefabs.get(path).filter(|_| self.live(holder)) else {
            return;
        };
        if self.check(holder, path, effect, now).is_err() {
            return;
        }
        let who = (holder, self.cast_by(holder, applies), None);
        let applied = self.apply_under(who, Some(watcher), path, Via::of(applies), now);
        events.extend(applied.events);
        self.effects.spawns.extend(applied.spawns);
    }
}

/// The cooldown watcher `found` is, if it is one: what it applies and its key.
fn watch_of(found: Option<&Prefab>) -> Option<(&Applies, &str)> {
    match &found?.effect.as_ref()?.detail {
        EffectDetail::CooldownWatch { applies, key } => Some((applies, key.as_str())),
        _ => None,
    }
}

/// The energy set `found` is, if it is one.
fn energy_set(found: Option<&Prefab>) -> Option<SetEnergy> {
    match &found?.effect.as_ref()?.detail {
        EffectDetail::SetEnergy(set) => Some(*set),
        _ => None,
    }
}

#[cfg(test)]
mod tests;

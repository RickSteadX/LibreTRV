//! The flask: an item fed by a fuel pool, its charges 0x174 ([`ItemCharges`]), whose self-cast
//! consumes one (0x10E f10, [`trove_content::tables::AbilityUse::consumes_charges`]). No rule here
//! names a flask: they hold for the 23 `collections/flask/` prefabs because those are the loaded
//! items that hold both (the flask design, section 2; exe.md of that design, sections 2 and 3). The
//! rules, FACT but where marked:
//! - Its capacity is its holder's stat f2, floored, when f2 names one, else f1 (`FUN_140732960`),
//!   and it shows `clamp(pool, 0, capacity)` (`FUN_140732ac0`): a pool above its capacity shows the
//!   capacity.
//! - A consume sets the pool to the count shown − 1 (`FUN_140732bb0` → `FUN_1406dc270`), every
//!   player present told ([`crate::fuel`]); at none it consumes nothing (`FUN_1407453e0`).
//! - Q begins it as any self-cast ([`crate::abilities`]), judged by its use alone
//!   ([`AbilityUses::drinkable`]) and refused at none (ours: INFERRED from the inventory's "can
//!   consume", `FUN_140744b40`); its start consumes before its effects go on (`FUN_140742d50`,
//!   then `FUN_1407428b0`). A 0x234 uses it so too, with no check of its own ([`crate::effects`]).
//!   Each consume is heard by its holder's consume listeners, the emblems' 0x1E0, in its call,
//!   so before the drink's effects (`FUN_1407453e0`; `effects::listener`).
//! - Its use cooldown is its 0x10E f3, 0 on every flask, unless `data/tuning.yaml`'s
//!   `flask.use_cooldowns` names it ([`use_cooldowns`]): the owner's trial of 60 s on the
//!   Death-Defying Vial, `collections/flask/vial_auto`, whose official value is 0. The 5 s after an
//!   equip is the worn 0x322 `equip_flask_cooldown_5`, keyed by the same path
//!   ([`crate::cooldowns`]).
//! - A use the engine refuses, of an item whose use consumes charges, is told its pool's call that
//!   changed nothing, so that a client that predicted the consume shows the count again (FACT
//!   `FUN_1406dbbc0` calls `FUN_1406dc030` when nothing changed; the flask design's section 2).
//! - A refiller 0x176 fills every item at its slot types that holds charges to its capacity, and
//!   its user's health and energy as its f1 and f2 say (FACT `FUN_140733640`; [`Refiller`]): the
//!   Rejuvenation Station. Nothing else refills: no respawn, class switch or time (FACT, OBSERVED).
//! - A class switch puts the flask's and its emblems' worn lists on again, the items at
//!   [`FLASK_SLOT_TYPES`] (FACT `FUN_14064e6f0`), so their 0x322 starts the flask's 5 s, its
//!   strings cleared as the switch's own starts (OBSERVED 11 of 11; [`Registry::refit_flask`]); a
//!   respawn's re-wear starts no 0x322 (OBSERVED c1, 1 of 1; `Instance::put_on_worn`), nor a
//!   join's ([`Registry::entry_wear`]).
//!
//! The host keeps the pool between sessions: it seeds it at a join ([`Registry::seed_charges`]),
//! full for a player it kept none of (ours), and keeps it at the leave
//! ([`Registry::kept_charges`]).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use tracing::{info, trace};
use trove_content::tables::{AbilityUses, HealingParameters, ItemCharges, Refiller};

use crate::abilities::Worn;
use crate::effects::Application;
use crate::error::WorldError;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::{Landed, Sim};
use crate::registry::Registry;
use crate::stats::StatSheet;

/// The slot types of the items the flask holds, the flask and its two emblems, which a class
/// switch builds and equips again (FACT `FUN_14064e6f0`, the 0x22E `FlaskUserComponent`).
pub const FLASK_SLOT_TYPES: [i64; 3] = [7, 30, 31];

/// Whether the item at `path` is one the flask holds, its use at [`FLASK_SLOT_TYPES`]: a vial or
/// an emblem, whose worn list goes on effect by effect when the whole does not run yet
/// (`Instance::put_on_worn`; the flask design's section 2: an emblem whose listener waits still
/// greys the vial).
#[must_use]
pub fn in_flask(abilities: &AbilityUses, path: &str) -> bool {
    let slot = abilities.get(path).and_then(|item| item.slot_type);
    slot.is_some_and(|slot| FLASK_SLOT_TYPES.contains(&slot))
}

/// The capacity of `charges` on a holder of `stats`, none for a holder with no sheet (module
/// docs).
#[must_use]
pub fn capacity(charges: &ItemCharges, stats: Option<&StatSheet>) -> i64 {
    match usize::try_from(charges.capacity_stat) {
        #[allow(clippy::cast_possible_truncation)]
        Ok(stat) => stats.map_or(0, |stats| stats.value(stat).floor() as i64),
        Err(_) => charges.capacity,
    }
}

/// The count an item of `capacity` shows of a `pool` (module docs).
#[must_use]
pub fn shown(pool: f32, capacity: i64) -> i64 {
    #[allow(clippy::cast_possible_truncation)]
    (pool.trunc() as i64).clamp(0, capacity.max(0))
}

/// Sets each self-cast `rows` names to its row's cooldown, `data/tuning.yaml`'s
/// `flask.use_cooldowns` (module docs), logging the trial and the file's value once.
///
/// # Errors
///
/// [`WorldError::InvalidContent`] for a row that names no self-cast of `abilities`.
pub fn use_cooldowns(
    abilities: &mut AbilityUses,
    rows: &BTreeMap<String, f64>,
) -> Result<(), WorldError> {
    for (path, &seconds) in rows {
        let Some(official) = abilities.set_cooldown(path, seconds) else {
            return Err(WorldError::InvalidContent(format!(
                "data/tuning.yaml's flask.use_cooldowns names {path}, which is no self-cast"
            )));
        };
        info!(
            vial = %path,
            trial_s = seconds,
            official_s = official,
            "a flask's use cooldown from data/tuning.yaml, a trial"
        );
    }
    Ok(())
}

impl Sim {
    /// The count `holder`'s item at `path` shows (module docs), `None` for an item whose use
    /// consumes no charges.
    pub(crate) fn charges_shown(&self, holder: EntityId, path: &str) -> Option<i64> {
        let item = self.content.abilities.get(path)?;
        let charges = item.charges.as_ref().filter(|_| item.consumes_charges())?;
        let fuel = u32::try_from(charges.fuel).ok()?;
        let stats = self.player_of(holder).map(|(_, player)| &player.stats);
        let pool = self.fuel.amount(holder, fuel);
        Some(shown(pool, capacity(charges, stats)))
    }

    /// The pool type and the capacity of `holder`'s item at `path`, when it holds charges.
    fn pool_of(&self, holder: EntityId, path: &str) -> Option<(u32, i64)> {
        let charges = self.content.abilities.get(path)?.charges.as_ref()?;
        let stats = self.player_of(holder).map(|(_, player)| &player.stats);
        Some((u32::try_from(charges.fuel).ok()?, capacity(charges, stats)))
    }

    /// The pool `holder`'s first bar item whose use consumes charges draws on, with its type.
    fn charged_pool(&self, holder: EntityId) -> Option<u32> {
        let (_, player) = self.player_of(holder)?;
        let abilities = &self.content.abilities;
        let bar = player.bar.iter().filter_map(|path| abilities.get(path));
        let item = bar.into_iter().find(|item| item.consumes_charges())?;
        u32::try_from(item.charges.as_ref()?.fuel).ok()
    }

    /// The pools the items of `bar` whose use consumes charges draw on, each set to `stored`, else
    /// to its item's capacity, telling nobody (module docs).
    fn seed_charges(&mut self, holder: EntityId, bar: &[String], stored: Option<i64>) {
        let content = Arc::clone(&self.content);
        let charged = bar.iter().filter_map(|path| content.abilities.get(path));
        for item in charged.filter(|item| item.consumes_charges()) {
            let Some((fuel, full)) = self.pool_of(holder, &item.path) else {
                continue;
            };
            let Some(max) = self.content.fuels.get(fuel).map(|def| def.max) else {
                continue;
            };
            #[allow(clippy::cast_precision_loss)]
            let amount = stored.unwrap_or(full) as f32;
            self.fuel.seed(holder, fuel, amount.clamp(0.0, max));
        }
    }

    /// A refused use of `holder`'s item at `path` at `now` (module docs): its pool's call that
    /// changed nothing, every player present told; nothing for an item whose use consumes no
    /// charges.
    pub(crate) fn unconsumed(
        &mut self,
        holder: EntityId,
        path: &str,
        now: Instant,
    ) -> Vec<Outgoing> {
        let item = self.content.abilities.get(path);
        if !item.is_some_and(|item| item.consumes_charges()) {
            return Vec::new();
        }
        let Some((fuel, _)) = self.pool_of(holder, path) else {
            return Vec::new();
        };
        let amount = self.fuel.amount(holder, fuel);
        self.set_fuel(holder, fuel, amount, now)
    }

    /// `holder`'s use of `refiller` at `now` (module docs): what its pools' and its health's
    /// changes tell whom.
    fn refill(&mut self, holder: EntityId, refiller: &Refiller, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let Some((_, player)) = self.player_of(holder) else {
            return Vec::new();
        };
        let fills = |slot: &Option<i64>| slot.is_some_and(|t| refiller.slot_types.contains(&t));
        let items: Vec<String> = (player.bar.iter())
            .filter_map(|path| content.abilities.get(path))
            .filter(|item| item.charges.is_some() && fills(&item.slot_type))
            .map(|item| item.path.clone())
            .collect();
        let mut events = Vec::new();
        for path in items {
            if let Some((fuel, full)) = self.pool_of(holder, &path) {
                #[allow(clippy::cast_precision_loss)]
                events.extend(self.set_fuel(holder, fuel, full as f32, now));
            }
        }
        if refiller.health || refiller.energy {
            let share = |fills: bool| if fills { 1.0 } else { 0.0 };
            let heal = HealingParameters {
                health_share: share(refiller.health),
                energy_share: share(refiller.energy),
                ..HealingParameters::default()
            };
            events.extend(self.heal(holder, holder, &heal, now));
        }
        events
    }

    /// One consume of `holder`'s item at `path` at `now` (module docs), `depth` deep in the apply
    /// that consumed: its pool's change, then what the holder's listeners apply
    /// ([`Sim::hear_consume`]), in `out`; false when it consumed nothing, an item at none or one
    /// whose use consumes no charges. It is the one place a charge goes, Q's and a 0x234's alike.
    pub(crate) fn consume(
        &mut self,
        holder: EntityId,
        path: &str,
        now: Instant,
        depth: u8,
        out: &mut Application,
    ) -> bool {
        let content = Arc::clone(&self.content);
        let Some(item) = (content.abilities.get(path)).filter(|item| item.consumes_charges())
        else {
            return false;
        };
        let (Some(shown), Some(charges)) = (self.charges_shown(holder, path), &item.charges) else {
            return false;
        };
        let Ok(fuel) = u32::try_from(charges.fuel) else {
            return false;
        };
        if shown < 1 {
            trace!(%holder, "a consume of an item at none; nothing consumed");
            return false;
        }
        #[allow(clippy::cast_precision_loss)]
        let left = (shown - 1) as f32;
        out.events.extend(self.set_fuel(holder, fuel, left, now));
        self.hear_consume(holder, path, now, depth, out);
        true
    }

    /// Q's consume of `holder`'s item at `path` at `now`, in no apply ([`Sim::consume`]): what it
    /// tells, the start hits its listeners' damage over time lands, and the spawns they ask for.
    pub(crate) fn consume_alone(&mut self, holder: EntityId, path: &str, now: Instant) -> Landed {
        let mut consumed = Application::default();
        self.consume(holder, path, now, 0, &mut consumed);
        let mut landed = Landed {
            events: consumed.events,
            spawns: consumed.spawns,
        };
        landed.extend(self.land_effect_hits(now));
        landed
    }
}

impl Registry {
    /// Sets, at the join of `session`'s player, the pools that the items of its `bar` whose use
    /// consumes charges draw on, telling nobody (its entity shows them): each to `stored`, the
    /// count the host kept at its last leave, else to its item's capacity (module docs). The
    /// host calls it before the others are shown the player.
    pub fn seed_charges(&mut self, session: SessionId, bar: &[String], stored: Option<i64>) {
        let Ok(instance) = self.located_mut(session) else {
            return;
        };
        if let Some(holder) = instance.player_state(session).map(|player| player.entity) {
            instance.sim.seed_charges(holder, bar, stored);
        }
    }

    /// What the host keeps at `session`'s player's leave: the pool its first bar item whose use
    /// consumes charges draws on, a whole number; `None` without such an item or its pool.
    #[must_use]
    pub fn kept_charges(&self, session: SessionId) -> Option<i64> {
        let (_, instance) = self.located(session).ok()?;
        let holder = instance.player_state(session)?.entity;
        let fuel = instance.sim.charged_pool(holder)?;
        let (_, pool) = instance
            .sim
            .fuel
            .of(holder)
            .find(|(kind, _)| *kind == fuel)?;
        #[allow(clippy::cast_possible_truncation)]
        Some(pool.amount.trunc() as i64)
    }

    /// `session`'s player's use at `now` of a refiller, the Rejuvenation Station's 0x176 (module
    /// docs): what it tells whom; nothing for a player in no world.
    pub fn refill(
        &mut self,
        session: SessionId,
        refiller: &Refiller,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        let Some(holder) = instance.player_state(session).map(|player| player.entity) else {
            return Vec::new();
        };
        instance.sim.refill(holder, refiller, now)
    }

    /// At a class switch of `session`'s player, after its cooldowns and its wear
    /// ([`Registry::switch_cooldowns`], [`Registry::switch_wear`]): the worn lists of its items at
    /// [`FLASK_SLOT_TYPES`] go on again at `now` (module docs), the cooldowns they start told
    /// with the switch's empty strings (FACT `FUN_14065c2a0`).
    pub fn refit_flask(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        let content = Arc::clone(instance.content());
        let flask = |on: &Worn| in_flask(&content.abilities, &on.path);
        let mut events = instance.put_on_worn(session, flask, true, now);
        if let Some(player) = instance.player_mut(session) {
            player.cooldowns_mut().clear_strings();
        }
        for out in &mut events {
            if let WorldEvent::CooldownStarted { started, .. } = &mut out.event {
                started.cooldown.vfx.clear();
                started.cooldown.sound.clear();
            }
        }
        events
    }
}

#[cfg(test)]
mod tests;

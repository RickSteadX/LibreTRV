//! Fuel pools, the counters some abilities fill and spend, the neon ninja's shurikens first (the
//! ninja design's section 2). Only the authority writes a pool (FACT), so `Fuel` is troved's
//! copy, one per instance, by holder and fuel type, with the exe's rules over the install's
//! definitions ([`trove_content::tables::FuelDefs`]):
//!
//! | Call | Rule | FACT |
//! |---|---|---|
//! | add | min(old + n, max), its time always written | `FUN_1406db9a0` |
//! | spend | −1 resets to 0; any other n max(old − n, 0); its time written when the amount changed | `FUN_1406dbbc0`, `FUN_1406dbb10` |
//! | a 0x20C's start | an amount below 0 spends its negation, any other adds | `FUN_1406de0e0` |
//! | a hit's landing on a mob or a player | its dealer's pool adds f17's type by f15, or spends by one below 0 ([`trove_content::tables::DamageInfo::fuel_gain`]) | OBSERVED, the meaning INFERRED; the spend `FUN_1406dc000` |
//! | a shot | its shooter's spends f15's type by f16 after its bullet ([`trove_content::tables::Shooter::fuel_spend`]) | `FUN_14078d6f0` |
//! | the tick | above 0: mode 1 spends rate × dt, mode 2 resets once rate seconds passed since the last change | `FUN_1406dc2f0` |
//! | a class switch | resets each type whose definition's f4 holds 1 | `FUN_1406469c0` |
//! | a class switch | drops each pool of the 0x1CC f1 map without that 1, told by no event ([`WorldEvent::FuelDropped`]) | OBSERVED 3 of 3 for type 4, the other types INFERRED (the knight design's D5) |
//!
//! Every other call tells every player present ([`WorldEvent::FuelChanged`]), one that changed
//! nothing too (FACT `FUN_1406dc030`, mode 3; OBSERVED 3 to 3, and 0 to 0 at every switch), and
//! then its holder's fuel tiers follow it ([`crate::effects`]), as they follow a drop, their spawns
//! made at the next tick (ours: a pool changes where no blocks are at hand). A death keeps the
//! pools, nothing saves them, and they go with their holder (ours, the design's D2 and D3).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use trove_content::tables::FuelMode;

use crate::effects::{MAX_DEPTH, SpawnRequest};
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::instance::Sim;

/// One pool.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pool {
    /// Its amount.
    pub amount: f32,
    /// When a call last wrote its time.
    pub changed: Option<Instant>,
}

/// An instance's pools (module docs).
#[derive(Debug, Default)]
pub(crate) struct Fuel {
    pools: BTreeMap<(EntityId, u32), Pool>,
    ticked: Option<Instant>,
    /// How many tiers' changes of a pool are being followed within each other.
    following: u8,
    /// The spawns the tiers' effects asked for, which the tick makes (module docs).
    pub(crate) spawns: Vec<SpawnRequest>,
}

impl Fuel {
    /// `entity`'s pools, by rising type.
    pub(crate) fn of(&self, entity: EntityId) -> impl Iterator<Item = (u32, Pool)> + '_ {
        let held = self.pools.range((entity, 0)..=(entity, u32::MAX));
        held.map(|(&(_, kind), &pool)| (kind, pool))
    }

    /// The amount of `entity`'s pool of `kind`, 0 when it has none.
    pub(crate) fn amount(&self, entity: EntityId, kind: u32) -> f32 {
        self.pools
            .get(&(entity, kind))
            .map_or(0.0, |pool| pool.amount)
    }

    /// Sets `entity`'s pool of `kind`, made at 0 when missing, to `rule` of its amount; its time
    /// when `always` or when the amount changed.
    fn write(
        &mut self,
        (entity, kind): (EntityId, u32),
        now: Instant,
        always: bool,
        rule: impl FnOnce(f32) -> f32,
    ) -> WorldEvent {
        let pool = self.pools.entry((entity, kind)).or_default();
        let old = pool.amount;
        pool.amount = rule(old);
        #[allow(clippy::float_cmp)]
        let at = (always || pool.amount != old).then_some(now);
        pool.changed = at.or(pool.changed);
        let new = pool.amount;
        WorldEvent::FuelChanged {
            entity,
            kind,
            old,
            new,
            at,
        }
    }

    fn spend(&mut self, pool: (EntityId, u32), n: f32, now: Instant) -> WorldEvent {
        #[allow(clippy::float_cmp)]
        let reset = n == -1.0;
        self.write(pool, now, false, |old| {
            if reset { 0.0 } else { (old - n).max(0.0) }
        })
    }
}

impl Sim {
    /// Tells every player present of `event`, a pool's change, then has its holder's fuel tiers
    /// follow it (module docs), as deep as [`MAX_DEPTH`] within each other (ours: content that
    /// loops).
    fn tell_fuel(&mut self, event: &WorldEvent, now: Instant) -> Vec<Outgoing> {
        let mut events = self.to_all(event);
        let change = match *event {
            WorldEvent::FuelChanged {
                entity,
                kind,
                old,
                new,
                ..
            } => Some(((entity, kind), (old, new))),
            WorldEvent::FuelDropped { entity, kind, old } => Some(((entity, kind), (old, 0.0))),
            _ => None,
        };
        if let Some((pool, change)) = change
            && self.fuel.following < MAX_DEPTH
        {
            self.fuel.following += 1;
            events.extend(self.follow_tiers(pool, change, now));
            self.fuel.following -= 1;
        }
        events
    }

    /// A 0x20C's start on `holder`, or a hit's gain for it (module docs); nothing for a type with
    /// no definition.
    pub(crate) fn change_fuel(
        &mut self,
        holder: EntityId,
        kind: u32,
        amount: f32,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(max) = self.content.fuels.get(kind).map(|def| def.max) else {
            return Vec::new();
        };
        let event = if amount < 0.0 {
            self.fuel.spend((holder, kind), -amount, now)
        } else {
            let add = |old: f32| (old + amount).min(max);
            self.fuel.write((holder, kind), now, true, add)
        };
        self.tell_fuel(&event, now)
    }

    /// A shot's spend of `n` of `holder`'s pool of `kind` (module docs); nothing for a type with
    /// no definition.
    pub(crate) fn spend_fuel(
        &mut self,
        holder: EntityId,
        (kind, n): (u32, f32),
        now: Instant,
    ) -> Vec<Outgoing> {
        if self.content.fuels.get(kind).is_none() {
            return Vec::new();
        }
        let event = self.fuel.spend((holder, kind), n, now);
        self.tell_fuel(&event, now)
    }

    /// A class switch's resets of `holder`'s pools, then its drops (module docs), by rising type.
    pub(crate) fn switch_fuel(&mut self, holder: EntityId, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let reset = content
            .fuels
            .iter()
            .filter(|(_, def)| def.resets_at_switch());
        let mut told: Vec<WorldEvent> = reset
            .map(|(kind, _)| self.fuel.spend((holder, kind), -1.0, now))
            .collect();
        let dropped = |kind: &u32| {
            let def = content.fuels.get(*kind);
            def.is_some_and(|def| !def.resets_at_switch() && def.map() == 1)
        };
        let drops: Vec<u32> = self.fuel.of(holder).map(|(kind, _)| kind).collect();
        // A dropped pool goes: the official map keeps its key at the defaults, named at no later
        // switch (OBSERVED, golden `s1`).
        for kind in drops.into_iter().filter(dropped) {
            if let Some(pool) = self.fuel.pools.remove(&(holder, kind)) {
                told.push(WorldEvent::FuelDropped {
                    entity: holder,
                    kind,
                    old: pool.amount,
                });
            }
        }
        let mut events = Vec::new();
        for event in &told {
            events.extend(self.tell_fuel(event, now));
        }
        events
    }

    /// The pools' own changes at the tick (module docs); a holder's that went go with it.
    pub(crate) fn tick_fuel(&mut self, now: Instant) -> Vec<Outgoing> {
        let holders = &self.ents.holder;
        self.fuel
            .pools
            .retain(|(holder, _), _| holders.contains_key(holder));
        let since = self.fuel.ticked.replace(now);
        let dt = since.map_or(0.0, |then| {
            now.saturating_duration_since(then).as_secs_f32()
        });
        let content = Arc::clone(&self.content);
        let due: Vec<((EntityId, u32), f32)> = (self.fuel.pools.iter())
            .filter(|(_, pool)| pool.amount > 0.0)
            .filter_map(|(&key, pool)| {
                let def = content.fuels.get(key.1)?;
                let quiet = Duration::try_from_secs_f32(def.rate).ok();
                let over = quiet.and_then(|quiet| pool.changed?.checked_add(quiet));
                match def.mode {
                    FuelMode::Drain => Some((key, def.rate * dt)),
                    FuelMode::Reset if over.is_some_and(|over| over < now) => Some((key, -1.0)),
                    _ => None,
                }
            })
            .collect();
        let mut events = Vec::new();
        for (key, n) in due {
            let event = self.fuel.spend(key, n, now);
            events.extend(self.tell_fuel(&event, now));
        }
        events
    }
}

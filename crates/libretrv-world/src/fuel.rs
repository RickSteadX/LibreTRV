//! Fuel pools, the counters some abilities fill and spend, the neon ninja's shurikens first. Only
//! the authority writes a pool (FACT), so `Fuel` is trvd's copy, one per instance, by holder and
//! fuel type, with the exe's rules over the install's definitions
//! ([`libretrv_content::tables::FuelDefs`]). The rules (FACT but where marked):
//! - add, min(old + n, max), `FUN_1406db9a0`; spend, −1 to 0, else max(old − n, 0),
//!   `FUN_1406dbbc0`, `FUN_1406dbb10`; a 0x20C's start `FUN_1406de0e0`; a 0x260's start
//!   `FUN_1405f2f70`.
//! - A hit's landing adds f17's type by f15 to its dealer's pool
//!   ([`libretrv_content::tables::DamageInfo::fuel_gain`]; OBSERVED, the meaning INFERRED; the spend
//!   `FUN_1406dc000`); a shot spends f15's type by f16
//!   ([`libretrv_content::tables::Shooter::fuel_spend`], `FUN_14078d6f0`).
//! - The tick: mode 1 spends rate × dt, mode 2 resets after rate seconds, `FUN_1406dc2f0`; a class
//!   switch resets the types of f4 1, `FUN_1406469c0`, and drops the 0x1CC f1 pools without it
//!   ([`WorldEvent::FuelDropped`]; OBSERVED 3 of 3 for type 4, the others INFERRED).
//! - A minion's 0x20E follows its own pool from its birth (FACT `FUN_1406e0480`, `FUN_1406e01a0`;
//!   OBSERVED the golem's birth holding its first upgrade's mod), a MaxHealth rise raising its
//!   health (INFERRED).
//! - Every other call tells every player present ([`WorldEvent::FuelChanged`]), one that changed
//!   nothing too (FACT `FUN_1406dc030`, mode 3; OBSERVED 3 to 3, and 0 to 0 at every switch), then
//!   its holder's fuel tiers follow it ([`crate::effects`]). Nothing here saves the pools;
//!   trvd keeps the flask's ([`crate::flask`]).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::FuelMode;

use crate::ability_entities::ACTION_TIME_MOD;
use crate::effects::{MAX_DEPTH, SpawnRequest, Via};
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
    /// Whether it holds no pool and no spawn waits.
    pub(crate) fn is_empty(&self) -> bool {
        self.pools.is_empty() && self.spawns.is_empty()
    }

    /// `entity`'s pools, by rising type.
    pub(crate) fn of(&self, entity: EntityId) -> impl Iterator<Item = (u32, Pool)> + '_ {
        let held = self.pools.range((entity, 0)..=(entity, u32::MAX));
        held.map(|(&(_, kind), &pool)| (kind, pool))
    }

    /// Whether `entity` holds any pool.
    pub(crate) fn holds(&self, entity: EntityId) -> bool {
        self.of(entity).next().is_some()
    }

    /// The amount of `entity`'s pool of `kind`, 0 when it has none.
    pub(crate) fn amount(&self, entity: EntityId, kind: u32) -> f32 {
        self.pools
            .get(&(entity, kind))
            .map_or(0.0, |pool| pool.amount)
    }

    /// Sets `entity`'s pool of `kind` to `amount` with no time, telling nobody: a pool the host
    /// kept, at a join ([`crate::flask`]), which the player's entity shows.
    pub(crate) fn seed(&mut self, entity: EntityId, kind: u32, amount: f32) {
        let pool = Pool {
            amount,
            changed: None,
        };
        self.pools.insert((entity, kind), pool);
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
            events.extend(self.upgrade(pool.0, now));
            self.fuel.following -= 1;
        }
        events
    }

    /// The upgrades of the minion `id`'s 0x20E its pool now reaches and it has not had, in file
    /// order (module docs); their effects' spawns wait for the tick.
    pub(crate) fn upgrade(&mut self, id: EntityId, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(&self.content);
        let spawned = self.ents.spawned.get(&id);
        let prefab = spawned.and_then(|spawned| content.prefabs.get(&spawned.prefab));
        let Some(upgrades) = prefab.and_then(|prefab| prefab.upgrades.as_ref()) else {
            return Vec::new();
        };
        let level = self.fuel.amount(id, upgrades.kind);
        let stats = self.ents.stats.get(&id);
        let pace = stats.map_or(1.0, |stats| stats.stat(ACTION_TIME_MOD));
        let mut events = Vec::new();
        for (index, upgrade) in upgrades.upgrades.iter().enumerate() {
            let Some(minion) = self.ents.minion.get_mut(&id) else {
                break;
            };
            if level < upgrade.level || !minion.upgraded.insert(index) {
                continue;
            }
            if let Some(time) = upgrade.action_time {
                minion.action_time = Some(time);
                if let Some(walker) = &mut minion.walker {
                    walker.act_every(Duration::try_from_secs_f32(time * pace).unwrap_or_default());
                }
            }
            let key = self.ids.next();
            self.put_mods(key, id, id, &upgrade.mods, true, &mut events);
            for path in &upgrade.effects {
                let applied = self.apply((id, id, None), path, Via::Hit, now);
                events.extend(applied.events);
                self.fuel.spawns.extend(applied.spawns);
            }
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

    /// Sets `holder`'s pool of `kind` to `amount`, at most its type's most, adding or spending the
    /// difference (FACT `FUN_1406dc270`; a flask's consume, [`crate::flask`]); nothing for a type
    /// with no definition.
    pub(crate) fn set_fuel(
        &mut self,
        holder: EntityId,
        kind: u32,
        amount: f32,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(max) = self.content.fuels.get(kind).map(|def| def.max) else {
            return Vec::new();
        };
        let event = (self.fuel).write((holder, kind), now, false, |_| amount.clamp(0.0, max));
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
        let (holders, minions) = (&self.ents.holder, &self.ents.minion);
        self.fuel
            .pools
            .retain(|(holder, _), _| holders.contains_key(holder) || minions.contains_key(holder));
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

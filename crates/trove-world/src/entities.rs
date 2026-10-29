//! An instance's entities as component stores (docs/ecs-plan.md, "Target shape"): one
//! [`Entities`] on the sim, each store a map keyed by the client's entity id, so that it iterates
//! in id order whatever the data says. A store exists only for a component that a prefab gives or
//! that a system reads across kinds. The ability entities and the mobs live here; the players, the
//! props and the allies join at E8 and E9.
//!
//! The stores, with their wire ids:
//! - `spawned`: its prefab and its birth, for everything born from a prefab;
//! - `place`, 0x2E f0 and f6: where it is and its facing as of the last tick (never dead-reckoned);
//! - `owner`, 0x0C f0: its caster, for what was cast; `flights` walks it and the cap counts it;
//! - `team`, 0x0C f1: the team an effect's or a spawn's caster shows, a mob's 2, a player's 1 until
//!   E8 ([`Entities::team`]); an ability entity's goes with its birth alone. No hostility reads it;
//! - `vitals`, 0x02 f22: health now and most; alive while above 0, and only a death tail writes 0;
//! - `stats`, 0x0E: a mob's, or what an ability entity inherited; `tags`, 0xD4: its prefab's,
//!   which CanApply reads;
//! - `holder`: it holds effects, every mob and an ability entity with 0x140;
//! - `projectile`, 0xAE and 0x2E f3: its flight; `blast`, 0xB2: whether it has hit, only when it
//!   has no projectile; `lifetime`, 0x142 f0: when it goes;
//! - `stopped`: where it rests once stopped; `told`: who was told of its birth;
//! - `body`, 0x0A f4 (the capsule), f11 and f12: what a sweep can touch of it, a mob's from its
//!   seed; players' by code until E8 (`ability_entities::sweep`);
//! - `brain`, 0x56, 0xDE and 0x6C: a mob's AI, swing, sheet, birth record and removal time.
//!
//! Four rules:
//! 1. A system that emits events walks one id list once and branches on presence.
//! 2. Mobs go by id and players by session; targets list mobs, then players, then things.
//! 3. [`Entities::spawn`] takes the ids its caller drew.
//! 4. Only `spawn` adds an entity and only [`Entities::despawn`] removes one. `despawn`
//!    destructures `Entities` with no `..`, so a new store it misses does not compile.
//!
//! The birth's kind ([`Birth`]) says which stores `spawn` may fill, and presence decides inside
//! that list. The birth's own values win over the prefab's. The effects stay in the effect store.
//! Left out: loot cubes (no prefab), placed objects, hub NPCs (replayed entries), the block world,
//! dungeon runs and spawner residents (tables, not entities).
//!
//! What stays per kind: the brain, player, prop and ally stores, coarse components of their kind
//! (E7 to E9); the tails of a hit and of the effects; the late joins' shows in their pinned order;
//! troved's birth encoders; the strike's path; registry.rs.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use trove_content::tables::Prefab;

use crate::ability_entities::sweep::Body;
use crate::ability_entities::{EntitySpawn, Flight, InheritedStats};
use crate::combat::CombatStats;
use crate::effects::{MOB_TEAM, PLAYER_TEAM};
use crate::events::{EntityId, SessionId};
use crate::instance::Vitals;
use crate::mobs::{Mind, MobSeed, MobView};

/// An instance's component stores (module docs).
#[derive(Clone, Debug, Default)]
pub(crate) struct Entities {
    pub(crate) spawned: BTreeMap<EntityId, Spawned>,
    pub(crate) place: BTreeMap<EntityId, Place>,
    pub(crate) owner: BTreeMap<EntityId, EntityId>,
    pub(crate) team: BTreeMap<EntityId, i64>,
    pub(crate) vitals: BTreeMap<EntityId, Vitals>,
    pub(crate) stats: BTreeMap<EntityId, CombatStats>,
    pub(crate) tags: BTreeMap<EntityId, Vec<String>>,
    pub(crate) holder: BTreeMap<EntityId, ()>,
    pub(crate) projectile: BTreeMap<EntityId, Flight>,
    pub(crate) blast: BTreeMap<EntityId, Blast>,
    pub(crate) lifetime: BTreeMap<EntityId, Instant>,
    pub(crate) stopped: BTreeMap<EntityId, [f32; 3]>,
    pub(crate) told: BTreeMap<EntityId, Vec<SessionId>>,
    pub(crate) body: BTreeMap<EntityId, Body>,
    pub(crate) brain: BTreeMap<EntityId, Mind>,
}

/// What an entity was born from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Spawned {
    /// Its prefab ([`trove_content::tables::prefab_key`]).
    pub(crate) prefab: String,
    /// Its birth, on the instance's clock.
    pub(crate) born: Instant,
}

/// Where an entity is, 0x2E f0 and f6.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    pub(crate) at: [f32; 3],
    /// Its facing (0 faces +z, growing towards +x), when it has one.
    pub(crate) yaw: Option<f32>,
}

/// An explosion, 0xB2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Blast {
    /// Whether it has hit.
    pub(crate) spent: bool,
}

/// What kind of birth a spawn is, which says which stores it may fill (module docs). Its caller
/// resolves what the birth carries.
pub(crate) enum Birth<'a> {
    /// An ability entity's: its prefab, the spawn asked for, the stats it inherits and the players
    /// told of it. It reads the prefab's tags, 0x140, 0xAE with its gravity, 0xB2 and 0x142, never
    /// its team, health, stats, AI, sequences or body (no sweep's target list holds an ability
    /// entity until E9). Its team goes out with its birth alone.
    Ability {
        prefab: &'a Prefab,
        spawn: &'a EntitySpawn,
        stats: Option<InheritedStats>,
        told: Vec<SessionId>,
        born: Instant,
    },
    /// A mob's: its seed (with its prefab, when it has one) and its birth record, which the
    /// caller settled and numbered. Its body is its seed's.
    Mob {
        seed: &'a MobSeed,
        view: MobView,
        born: Instant,
    },
}

/// What [`Entities::despawn`] took away.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Gone {
    /// Where it stopped, else where it was.
    pub(crate) at: [f32; 3],
    /// The players told of its birth.
    pub(crate) told: Vec<SessionId>,
    /// Whether it held effects.
    pub(crate) held: bool,
}

impl Entities {
    /// Fills the stores of the entity `id`, drawn by the caller, as `birth` says (module docs): no
    /// id drawn, no one told.
    pub(crate) fn spawn(&mut self, id: EntityId, birth: Birth<'_>) {
        match birth {
            Birth::Mob { seed, view, born } => {
                if let Some(prefab) = &seed.prefab {
                    let path = prefab.path.clone();
                    self.spawned.insert(id, Spawned { prefab: path, born });
                    if !prefab.tags.is_empty() {
                        self.tags.insert(id, prefab.tags.clone());
                    }
                }
                self.team.insert(id, MOB_TEAM);
                self.vitals.insert(id, Vitals::full(seed.max_health));
                self.stats.insert(id, seed.stats);
                self.holder.insert(id, ());
                self.body.insert(id, seed.body);
                self.brain.insert(id, Mind::new(view, seed, born));
            }
            Birth::Ability {
                prefab,
                spawn,
                stats,
                told,
                born,
            } => {
                let path = prefab.path.clone();
                self.spawned.insert(id, Spawned { prefab: path, born });
                let (at, yaw) = (spawn.position, spawn.yaw);
                self.place.insert(id, Place { at, yaw });
                self.owner.insert(id, spawn.caster);
                self.told.insert(id, told);
                if let Some(stats) = stats {
                    self.stats
                        .insert(id, CombatStats::from_values(*stats.values));
                }
                if !prefab.tags.is_empty() {
                    self.tags.insert(id, prefab.tags.clone());
                }
                if prefab.at_spawn.is_some() {
                    self.holder.insert(id, ());
                }
                if let Some(projectile) = &prefab.projectile {
                    let flight = Flight::new(prefab, projectile, spawn);
                    self.projectile.insert(id, flight);
                } else if prefab.explosion.is_some() {
                    self.blast.insert(id, Blast { spent: false });
                }
                let ends = prefab
                    .lifetime
                    .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
                    .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
                    .and_then(|lasts| born.checked_add(lasts));
                if let Some(at) = ends {
                    self.lifetime.insert(id, at);
                }
            }
        }
    }

    /// Takes the entity `id` out of every store (module docs): what it was, `None` for one that
    /// was not cast (a mob, whose removal its caller tells) or is not there.
    pub(crate) fn despawn(&mut self, id: EntityId) -> Option<Gone> {
        let Self {
            spawned,
            place,
            owner,
            team,
            vitals,
            stats,
            tags,
            holder,
            projectile,
            blast,
            lifetime,
            stopped,
            told,
            body,
            brain,
        } = self;
        let cast = owner.remove(&id).is_some();
        spawned.remove(&id);
        let last = place.remove(&id).map(|place| place.at);
        let stop = stopped.remove(&id);
        let told = told.remove(&id).unwrap_or_default();
        let held = holder.remove(&id).is_some();
        team.remove(&id);
        vitals.remove(&id);
        stats.remove(&id);
        tags.remove(&id);
        projectile.remove(&id);
        blast.remove(&id);
        lifetime.remove(&id);
        body.remove(&id);
        brain.remove(&id);
        let at = stop.or(last);
        // Every cast is placed at its birth, so no despawn tells the origin for want of a place.
        debug_assert!(!cast || at.is_some(), "{id} had no place");
        cast.then(|| Gone {
            at: at.unwrap_or_default(),
            told,
            held,
        })
    }

    /// The team an effect's or a spawn's caster `id` shows, 0x0C f1: the store's, else a
    /// player's (E8 stores it).
    pub(crate) fn team(&self, id: EntityId) -> i64 {
        self.team.get(&id).copied().unwrap_or(PLAYER_TEAM)
    }

    /// Whether `id` died: it has vitals and they are no longer above 0.
    pub(crate) fn dead(&self, id: EntityId) -> bool {
        self.vitals.get(&id).is_some_and(|vitals| !vitals.alive())
    }
}

#[cfg(test)]
mod tests;

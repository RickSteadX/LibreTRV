//! An instance's entities as component stores (docs/ecs-plan.md, "Target shape"): one
//! [`Entities`] on the sim, each store a map keyed by the client's entity id, so that it iterates
//! in id order whatever the data says. A store exists only for a component that a prefab gives or
//! that a system reads across kinds. The ability entities and the mobs live here, and the players'
//! shared components (the rest of a player is the sim's player store); props and allies join at E9.
//!
//! The stores, with their wire ids:
//! - `spawned`: its prefab and its birth, for everything born from a prefab;
//! - `place`, 0x2E f0 and f6: where it is and its facing as of the last tick (never dead-reckoned);
//! - `owner`, 0x0C f0: its caster, for what was cast; `flights` walks it and the cap counts it;
//! - `team`, 0x0C f1: the team an effect's or a spawn's caster shows, a mob's 2, a player's 1, and
//!   1 for what holds none ([`Entities::team`]). No hostility reads it;
//! - `vitals`, 0x02 f22: health now and most, a mob's or a player's; alive while above 0, and only
//!   a death tail writes 0;
//! - `stats`, 0x0E: a mob's, or what an ability entity inherited; `tags`, 0xD4: its prefab's,
//!   which CanApply reads;
//! - `holder`: it holds effects, every mob and player and an ability entity with 0x140;
//! - `projectile`, 0xAE and 0x2E f3: its flight; `blast`, 0xB2: whether it has hit, only when it
//!   has no projectile; `lifetime`, 0x142 f0: when it goes;
//! - `stopped`: where it rests once stopped; `told`: who was told of its birth;
//! - `body`, 0x0A f4 (the capsule), f11 and f12: what a sweep can touch of it, a mob's from its
//!   seed, a player's [`Body::PLAYER`];
//! - `brain`, 0x56, 0xDE and 0x6C: a mob's AI, swing, sheet, birth record and removal time;
//! - `session`: a player's session, its key in the sim's player store.
//!
//! Four rules:
//! 1. A system that emits events walks one id list once and branches on presence.
//! 2. Mobs go by id and players by session; targets list mobs, then players, then things.
//! 3. [`Entities::spawn`] takes the ids its caller drew.
//! 4. Only `spawn` adds an entity and only [`Entities::despawn`] removes one. `despawn`
//!    destructures `Entities` with no `..`, so a new store it misses does not compile.
//!
//! The birth's kind ([`Birth`]) says which stores `spawn` may fill, and presence decides inside
//! that list. The birth's own values win over the prefab's. Left out: the effects (the effect
//! store), loot cubes (no prefab), placed objects, hub NPCs (replayed entries), the block world,
//! dungeon runs and spawner residents (tables, not entities).
//!
//! What stays per kind: the brain, player, prop and ally stores, coarse components of their kind
//! (E7 to E9); the tails of a hit and of the effects; the late joins' shows in their pinned order;
//! troved's birth encoders; the strike's path; registry.rs.

use std::collections::BTreeMap;
use std::time::Instant;

use trove_content::tables::Prefab;

use crate::ability_entities::sweep::Body;
use crate::ability_entities::{Blast, EntitySpawn, Flight, InheritedStats, life_end};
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
    pub(crate) session: BTreeMap<EntityId, SessionId>,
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

/// What kind of birth a spawn is, which says which stores it may fill (module docs). Its caller
/// resolves what the birth carries.
pub(crate) enum Birth<'a> {
    /// An ability entity's: its prefab, the spawn asked for, the stats it inherits and the players
    /// told of it. It reads the prefab's tags, 0x140, 0xAE with its gravity, 0xB2 and 0x142, never
    /// its team (which goes out with its birth alone), health, stats, AI, sequences or body.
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
    /// A player's: its session and its vitals as it arrives; the rest of it is the sim's player
    /// store's, keyed by session (`instance::Sim::add_player`).
    Player { session: SessionId, vitals: Vitals },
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
            Birth::Player { session, vitals } => {
                self.session.insert(id, session);
                self.team.insert(id, PLAYER_TEAM);
                self.vitals.insert(id, vitals);
                self.holder.insert(id, ());
                self.body.insert(id, Body::PLAYER);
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
                let inherited = stats.map(|stats| (id, CombatStats::from_values(*stats.values)));
                self.stats.extend(inherited);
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
                if let Some(at) = life_end(prefab, born) {
                    self.lifetime.insert(id, at);
                }
            }
        }
    }

    /// Takes the entity `id` out of every store (module docs): what it was, `None` for one that
    /// was not cast (a mob or a player, whose removal its caller tells) or is not there.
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
            session,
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
        session.remove(&id);
        let at = stop.or(last);
        // Every cast is placed at its birth, so no despawn tells the origin for want of a place.
        debug_assert!(!cast || at.is_some(), "{id} had no place");
        cast.then(|| Gone {
            at: at.unwrap_or_default(),
            told,
            held,
        })
    }

    /// The team caster `id` shows, 0x0C f1: the store's, else 1 (an ability entity, one gone).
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

//! An instance's entities as component stores: one [`Entities`] on the sim, each store a map
//! keyed by the client's entity id, so that it iterates in id order whatever the data says. A
//! store exists only for a component that a prefab gives or that a system reads across kinds. The
//! ability entities, the mobs, the dungeon props, the allies and the players' shared components
//! live here (the rest of a player is the sim's player store).
//! A `removal` replaces a `lifetime` (FACT `FUN_1406ed7f0`: one time, which each 0x220 sets anew).
//!
//! Four rules:
//! 1. A system that emits events walks one id list once and branches on presence.
//! 2. Mobs go by id and players by session; targets list mobs, then players, then minions, then
//!    things.
//! 3. [`Entities::spawn`] takes the ids its caller drew.
//! 4. Only `spawn` adds an entity and only [`Entities::despawn`] removes one. `despawn`
//!    destructures `Entities` with no `..`, so a new store it misses does not compile.

use std::collections::BTreeMap;
use std::time::Instant;

use libretrv_content::tables::{HitClamp, SlotHide};

use crate::ability_entities::sweep::Body;
use crate::ability_entities::{Blast, Fall, Flight, Minion};
use crate::allies::Follow;
use crate::combat::CombatStats;
use crate::dungeon_runs::RunProp;
use crate::effects::{NO_CASTER, PLAYER_TEAM};
use crate::events::{EntityId, SessionId, WorldEvent};
use crate::instance::Vitals;
use crate::mobs::Mind;
use crate::mobs::parts::Parts;

mod spawn;
pub(crate) use spawn::Birth;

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
    pub(crate) removal: BTreeMap<EntityId, Instant>,
    pub(crate) fall: BTreeMap<EntityId, Fall>,
    pub(crate) pulsed: BTreeMap<EntityId, Instant>,
    pub(crate) stopped: BTreeMap<EntityId, [f32; 3]>,
    pub(crate) told: BTreeMap<EntityId, Vec<SessionId>>,
    pub(crate) body: BTreeMap<EntityId, Body>,
    pub(crate) brain: BTreeMap<EntityId, Mind>,
    pub(crate) minion: BTreeMap<EntityId, Minion>,
    pub(crate) parts: BTreeMap<EntityId, Parts>,
    pub(crate) session: BTreeMap<EntityId, SessionId>,
    pub(crate) prop: BTreeMap<EntityId, RunProp>,
    /// A delve device's record beside its prop entry ([`crate::delves::devices`]): its kind,
    /// prefab, tier and state.
    pub(crate) device: BTreeMap<EntityId, crate::delves::devices::DelveDevice>,
    pub(crate) ally: BTreeMap<EntityId, Follow>,
    pub(crate) marker: BTreeMap<EntityId, Marked>,
    pub(crate) sided: BTreeMap<EntityId, Option<HitClamp>>,
    /// An ability entity's 0x216 that hides, and whose flags it sets (its owner's or its own).
    pub(crate) hide: BTreeMap<EntityId, (EntityId, SlotHide)>,
    /// A standing cast of a mob's chain, its birth as told, which a player shown the mob after
    /// it is shown too (`crate::instance::sight`).
    pub(crate) birth: BTreeMap<EntityId, WorldEvent>,
    /// A form launcher's bullet's marker where it will land, which goes with it
    /// ([`crate::conveyance_forms`]).
    pub(crate) landing: BTreeMap<EntityId, EntityId>,
    /// A cave critter's care ([`crate::geode::care`]).
    pub(crate) critter_care: BTreeMap<EntityId, crate::geode::care::CritterCare>,
    /// A cave blastflower's fuse ([`crate::geode::flowers`]).
    pub(crate) flower_fuse: BTreeMap<EntityId, crate::geode::flowers::FlowerFuse>,
    /// A companion's follower NPC in a cave ([`crate::geode::companion`]).
    pub(crate) companion_follower: BTreeMap<EntityId, crate::geode::companion::Follower>,
    /// A Thumper totem ([`crate::geode::reveal`]).
    pub(crate) reveal_totem: BTreeMap<EntityId, crate::geode::reveal::Totem>,
}

/// What a stationary target goes with: the woken dungeon at this origin, or this mob.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Marked {
    Run([i32; 3]),
    Mob(EntityId),
}

/// What an entity was born from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Spawned {
    /// Its prefab ([`libretrv_content::tables::prefab_key`]).
    pub(crate) prefab: String,
    /// Its birth, on the instance's clock.
    pub(crate) born: Instant,
    /// Whether a trap cell spawned it, whose hits are a trap's ([`crate::traps`]).
    pub(crate) trap: bool,
    /// The collision mask its spawner set, `None` for its prefab's.
    pub(crate) mask: Option<i64>,
    /// Whose chain it is of, stamped at its birth ([`Entities::chain_of`]).
    pub(crate) chain: Chain,
    /// The player or mob that roots its chain, its caster's root at its birth (itself for a
    /// mob), which the removal of an entity between them leaves as it is
    /// ([`crate::ability_entities::root_of`]).
    pub(crate) root: EntityId,
    /// The entity it came from, its 0x0C f2, which its impact names too
    /// (`crate::ability_entities`).
    pub(crate) parent: Option<EntityId>,
}

impl Spawned {
    /// Whether a mob's chain cast it ([`Chain::Mob`]).
    pub(crate) fn mob(&self) -> bool {
        self.chain == Chain::Mob
    }
}

/// Whose chain a spawned entity is of, which says whose its hits and its wear are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Chain {
    /// A player's, or no one's: its wear is its root player's, with stat 14.
    Player,
    /// A mob's, but for a mob's bullet: its hits are that mob's while it is in the world, and
    /// none after, and it wears by its f31 alone (`crate::ability_entities`).
    Mob,
    /// A player's minion, or what one's chain cast: it wears and converts no block (ours;
    /// no capture holds a summon's block hit).
    Summon,
}

/// Where an entity is, 0x2E f0 and f6.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    pub(crate) at: [f32; 3],
    /// Its facing (0 faces +z, growing towards +x), when it has one.
    pub(crate) yaw: Option<f32>,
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
    /// Its 0x216's hide, with whose flags it set.
    pub(crate) hide: Option<(EntityId, SlotHide)>,
    /// The marker of where it would land, which goes with it.
    pub(crate) landing: Option<EntityId>,
}

impl Entities {
    /// Takes the entity `id` out of every store (module docs): what it was, `None` for one that
    /// was not cast (a mob, a player, a prop or an ally, whose removal its caller tells) or is not
    /// there.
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
            removal,
            fall,
            pulsed,
            stopped,
            told,
            body,
            brain,
            minion,
            parts,
            session,
            prop,
            device,
            ally,
            marker,
            sided,
            hide,
            birth,
            landing,
            critter_care,
            flower_fuse,
            companion_follower,
            reveal_totem,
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
        removal.remove(&id);
        fall.remove(&id);
        pulsed.remove(&id);
        body.remove(&id);
        brain.remove(&id);
        minion.remove(&id);
        parts.remove(&id);
        session.remove(&id);
        prop.remove(&id);
        device.remove(&id);
        ally.remove(&id);
        marker.remove(&id);
        sided.remove(&id);
        birth.remove(&id);
        critter_care.remove(&id);
        flower_fuse.remove(&id);
        companion_follower.remove(&id);
        reveal_totem.remove(&id);
        let hide = hide.remove(&id);
        let landing = landing.remove(&id);
        let at = stop.or(last);
        // Every cast is placed at its birth, so no despawn tells the origin for want of a place.
        debug_assert!(!cast || at.is_some(), "{id} had no place");
        cast.then(|| Gone {
            at: at.unwrap_or_default(),
            told,
            held,
            hide,
            landing,
        })
    }

    /// When `id` goes (module docs): its `removal` where one is set, else its `lifetime`.
    pub(crate) fn end(&self, id: EntityId) -> Option<Instant> {
        self.removal
            .get(&id)
            .or_else(|| self.lifetime.get(&id))
            .copied()
    }

    /// Has `id` go at `at`, or at its end where that comes first: a death's, an absorb's or an
    /// unhook's removal.
    pub(crate) fn remove_by(&mut self, id: EntityId, at: Instant) {
        let at = self.end(id).map_or(at, |end| end.min(at));
        self.removal.insert(id, at);
    }

    /// The team caster `id` shows, 0x0C f1: 0 for no caster ([`NO_CASTER`]), the store's, else 1
    /// (an ability entity, one gone).
    pub(crate) fn team(&self, id: EntityId) -> i64 {
        if id == NO_CASTER {
            return 0;
        }
        self.team.get(&id).copied().unwrap_or(PLAYER_TEAM)
    }

    /// Whether `id` is a creature on the players' side, 0x0C f1 [`PLAYER_TEAM`]: a delve's NPC
    /// ([`crate::mobs::MobSeed::team`]; FACT its prefab's team, every `npc/delve` NPC's). No hit
    /// lands on it and no chain counts it a foe (`Sim::landing`, `Sim::hostile`).
    pub(crate) fn players_side(&self, id: EntityId) -> bool {
        self.brain.contains_key(&id) && self.team.get(&id) == Some(&PLAYER_TEAM)
    }

    /// Whether `id` died: it has vitals and they are no longer above 0.
    pub(crate) fn dead(&self, id: EntityId) -> bool {
        self.vitals.get(&id).is_some_and(|vitals| !vitals.alive())
    }
}

#[cfg(test)]
mod tests;

//! Allies: the pet a player chose, which follows it about (docs/gear-plan.md step 15,
//! docs/research/gear-items.md section 6.3).
//!
//! The host chooses a player's ally (troved: the collections window's `Equip (3, key)`) and names
//! its NPC prefab, `collections/pet/<name>_npc` (FACT, the ally collectable's 0x9A field 0);
//! [`crate::Registry::set_ally`] brings it into being beside its player, under a new id, and every
//! player of the world is told ([`WorldEvent::AllySpawned`]). A new choice, or none, takes the old
//! one away ([`WorldEvent::AllyGone`]), and so does its player's leaving the world, the ally
//! taken where it stood at the world's last tick.
//!
//! OBSERVED in S1 (147 ally NPCs): the official server moved allies as it moved mobs, with
//! `SetVelocity`, `SetRotationLocal` and transform updates, and their team 0x0C named their
//! player. How it moved them is not in a capture: the follow here is ours with the PS4 stub's
//! numbers (STUB: about `follow_speed` blocks a second, keeping 1 to 4 blocks away;
//! data/tuning.yaml's `allies`). At each tick ([`crate::Registry::tick`]) an ally farther than
//! `start_after` from its player sets off towards it at `follow_speed` on the ground plane at its
//! player's height, turns when its player moved off its line, stops within `keep_near`, and one
//! farther than `catch_up` (a teleport, a fast mount) is put back beside it at once; each start,
//! turn and stop is a [`WorldEvent::AllyMoved`] to every player present. Allies never fight or
//! get hit: they follow and give their stats (the owner, 2026-10-30).
//!
//! An ally lives on its instance's component stores (`entities.rs`, the ally birth): its place,
//! where its leg began and its facing; its team, its NPC prefab's, else the players' 1; and its
//! follow state (`Follow`), its NPC prefab and its leg's velocity and start, from which it is
//! dead-reckoned. Its player's entry names it, so allies follow in their players' session order.
//! It holds no owner entry, birth record, vitals, holder or body: it is never flown, capped, hit
//! or given effects.

use std::f32::consts::{PI, TAU};
use std::time::Instant;

use crate::entities::{Birth, Place};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::Sim;

/// An ally as the players see it.
#[derive(Clone, Debug, PartialEq)]
pub struct AllyView {
    /// The ally's entity.
    pub ally: EntityId,
    /// Its player's entity, its owner (0x0C).
    pub owner: EntityId,
    /// Its NPC prefab, below `prefabs/` without the extension.
    pub npc: String,
    /// Where it is now.
    pub position: [f32; 3],
    /// Its velocity now.
    pub velocity: [f32; 3],
    /// The way it faces, a yaw in radians (0 faces +z, growing towards +x).
    pub yaw: f32,
}

/// An ally's follow state, its ally store entry (module docs): its leg began at its place.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Follow {
    /// Its NPC prefab, below `prefabs/` without the extension.
    pub(crate) npc: String,
    /// Its velocity on its leg.
    pub(crate) velocity: [f32; 3],
    /// When its leg began.
    pub(crate) since: Instant,
}

impl Follow {
    /// Where it is at `now`, its leg having begun at `from`.
    pub(crate) fn at(&self, from: [f32; 3], now: Instant) -> [f32; 3] {
        let dt = now.saturating_duration_since(self.since).as_secs_f32();
        let [x, y, z] = from;
        let [vx, vy, vz] = self.velocity;
        [x + vx * dt, y + vy * dt, z + vz * dt]
    }

    /// Whether it is on a leg.
    pub(crate) fn moving(&self) -> bool {
        self.velocity != [0.0; 3]
    }

    /// Sets off, turns or stops at `now` with `velocity`, from where it is (or from `from`): its
    /// new leg begins at `place`.
    pub(crate) fn go(
        &mut self,
        place: &mut Place,
        now: Instant,
        from: Option<[f32; 3]>,
        velocity: [f32; 3],
    ) {
        place.at = from.unwrap_or_else(|| self.at(place.at, now));
        self.velocity = velocity;
        if velocity[0] != 0.0 || velocity[2] != 0.0 {
            place.yaw = Some(velocity[0].atan2(velocity[2]));
        }
        self.since = now;
    }
}

/// Where an ally stands beside a player at `at`, `by` off it on the ground plane.
fn beside(at: [f32; 3], by: [f32; 2]) -> [f32; 3] {
    [at[0] + by[0], at[1], at[2] + by[1]]
}

impl Sim {
    /// `session`'s ally becomes `ally` (`None`: none), its id drawn by the caller, at `now`: the
    /// old one's [`WorldEvent::AllyGone`], then the new one's [`WorldEvent::AllySpawned`] beside
    /// its player.
    pub(crate) fn set_ally(
        &mut self,
        session: SessionId,
        ally: Option<(EntityId, String)>,
        now: Instant,
    ) -> Vec<WorldEvent> {
        let Some(player) = self.players.get_mut(&session) else {
            return Vec::new();
        };
        let (owner, standing) = (player.entity, player.position.to_array());
        let old = std::mem::replace(&mut player.ally, ally.as_ref().map(|(id, _)| *id));
        let gone = old.and_then(|old| self.ally_gone(old, Some(now)));
        let mut events: Vec<WorldEvent> = gone.into_iter().collect();
        if let Some((id, npc)) = ally {
            let at = beside(standing, self.content.data.tuning().allies.beside);
            let view = AllyView {
                ally: id,
                owner,
                npc: npc.clone(),
                position: at,
                velocity: [0.0; 3],
                yaw: 0.0,
            };
            let prefab = self.content.prefabs.get(&npc);
            let follow = Follow {
                npc,
                velocity: [0.0; 3],
                since: now,
            };
            self.ents.spawn(id, Birth::Ally { prefab, at, follow });
            events.push(WorldEvent::AllySpawned(view));
        }
        events
    }

    /// Takes the ally `id` away at `now` (rule 4 of `entities.rs`), telling nobody: its
    /// [`WorldEvent::AllyGone`] where it is then, `None` for no ally. A `now` of `None`, before
    /// the instance's first tick, gives where its leg began, which is where it stands then: an
    /// ally moves only at a tick. Its player's entry is the caller's to clear.
    pub(crate) fn ally_gone(&mut self, id: EntityId, now: Option<Instant>) -> Option<WorldEvent> {
        if !self.ents.ally.contains_key(&id) {
            return None;
        }
        let position = match now {
            Some(now) => self.at(id, now)?,
            None => self.ents.place.get(&id)?.at,
        };
        let gone = self.ents.despawn(id);
        debug_assert!(gone.is_none(), "{id} was cast");
        Some(WorldEvent::AllyGone { ally: id, position })
    }

    /// Each ally follows its player at `now` (module docs), in its player's session order; what
    /// changed goes to every player present.
    pub(crate) fn follow_allies(&mut self, now: Instant) -> Vec<Outgoing> {
        let tuning = self.content.data.tuning().allies;
        let mut changed = Vec::new();
        for player in self.players.values() {
            let Some(id) = player.ally else {
                continue;
            };
            let (Some(follow), Some(place)) =
                (self.ents.ally.get_mut(&id), self.ents.place.get_mut(&id))
            else {
                continue;
            };
            let target = player.position.to_array();
            let here = follow.at(place.at, now);
            let (dx, dz) = (target[0] - here[0], target[2] - here[2]);
            let away = dx.hypot(dz);
            if !away.is_finite() {
                continue;
            }
            // The next leg, if any: where it begins (None: where it is now) and its velocity.
            let leg = if away > tuning.catch_up {
                Some((Some(beside(target, tuning.beside)), [0.0; 3]))
            } else if away > tuning.start_after || (follow.moving() && away > tuning.keep_near) {
                let speed = tuning.follow_speed;
                let velocity = [dx / away * speed, 0.0, dz / away * speed];
                let heading = velocity[0].atan2(velocity[2]);
                let yaw = place.yaw.unwrap_or_default();
                let turned = (heading - yaw + PI).rem_euclid(TAU) - PI;
                let off_height = (here[1] - target[1]).abs() > 0.5;
                let from = [here[0], target[1], here[2]];
                (!follow.moving() || turned.abs() > tuning.turn || off_height)
                    .then_some((Some(from), velocity))
            } else {
                follow.moving().then_some((None, [0.0; 3]))
            };
            if let Some((from, velocity)) = leg {
                follow.go(place, now, from, velocity);
                changed.push(WorldEvent::AllyMoved {
                    ally: id,
                    position: place.at,
                    velocity,
                    yaw: place.yaw.unwrap_or_default(),
                });
            }
        }
        changed
            .iter()
            .flat_map(|event| self.to_all(event))
            .collect()
    }

    /// The ally of `session`'s player as it is at `now`, if it has one.
    pub(crate) fn ally_of(&self, session: SessionId, now: Instant) -> Option<AllyView> {
        let player = self.players.get(&session)?;
        let id = player.ally?;
        let (follow, place) = (self.ents.ally.get(&id)?, self.ents.place.get(&id)?);
        Some(AllyView {
            ally: id,
            owner: player.entity,
            npc: follow.npc.clone(),
            position: follow.at(place.at, now),
            velocity: follow.velocity,
            yaw: place.yaw.unwrap_or_default(),
        })
    }

    /// Every ally as it is at `now`, in its player's session order.
    pub(crate) fn ally_views(&self, now: Instant) -> Vec<AllyView> {
        self.players
            .keys()
            .filter_map(|&session| self.ally_of(session, now))
            .collect()
    }
}

impl crate::Registry {
    /// `session`'s player's ally becomes one of the NPC prefab `npc` (`None`: none) at `now`
    /// (module docs): the old one goes, the new one comes beside its player under a new id, which
    /// this returns, and every player of its world is told.
    ///
    /// # Errors
    ///
    /// [`crate::WorldError::UnknownSession`] for a player in no world.
    pub fn set_ally(
        &mut self,
        session: SessionId,
        npc: Option<String>,
        now: Instant,
    ) -> Result<(Option<EntityId>, Vec<Outgoing>), crate::WorldError> {
        let instance = self.located_mut(session)?;
        if instance.player_state(session).is_none() {
            return Err(crate::WorldError::UnknownSession(session));
        }
        let ally = npc.map(|npc| (instance.ids().next(), npc));
        let entity = ally.as_ref().map(|(entity, _)| *entity);
        let events = instance.sim.set_ally(session, ally, now);
        let told = events
            .iter()
            .flat_map(|event| instance.to_all(event))
            .collect();
        Ok((entity, told))
    }

    /// The allies of `world` as they are at `now`, for a player who joins it; none for a world
    /// not loaded.
    #[must_use]
    pub fn allies(&self, world: trove_store::WorldId, now: Instant) -> Vec<AllyView> {
        self.instance(world)
            .map(|instance| instance.sim.ally_views(now))
            .unwrap_or_default()
    }

    /// The ally of `session`'s player as it is at `now`, if it has one.
    #[must_use]
    pub fn ally_of(&self, session: SessionId, now: Instant) -> Option<AllyView> {
        let world = self.world_of(session)?;
        self.instance(world)?.sim.ally_of(session, now)
    }
}

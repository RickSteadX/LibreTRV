//! Allies: the pet a player chose, which follows it about (docs/gear-plan.md step 15,
//! docs/research/gear-items.md section 6.3).
//!
//! The host chooses a player's ally (troved: the collections window's `Equip (3, key)`) and names
//! its NPC prefab, `collections/pet/<name>_npc` (FACT, the ally collectable's 0x9A field 0);
//! [`crate::Registry::set_ally`] brings it into being beside its player, under a new id, and every
//! player of the world is told ([`WorldEvent::AllySpawned`]). A new choice, or none, takes the old
//! one away ([`WorldEvent::AllyGone`]), and so does its player's leaving the world.
//!
//! OBSERVED in S1 (147 ally NPCs): the official server moved allies as it moved mobs, with
//! `SetVelocity`, `SetRotationLocal` and transform updates, and their team 0x0C named their
//! player. How it moved them is not in a capture: the follow here is ours with the PS4 stub's
//! numbers (STUB: about `follow_speed` blocks a second, keeping 1 to 4 blocks away;
//! data/tuning.yaml's `allies`). At each tick ([`crate::Registry::tick`]) an ally farther than
//! `start_after` from its player sets off towards it at `follow_speed` on the ground plane at its
//! player's height, turns when its player moved off its line, stops within `keep_near`, and one
//! farther than `catch_up` (a teleport, a fast mount) is put back beside it at once; each start,
//! turn and stop is a [`WorldEvent::AllyMoved`] to every player present. Allies do not fight yet;
//! the hit formula takes the owner's stats for one (`crate::combat`, FACT `FUN_140765e60`).

use std::collections::BTreeMap;
use std::time::Instant;

use crate::data;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};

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

#[derive(Clone, Debug)]
struct Ally {
    view: AllyView,
    /// When `view.position` held.
    since: Instant,
}

impl Ally {
    fn at(&self, now: Instant) -> [f32; 3] {
        let dt = now.saturating_duration_since(self.since).as_secs_f32();
        let [x, y, z] = self.view.position;
        let [vx, vy, vz] = self.view.velocity;
        [x + vx * dt, y + vy * dt, z + vz * dt]
    }

    fn moving(&self) -> bool {
        self.view.velocity != [0.0; 3]
    }

    /// Sets off, turns or stops at `now` with `velocity`, from where it is (or from `from`).
    fn go(&mut self, now: Instant, from: Option<[f32; 3]>, velocity: [f32; 3]) -> WorldEvent {
        self.view.position = from.unwrap_or_else(|| self.at(now));
        self.view.velocity = velocity;
        if velocity[0] != 0.0 || velocity[2] != 0.0 {
            self.view.yaw = velocity[0].atan2(velocity[2]);
        }
        self.since = now;
        WorldEvent::AllyMoved {
            ally: self.view.ally,
            position: self.view.position,
            velocity,
            yaw: self.view.yaw,
        }
    }
}

/// The allies of one world, by their players' sessions (crate::instance keeps them).
#[derive(Clone, Debug)]
pub(crate) struct Allies {
    by_owner: BTreeMap<SessionId, Ally>,
    tuning: data::Allies,
}

/// Where an ally stands beside a player at `at`, `by` off it on the ground plane.
fn beside(at: [f32; 3], by: [f32; 2]) -> [f32; 3] {
    [at[0] + by[0], at[1], at[2] + by[1]]
}

impl Allies {
    /// No allies yet, following by `tuning`.
    pub(crate) fn new(tuning: data::Allies) -> Self {
        Self {
            by_owner: BTreeMap::new(),
            tuning,
        }
    }

    /// `session`'s ally becomes `ally` (`None`: none) at `now`, its player at `at`: the old one's
    /// [`WorldEvent::AllyGone`], then the new one's [`WorldEvent::AllySpawned`] beside it.
    pub(crate) fn set(
        &mut self,
        session: SessionId,
        ally: Option<(EntityId, EntityId, String)>,
        at: [f32; 3],
        now: Instant,
    ) -> Vec<WorldEvent> {
        let mut events: Vec<WorldEvent> = self.remove(session, now).into_iter().collect();
        if let Some((entity, owner, npc)) = ally {
            let view = AllyView {
                ally: entity,
                owner,
                npc,
                position: beside(at, self.tuning.beside),
                velocity: [0.0; 3],
                yaw: 0.0,
            };
            events.push(WorldEvent::AllySpawned(view.clone()));
            self.by_owner.insert(session, Ally { view, since: now });
        }
        events
    }

    /// Takes `session`'s ally away at `now`: its [`WorldEvent::AllyGone`], if it had one.
    pub(crate) fn remove(&mut self, session: SessionId, now: Instant) -> Option<WorldEvent> {
        let ally = self.by_owner.remove(&session)?;
        Some(WorldEvent::AllyGone {
            ally: ally.view.ally,
            position: ally.at(now),
        })
    }

    /// Every ally as it is at `now`, by its player's session order.
    pub(crate) fn views(&self, now: Instant) -> Vec<AllyView> {
        self.by_owner
            .values()
            .map(|ally| AllyView {
                position: ally.at(now),
                ..ally.view.clone()
            })
            .collect()
    }

    /// The ally of `session`'s player, as it is at `now`.
    pub(crate) fn of(&self, session: SessionId, now: Instant) -> Option<AllyView> {
        self.by_owner.get(&session).map(|ally| AllyView {
            position: ally.at(now),
            ..ally.view.clone()
        })
    }

    /// Each ally follows its player at `now` (module docs), `players` giving where each session's
    /// player stands; what changed goes to every session of `present`.
    pub(crate) fn tick(
        &mut self,
        now: Instant,
        players: &dyn Fn(SessionId) -> Option<[f32; 3]>,
        present: &[SessionId],
    ) -> Vec<Outgoing> {
        let mut changed = Vec::new();
        let tuning = self.tuning;
        for (session, ally) in &mut self.by_owner {
            let Some(target) = players(*session) else {
                continue;
            };
            let here = ally.at(now);
            let (dx, dz) = (target[0] - here[0], target[2] - here[2]);
            let away = dx.hypot(dz);
            if !away.is_finite() {
                continue;
            }
            if away > tuning.catch_up {
                changed.push(ally.go(now, Some(beside(target, tuning.beside)), [0.0; 3]));
            } else if away > tuning.start_after || (ally.moving() && away > tuning.keep_near) {
                let speed = tuning.follow_speed;
                let velocity = [dx / away * speed, 0.0, dz / away * speed];
                let heading = velocity[0].atan2(velocity[2]);
                let turned = (heading - ally.view.yaw + std::f32::consts::PI)
                    .rem_euclid(std::f32::consts::TAU)
                    - std::f32::consts::PI;
                let off_height = (here[1] - target[1]).abs() > 0.5;
                if !ally.moving() || turned.abs() > tuning.turn || off_height {
                    let from = [here[0], target[1], here[2]];
                    changed.push(ally.go(now, Some(from), velocity));
                }
            } else if ally.moving() {
                changed.push(ally.go(now, None, [0.0; 3]));
            }
        }
        changed
            .into_iter()
            .flat_map(|event| {
                present
                    .iter()
                    .map(move |&to| Outgoing::new(to, event.clone()))
            })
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
        let (owner, at) = instance
            .player(session)
            .map(|player| (player.entity, player.position.to_array()))
            .ok_or(crate::WorldError::UnknownSession(session))?;
        let ally = npc.map(|npc| (instance.ids().next(), owner, npc));
        let entity = ally.as_ref().map(|(entity, _, _)| *entity);
        let events = instance.allies_mut().set(session, ally, at, now);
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
            .map(|instance| instance.allies().views(now))
            .unwrap_or_default()
    }

    /// The ally of `session`'s player as it is at `now`, if it has one.
    #[must_use]
    pub fn ally_of(&self, session: SessionId, now: Instant) -> Option<AllyView> {
        let world = self.world_of(session)?;
        self.instance(world)?.allies().of(session, now)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn an_ally_comes_beside_its_player_follows_it_stops_and_catches_up() {
        let tuning = data::Data::builtin().tuning().allies;
        let mut allies = Allies::new(tuning);
        let now = Instant::now();
        let alice = SessionId(1);
        let spawned = allies.set(
            alice,
            Some((EntityId(70), EntityId(41), "collections/pet/zq_npc".into())),
            [10.0, 40.0, 10.0],
            now,
        );
        let [WorldEvent::AllySpawned(view)] = &spawned[..] else {
            panic!("a spawn: {spawned:?}");
        };
        assert_eq!(view.position, [11.5, 40.0, 10.0]);
        // Standing near: nothing to do.
        let still = |_: SessionId| Some([10.0, 40.0, 10.0]);
        assert!(allies.tick(now, &still, &[alice]).is_empty());
        // The player walks ten blocks along +z: the ally sets off towards it at its follow speed.
        let walked = |_: SessionId| Some([10.0, 40.0, 20.0]);
        let set_off = allies.tick(now, &walked, &[alice, SessionId(2)]);
        assert_eq!(set_off.len(), 2, "both players told");
        let WorldEvent::AllyMoved { velocity, .. } = set_off[0].event else {
            panic!("a move");
        };
        let speed = velocity[0].hypot(velocity[2]);
        assert!((speed - tuning.follow_speed).abs() < 1e-3, "{speed}");
        // On its way the same heading is not told again; within its keep-near it stops.
        assert!(
            allies
                .tick(now + Duration::from_millis(300), &walked, &[alice])
                .is_empty()
        );
        let arrived = allies.tick(now + Duration::from_secs(1), &walked, &[alice]);
        assert!(matches!(
            arrived[0].event,
            WorldEvent::AllyMoved {
                velocity: [0.0, 0.0, 0.0],
                ..
            }
        ));
        // A teleport far away: put back beside it at once.
        let far = |_: SessionId| Some([200.0, 50.0, 20.0]);
        let caught = allies.tick(now + Duration::from_secs(2), &far, &[alice]);
        assert!(matches!(
            caught[0].event,
            WorldEvent::AllyMoved {
                position: [201.5, 50.0, 20.0],
                ..
            }
        ));
        // A new choice takes the old one away first; none takes it away.
        let changed = allies.set(
            alice,
            Some((EntityId(71), EntityId(41), "collections/pet/zq2_npc".into())),
            [0.0; 3],
            now,
        );
        assert!(matches!(
            changed[0],
            WorldEvent::AllyGone {
                ally: EntityId(70),
                ..
            }
        ));
        assert!(matches!(changed[1], WorldEvent::AllySpawned(_)));
        let gone = allies.set(alice, None, [0.0; 3], now);
        assert!(matches!(
            gone[..],
            [WorldEvent::AllyGone {
                ally: EntityId(71),
                ..
            }]
        ));
        assert!(allies.views(now).is_empty());
    }
}

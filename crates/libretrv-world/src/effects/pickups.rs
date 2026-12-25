//! Pickups (0x1D4 with its 0x4E; the item's 0x1D8). A drop gives each player near its f0 loot cubes
//! of its item. Every player is sent all of them in one frame. They come at the middle of the
//! holder's block, tossed up at every cube's speed, up to tuning.yaml's `loot.pickup_toss_out` to
//! the side.

use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::PickupDrop;

use super::{Application, Via};
use crate::ability_entities::root_of;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::Position;
use crate::instance::Sim;
use crate::inventory::ItemData;
use crate::loot::{CUBE_TOSS_SPEED, LootCube, flight};

/// The most cubes of drops one world keeps (a bound on what a chain of drops sends at once).
pub(crate) const MAX_PICKUPS: usize = 1024;

/// A cube of a drop, from its birth to its going.
#[derive(Clone, Debug)]
pub(crate) struct Pickup {
    cube: LootCube,
    owner: SessionId,
    /// When its player takes it, until it has.
    picked: Option<Instant>,
    /// When it goes, once its player has taken it.
    goes: Option<Instant>,
    /// Whether its player alone is told of it (a delve coin's powerup, crate::delves::coins).
    alone: bool,
}

impl Sim {
    /// `drop`'s cubes round the `holder`, cast by `caster`, at `now`.
    pub(super) fn drop_pickups(
        &mut self,
        (holder, caster): (EntityId, EntityId),
        drop: &PickupDrop,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some([x, y, z]) = self.at(holder, now) else {
            return Vec::new();
        };
        let at = Position {
            x: x.floor() + 0.5,
            y: y.floor() + 0.5,
            z: z.floor() + 0.5,
        };
        // A personal drop's one player: its caster's chain's, if it has one.
        let mine = (drop.personal)
            .then(|| self.player_of(root_of(&self.ents, caster)))
            .flatten()
            .map(|(session, _)| session);
        let near = self.players_near(at, drop.reach).into_iter();
        let near = near.filter(|session| !drop.personal || mine == Some(*session));
        let near: Vec<(SessionId, EntityId)> = near
            .filter_map(|session| Some((session, self.players.get(&session)?.entity)))
            .collect();
        let loot = self.content.data.tuning().loot;
        let mut events = Vec::new();
        for (session, owner) in near {
            for _ in 0..drop.count {
                if self.pickups.len() >= MAX_PICKUPS {
                    return events;
                }
                let cube = LootCube {
                    cube: self.ids.next(),
                    item: self.ids.next(),
                    owner,
                    prefab: drop.item.clone(),
                    count: 1,
                    data: ItemData::Plain,
                    collects_itself: true,
                    at,
                    toss: self.pickup_toss(loot.pickup_toss_out),
                    flight: 0.0,
                    particles: String::new(),
                    sound: drop.sound.clone(),
                };
                events.extend(self.to_all(&WorldEvent::LootSpawned(Box::new(cube.clone()))));
                self.pickups.push(Pickup {
                    cube,
                    owner: session,
                    picked: Some(now + loot.pickup_after),
                    goes: None,
                    alone: false,
                });
            }
        }
        events
    }

    /// `cube`, which its owner's player alone was told of, waits for that player of `owner` to
    /// take it at `picked`, as a drop's cube (crate::delves::coins' powerup); none past
    /// [`MAX_PICKUPS`].
    pub(crate) fn hold_pickup(&mut self, cube: LootCube, owner: SessionId, picked: Instant) {
        if self.pickups.len() < MAX_PICKUPS {
            self.pickups.push(Pickup {
                cube,
                owner,
                picked: Some(picked),
                goes: None,
                alone: true,
            });
        }
    }

    /// The cubes of drops still here that the player of `session` was told of, and where each
    /// appeared.
    pub(crate) fn pickups_told(
        &self,
        session: SessionId,
    ) -> impl Iterator<Item = (EntityId, Position)> + '_ {
        let told = move |pickup: &&Pickup| !pickup.alone || pickup.owner == session;
        (self.pickups.iter().filter(told)).map(|pickup| (pickup.cube.cube, pickup.cube.at))
    }

    /// `event` about `pickup` to every player present, or to its player alone.
    fn tell_of(&self, pickup: &Pickup, event: &WorldEvent) -> Vec<Outgoing> {
        if pickup.alone {
            vec![Outgoing::new(pickup.owner, event.clone())]
        } else {
            self.to_all(event)
        }
    }

    /// A toss up at [`CUBE_TOSS_SPEED`], uniform in a disc of `out` to the side.
    fn pickup_toss(&mut self, out: f32) -> [f32; 3] {
        let out = out * self.dice.unit().sqrt();
        let (dz, dx) = (std::f32::consts::TAU * self.dice.unit()).sin_cos();
        [
            dx * out,
            (CUBE_TOSS_SPEED * CUBE_TOSS_SPEED - out * out).sqrt(),
            dz * out,
        ]
    }

    /// What is due of the cubes by `now`.
    pub(crate) fn tick_pickups(&mut self, now: Instant) -> Application {
        let mut application = Application::default();
        let content = Arc::clone(&self.content);
        for mut pickup in std::mem::take(&mut self.pickups) {
            let cube = pickup.cube.cube;
            let owner = self.players.get(&pickup.owner);
            let owner = owner.filter(|player| player.in_play());
            let owner = owner.map(|player| (player.position, player.entity));
            if let Some((standing, taker)) = owner
                && pickup.picked.is_some_and(|picked| picked <= now)
            {
                let seconds = flight(standing, pickup.cube.at);
                pickup.picked = None;
                pickup.goes = Some(now + Duration::from_secs_f32(seconds));
                let flown = WorldEvent::LootPickedUp {
                    cube,
                    collector: taker,
                    flight: seconds,
                };
                application.events.extend(self.tell_of(&pickup, &flown));
                let effects = content.prefabs.get(&pickup.cube.prefab);
                for effect in effects.iter().flat_map(|item| &item.pickup_effects) {
                    let applied = self.apply((taker, taker, None), effect, Via::Hit, now);
                    application.events.extend(applied.events);
                    application.spawns.extend(applied.spawns);
                }
            }
            if owner.is_none() || pickup.goes.is_some_and(|goes| goes <= now) {
                let at = pickup.cube.at;
                let gone = WorldEvent::LootGone { cube, at };
                application.events.extend(self.tell_of(&pickup, &gone));
            } else {
                self.pickups.push(pickup);
            }
        }
        application
    }
}

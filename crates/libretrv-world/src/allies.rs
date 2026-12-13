//! Allies: the pet a player chose, which follows it about
//! (docs/research/gear-items.md section 6.3).
//!
//! The host chooses a player's ally (trvd: the collections window's `Equip (3, key)`) and names
//! its NPC prefab, `collections/pet/<name>_npc` (FACT, the ally collectable's 0x9A field 0);
//! [`crate::Registry::set_ally`] brings it into being beside its player, under a new id, and every
//! player of the world is told ([`WorldEvent::AllySpawned`]). A new choice, or none, takes the old
//! one away ([`WorldEvent::AllyGone`]), and so does its player's leaving the world. Allies never
//! fight or get hit: they follow and give their stats. The sources of the rules:
//! - A client moves an ally no faster than stat 8 over 10, which every ally NPC prefab holds at 0
//!   (FACT, `FUN_140775c10`, the install); the official server moved them as mobs at their [`Pace`]
//!   (OBSERVED in S1 and the hub-world golden), and trvd's follow by data/tuning.yaml's `allies`
//!   ([`WorldEvent::AllyMoved`]).
//! - A familiar follows from a 0x9A on its player's bar (FACT `FUN_140753be0`), comes at the tick
//!   after, its 0.04 s fitting the official 0.1 s (OBSERVED 4 of 4), and hides under a held 0x298
//!   (INFERRED: the exe's hide flags remove no NPC in what was read; the 200 s fit); an
//!   attached one ([`FamiliarForm::Attached`]) never moves and stays through its player's death
//!   (OBSERVED, 9 lives; the death INFERRED).
//! - An ally lives on its instance's component stores (`entities.rs`), in its players' session
//!   order, never flown, capped or hit. It holds the tag `playerally` and holds effects a finder of
//!   allies puts on it (`ability_entities::finder`): Ally Up's resize, told as a mob's
//!   ([`WorldEvent::Scaled`], also to a player who comes later), which ends with it, a remade one
//!   coming at its own size (ours).
//! - A cave companion's follower (`Sim::cave_follower`, `crate::geode::companion`) is an ally
//!   of the store `companion_follower` that follows its player as the others do, but is never made
//!   anew (ours: its spawn's forms are its owner's): its owner tells its spawn and its removal, and
//!   the column view whom it is shown.

use std::f32::consts::{PI, TAU};
use std::time::Instant;

use libretrv_content::tables::{FamiliarForm, Prefab};

use crate::data::Data;
use crate::entities::{Birth, Place};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::Sim;
use crate::motion::{STEP_UP, Terrain};

/// How fast an ally's clients let it go from a [`WorldEvent::AllyMoved`] on (module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pace {
    /// Its player's speed, in blocks a second.
    Match(f32),
    /// A mob's walk ([`walk_speed`]), its pace from its spawn ([`SPAWN_PACE`]).
    Walk,
    /// None: it stands.
    Stand,
}

/// An ally's pace at its spawn, which its activation gives its clients (trvd's
/// `protocol::ally_activation`): a [`WorldEvent::AllyMoved`] changes it from this.
pub const SPAWN_PACE: Pace = Pace::Walk;

/// An ally's walk, in blocks a second: a mob's stat 8 (data/mobs.yaml's birth stats, which
/// trvd's ally spawn gives it) times the walking slow, over 10.
#[must_use]
pub fn walk_speed(data: &Data) -> f32 {
    let ai = data.tuning().ai;
    ai.chase_speed() * ai.walk_slow
}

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
    /// Whether it follows or rides its player.
    pub form: FamiliarForm,
}

/// An ally's follow state, its ally store entry: its leg began at its place.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Follow {
    /// Its NPC prefab, below `prefabs/` without the extension.
    pub(crate) npc: String,
    /// Its velocity on its leg.
    pub(crate) velocity: [f32; 3],
    /// When its leg began.
    pub(crate) since: Instant,
    /// Its leg's pace.
    pub(crate) pace: Pace,
    /// Whether it follows or rides its player.
    pub(crate) form: FamiliarForm,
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

/// Where an attached familiar is born: `by` behind a player at `at` facing `yaw`, at its height.
fn behind(at: [f32; 3], yaw: f32, by: f32) -> [f32; 3] {
    [at[0] - yaw.sin() * by, at[1], at[2] - yaw.cos() * by]
}

/// The height of the ground at `at`: the top of the highest block with room above it, from a
/// step above `at` down to `drop` below it; `None` for none, inside a wall or over a void, where
/// an ally keeps its height (ours: allies have no body, and pass walls as before).
fn ground(at: [f32; 3], drop: f32, terrain: &impl Terrain) -> Option<f32> {
    let (x, z) = (at[0].floor() as i32, at[2].floor() as i32);
    let high = (at[1] + STEP_UP).floor() as i32 - 1;
    let low = (at[1] - drop).floor() as i32;
    (low..=high)
        .rev()
        .find(|&y| terrain.solid([x, y, z]) && !terrain.solid([x, y + 1, z]))
        .map(|y| (y + 1) as f32)
}

/// A player's familiar (module docs).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Familiar {
    /// The slot type and the NPC prefab its worn bar asks for.
    pub(crate) wanted: Option<(i64, String)>,
    /// The one that stands, of what NPC prefab.
    pub(crate) standing: Option<(EntityId, String)>,
}

impl crate::instance::Player {
    /// The followers it has: its ally, then its familiar, then its companion.
    pub(crate) fn followers(&self) -> impl Iterator<Item = EntityId> + use<> {
        let familiar = self.familiar.standing.as_ref().map(|(id, _)| *id);
        let companion = self.companion.as_ref().map(|(id, _)| *id);
        self.ally.into_iter().chain(familiar).chain(companion)
    }
}

impl Sim {
    /// A cave companion's follower of the NPC prefab `npc` comes for `session`'s player at `now`,
    /// under a new id: at `at`, else beside its player (tuning.yaml's `allies.beside`), an ally
    /// that follows it ([`Sim::follow_allies`]). Its id and where it came; nothing is told, which
    /// its owner does (`crate::geode::companion`). `None` for a player not here.
    pub(crate) fn cave_follower(
        &mut self,
        session: SessionId,
        npc: &str,
        at: Option<[f32; 3]>,
        now: Instant,
    ) -> Option<(EntityId, [f32; 3])> {
        let standing = self.players.get(&session)?.position.to_array();
        let at = at.unwrap_or_else(|| beside(standing, self.content.data.tuning().allies.beside));
        let id = self.ids.next();
        let follow = Follow {
            npc: npc.to_owned(),
            velocity: [0.0; 3],
            since: now,
            pace: SPAWN_PACE,
            form: FamiliarForm::Follower,
        };
        let prefab = self.content.prefabs.get(npc);
        self.ents.spawn(id, Birth::Ally { prefab, at, follow });
        Some((id, at))
    }

    /// A follower `id` of `npc`'s NPC prefab comes beside the player `owner` standing at
    /// `standing` facing `yaw`, at `now`; one of `form` attached comes behind it.
    fn follower_born(
        &mut self,
        (id, npc): (EntityId, String),
        owner: EntityId,
        (standing, yaw): ([f32; 3], f32),
        form: FamiliarForm,
        now: Instant,
    ) -> WorldEvent {
        let tuning = self.content.data.tuning().allies;
        let at = match form {
            FamiliarForm::Follower => beside(standing, tuning.beside),
            FamiliarForm::Attached => behind(standing, yaw, tuning.behind),
        };
        let view = AllyView {
            ally: id,
            owner,
            npc: npc.clone(),
            position: at,
            velocity: [0.0; 3],
            yaw: 0.0,
            form,
        };
        let prefab = self.content.prefabs.get(&npc);
        let follow = Follow {
            npc,
            velocity: [0.0; 3],
            since: now,
            pace: SPAWN_PACE,
            form,
        };
        self.ents.spawn(id, Birth::Ally { prefab, at, follow });
        WorldEvent::AllySpawned(view)
    }

    /// Each player's familiar in line with what its bar asks and its hides at `now` (module docs),
    /// in session order.
    fn keep_familiars(&mut self, now: Instant) -> Vec<WorldEvent> {
        let asked: Vec<SessionId> = self
            .players
            .iter()
            .filter(|(_, p)| p.familiar.wanted.is_some() || p.familiar.standing.is_some())
            .map(|(session, _)| *session)
            .collect();
        asked
            .into_iter()
            .flat_map(|session| self.keep_familiar(session, false, now))
            .collect()
    }

    /// `session`'s player's familiar in line with what its bar asks and its hides at `now`: the
    /// one that stands goes, then the asked one comes. With `attached_only`, only when either
    /// rides its player ([`FamiliarForm::Attached`]).
    fn keep_familiar(
        &mut self,
        session: SessionId,
        attached_only: bool,
        now: Instant,
    ) -> Vec<WorldEvent> {
        let Some(player) = self.players.get(&session) else {
            return Vec::new();
        };
        let owner = player.entity;
        let wanted = (player.familiar.wanted.clone())
            .filter(|(slot, _)| self.hide_mask(owner, *slot) == 0)
            .map(|(_, npc)| npc);
        let stands = player.familiar.standing.clone();
        if stands.as_ref().map(|(_, npc)| npc) == wanted.as_ref() {
            return Vec::new();
        }
        let form = |npc: &str| {
            let prefab = self.content.prefabs.get(npc);
            prefab.and_then(Prefab::familiar_form).unwrap_or_default()
        };
        let rides = |npc: &str| form(npc) == FamiliarForm::Attached;
        let mut either = stands.iter().map(|(_, npc)| npc).chain(&wanted);
        if attached_only && !either.any(|npc| rides(npc)) {
            return Vec::new();
        }
        let new = wanted.map(|npc| {
            let form = form(&npc);
            ((self.ids.next(), npc), form)
        });
        let Some(player) = self.players.get_mut(&session) else {
            return Vec::new();
        };
        let standing = (player.position.to_array(), player.rotation.yaw);
        player.familiar.standing = new.as_ref().map(|(new, _)| new.clone());
        let gone = stands.and_then(|(old, _)| self.ally_gone(old, Some(now)));
        let born = new.map(|(new, form)| self.follower_born(new, owner, standing, form, now));
        gone.into_iter().chain(born).collect()
    }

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
        let owner = player.entity;
        let standing = (player.position.to_array(), player.rotation.yaw);
        let old = std::mem::replace(&mut player.ally, ally.as_ref().map(|(id, _)| *id));
        let gone = old.and_then(|old| self.ally_gone(old, Some(now)));
        let mut events: Vec<WorldEvent> = gone.into_iter().collect();
        let follower = FamiliarForm::Follower;
        events.extend(ally.map(|ally| self.follower_born(ally, owner, standing, follower, now)));
        events
    }

    /// `session`'s companion becomes one of `npc` (`None`: none) at `now`: the old one's
    /// [`WorldEvent::AllyGone`], then the new one's [`WorldEvent::AllySpawned`] beside its player,
    /// each told to that player alone (`super::instance::sight`).
    pub(crate) fn set_companion(
        &mut self,
        session: SessionId,
        npc: Option<&str>,
        now: Instant,
    ) -> Vec<WorldEvent> {
        let new = npc.map(|npc| (self.ids.next(), npc.to_owned()));
        let Some(player) = self.players.get_mut(&session) else {
            return Vec::new();
        };
        let owner = player.entity;
        let standing = (player.position.to_array(), player.rotation.yaw);
        let old = std::mem::replace(&mut player.companion, new.clone());
        let gone = old.and_then(|(old, _)| self.ally_gone(old, Some(now)));
        let born = new.map(|new| {
            self.sights.own(new.0, session);
            self.follower_born(new, owner, standing, FamiliarForm::Follower, now)
        });
        gone.into_iter().chain(born).collect()
    }

    /// Takes the ally `id` away at `now` (rule 4 of `entities.rs`), telling nobody: its
    /// [`WorldEvent::AllyGone`] where it is then, `None` for no ally.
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

    /// Each follower follows its player at `now` over `terrain`, in its player's
    /// session order, its familiar brought in line first; what changed goes to every player present.
    /// One left farther than `allies.catch_up` behind a player in the air is made anew beside it
    /// under a new id (OBSERVED, the Radiant Ruins capture: 14 pets in one session, each new one
    /// 0.6 to 3.4 blocks from its player, 11 of them while it rode its dragon and 2 while it
    /// glided); one whose player stands is put back beside it.
    pub(crate) fn follow_allies(&mut self, terrain: &impl Terrain, now: Instant) -> Vec<Outgoing> {
        let tuning = self.content.data.tuning().allies;
        let walk = walk_speed(&self.content.data);
        self.sights.keep_own(&self.ents.ally);
        let mut changed = self.keep_familiars(now);
        let mut remade = Vec::new();
        // The caves' followers after the players' own, each with its player.
        let cave: Vec<(SessionId, EntityId)> = (self.ents.companion_follower.iter())
            .map(|(&id, follower)| (follower.owner, id))
            .collect();
        let players = &self.players;
        let followers = players.iter().flat_map(|(&session, player)| {
            let each = player.followers();
            each.map(move |id| (session, player, id))
        });
        let in_caves =
            (cave.iter()).filter_map(|&(session, id)| Some((session, players.get(&session)?, id)));
        for (session, player, id) in followers.chain(in_caves) {
            let made_anew = !self.ents.companion_follower.contains_key(&id);
            let (Some(follow), Some(place)) =
                (self.ents.ally.get_mut(&id), self.ents.place.get_mut(&id))
            else {
                continue;
            };
            let target = player.position.to_array();
            // One on its player's bone keeps its player's place, told to nobody.
            if follow.form == FamiliarForm::Attached {
                place.at = target;
                continue;
            }
            let here = follow.at(place.at, now);
            let (dx, dz) = (target[0] - here[0], target[2] - here[2]);
            let away = dx.hypot(dz);
            if !away.is_finite() {
                continue;
            }
            let floor = ground(here, tuning.ground_drop, terrain).unwrap_or(here[1]);
            let landed = ground(target, tuning.grounded_within, terrain)
                .is_some_and(|top| target[1] - top <= tuning.grounded_within);
            let out_of_reach = away <= tuning.start_after && (floor - target[1]).abs() > STEP_UP;
            if !landed && away > tuning.catch_up {
                if made_anew {
                    remade.push((session, id));
                }
                continue;
            }
            // The next leg, if any: where it begins (None: where it is now), its velocity and pace.
            let leg = if landed && (away > tuning.catch_up || out_of_reach) {
                let [x, y, z] = beside(target, tuning.beside);
                let y = ground([x, y, z], tuning.ground_drop, terrain).unwrap_or(y);
                Some((Some([x, y, z]), [0.0; 3], Pace::Stand))
            } else if away > tuning.start_after || (follow.moving() && away > tuning.keep_near) {
                let going = player.velocity[0].hypot(player.velocity[2]);
                let (pace, speed) = if going > tuning.speed_step {
                    (Pace::Match(going), going)
                } else {
                    (Pace::Walk, walk)
                };
                let velocity = [dx / away * speed, 0.0, dz / away * speed];
                let heading = velocity[0].atan2(velocity[2]);
                let yaw = place.yaw.unwrap_or_default();
                let turned = (heading - yaw + PI).rem_euclid(TAU) - PI;
                let off_height = (here[1] - floor).abs() > 0.5;
                let repaced = match (follow.pace, pace) {
                    (Pace::Match(old), Pace::Match(new)) => (old - new).abs() > tuning.speed_step,
                    (old, new) => old != new,
                };
                let from = [here[0], floor, here[2]];
                (!follow.moving() || turned.abs() > tuning.turn || off_height || repaced)
                    .then_some((Some(from), velocity, pace))
            } else {
                // It stops, or a standing one whose ground went is set down on the one under it.
                let settle = follow.moving() || (here[1] - floor).abs() > 0.5;
                settle.then_some((Some([here[0], floor, here[2]]), [0.0; 3], Pace::Stand))
            };
            if let Some((from, velocity, pace)) = leg {
                let was = std::mem::replace(&mut follow.pace, pace);
                follow.go(place, now, from, velocity);
                changed.push(WorldEvent::AllyMoved {
                    ally: id,
                    position: place.at,
                    velocity,
                    yaw: place.yaw.unwrap_or_default(),
                    pace,
                    was,
                });
            }
        }
        for (session, old) in remade {
            changed.extend(self.remake_follower(session, old, now));
        }
        changed
            .iter()
            .flat_map(|event| self.to_all(event))
            .collect()
    }

    /// Each follower standing where `inside` holds at `now` goes, and one of its NPC prefab comes
    /// beside its player under a new id ([`Sim::remake_follower`]), told to every player present: a
    /// terraformed zone's (`crate::terraform`; OBSERVED, the pet there despawned and came back
    /// under a new id).
    pub(crate) fn remake_followers_in(
        &mut self,
        inside: impl Fn([f32; 3]) -> bool,
        now: Instant,
    ) -> Vec<Outgoing> {
        let standing: Vec<(SessionId, EntityId)> = (self.players.iter())
            .flat_map(|(&session, player)| player.followers().map(move |id| (session, id)))
            .filter(|&(_, id)| self.at(id, now).is_some_and(&inside))
            .collect();
        let remade: Vec<WorldEvent> = (standing.into_iter())
            .flat_map(|(session, id)| self.remake_follower(session, id, now))
            .collect();
        remade.iter().flat_map(|event| self.to_all(event)).collect()
    }

    /// `session`'s follower `old` goes, and one of its NPC prefab comes beside its player under a
    /// new id in its place, at `now` ([`Sim::follow_allies`]): the old one's
    /// [`WorldEvent::AllyGone`], then the new one's [`WorldEvent::AllySpawned`].
    fn remake_follower(
        &mut self,
        session: SessionId,
        old: EntityId,
        now: Instant,
    ) -> Vec<WorldEvent> {
        let Some(follow) = self.ents.ally.get(&old) else {
            return Vec::new();
        };
        let (npc, form) = (follow.npc.clone(), follow.form);
        let new = self.ids.next();
        let Some(player) = self.players.get_mut(&session) else {
            return Vec::new();
        };
        if player.ally == Some(old) {
            player.ally = Some(new);
        } else if let Some(standing) = player.familiar.standing.as_mut().filter(|s| s.0 == old) {
            standing.0 = new;
        } else if let Some(companion) = player.companion.as_mut().filter(|c| c.0 == old) {
            companion.0 = new;
            self.sights.own(new, session);
        } else {
            return Vec::new();
        }
        let (owner, standing) = (
            player.entity,
            (player.position.to_array(), player.rotation.yaw),
        );
        let gone = self.ally_gone(old, Some(now));
        let born = self.follower_born((new, npc), owner, standing, form, now);
        gone.into_iter().chain([born]).collect()
    }

    /// The player whose follower `id` is, its owner.
    pub(crate) fn ally_owner(&self, id: EntityId) -> Option<EntityId> {
        let mut players = self.players.values();
        let owner = players.find(|player| player.followers().any(|follower| follower == id));
        owner.map(|player| player.entity)
    }

    /// The ally of `session`'s player as it is at `now`, if it has one.
    pub(crate) fn ally_of(&self, session: SessionId, now: Instant) -> Option<AllyView> {
        let player = self.players.get(&session)?;
        self.follower_view(player.entity, player.ally?, now)
    }

    /// The follower `id` of the player `owner` as it is at `now`.
    fn follower_view(&self, owner: EntityId, id: EntityId, now: Instant) -> Option<AllyView> {
        let (follow, place) = (self.ents.ally.get(&id)?, self.ents.place.get(&id)?);
        Some(AllyView {
            ally: id,
            owner,
            npc: follow.npc.clone(),
            position: follow.at(place.at, now),
            velocity: follow.velocity,
            yaw: place.yaw.unwrap_or_default(),
            form: follow.form,
        })
    }

    /// Every follower as `to` is shown it at `now`, in its player's session order: its spawn where
    /// it is, then for one on its way its leg from there, its pace changed from [`SPAWN_PACE`], then
    /// for one its effects resized its size ([`WorldEvent::Scaled`]).
    pub(crate) fn show_allies(&self, to: SessionId, now: Instant) -> Vec<Outgoing> {
        let mut shown = Vec::new();
        let views = self.players.values().flat_map(|player| {
            let (owner, each) = (player.entity, player.followers());
            // A companion is shown to its own player alone.
            let shown = move |id: &EntityId| self.sights.owner_of(*id).is_none_or(|own| own == to);
            (each.filter(shown)).filter_map(move |id| self.follower_view(owner, id, now))
        });
        for view in views {
            let on_its_way = self.ents.ally.get(&view.ally).filter(|f| f.moving());
            let leg = on_its_way.map(|follow| WorldEvent::AllyMoved {
                ally: view.ally,
                position: view.position,
                velocity: view.velocity,
                yaw: view.yaw,
                pace: follow.pace,
                was: SPAWN_PACE,
            });
            let factor = self.size_factor(view.ally);
            let grown = (factor != 1.0)
                .then(|| self.scaled(view.ally, factor))
                .flatten();
            shown.push(Outgoing::new(to, WorldEvent::AllySpawned(view)));
            shown.extend(leg.map(|leg| Outgoing::new(to, leg)));
            shown.extend(grown.map(|grown| Outgoing::new(to, grown)));
        }
        shown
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

    /// The allies of the world of `session`'s player as it is shown them at `now` (trvd: at its
    /// join, after the mobs): each one's [`WorldEvent::AllySpawned`], then for one on its way its
    /// [`WorldEvent::AllyMoved`] from where it is.
    ///
    /// # Errors
    ///
    /// [`crate::WorldError::UnknownSession`] for a player in no world.
    pub fn show_allies(
        &self,
        session: SessionId,
        now: Instant,
    ) -> Result<Vec<Outgoing>, crate::WorldError> {
        let (_, instance) = self.located(session)?;
        Ok(instance.sim.show_allies(session, now))
    }

    /// The ally of `session`'s player as it is at `now`, if it has one.
    #[must_use]
    pub fn ally_of(&self, session: SessionId, now: Instant) -> Option<AllyView> {
        let world = self.world_of(session)?;
        self.instance(world)?.sim.ally_of(session, now)
    }

    /// At a class switch of `session`'s player, before its update (trvd: in the switch's own
    /// frame, OBSERVED): what its new bar `worn` asks of a familiar ([`crate::Registry::wear`]'s
    /// rule), and, when the one that stands or the asked one rides its player, the old one gone
    /// and the new one born at `now`, told to every player of its world. A follower
    /// alone waits for the next tick, its OBSERVED delay.
    pub fn switch_familiar(
        &mut self,
        session: SessionId,
        worn: &[(u64, String)],
        now: Instant,
    ) -> Vec<Outgoing> {
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        let wanted = crate::abilities::familiar_of(&instance.content().abilities, worn);
        let Some(player) = instance.player_mut(session) else {
            return Vec::new();
        };
        player.familiar.wanted = wanted;
        let events = instance.sim.keep_familiar(session, true, now);
        events
            .iter()
            .flat_map(|event| instance.to_all(event))
            .collect()
    }
}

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
//! A client moves an ally no faster than its MovementSpeed, stat 8, over 10, and every ally NPC
//! prefab holds 0 there (FACT, `FUN_140775c10`, the install). OBSERVED in S1 and the hub-world
//! golden: the official server gave its allies a mob's stats and moved them as mobs, their speed
//! set by their modifiers, their [`Pace`]: their player's speed while it moved, a mob's walk while
//! it stood, none at a stop. At each tick ([`crate::Registry::tick`]) an ally farther than
//! `start_after` from its player (data/tuning.yaml's `allies`) sets off towards it at that pace on
//! the ground under it (`ground`), turns when its player moved off its line, re-paces when its
//! player's speed changed by more than `speed_step`, stops within `keep_near`, and is put back
//! beside its player at once when that player stands on the ground (within `grounded_within`) and
//! is farther than `catch_up` (a teleport, a fast mount) or above or below it out of a step's
//! reach; a player in the air is followed on the ground (the owner, 2026-10-30). Each is a
//! [`WorldEvent::AllyMoved`] to every player present. Allies never fight or get hit: they follow
//! and give their stats (the owner, 2026-10-30).
//!
//! A familiar is a follower of the same kind beside any ally (design D9), from a 0x9A on its
//! player's bar (FACT `FUN_140753be0`), which [`crate::Registry::wear`] names: it comes at the tick
//! after that, its 0.04 s fitting the official 0.1 s (OBSERVED 4 of 4), and goes at the tick after
//! its slot type is hidden by a held 0x298, back at the tick after that ends (INFERRED: the exe's
//! hide flags remove no NPC in what was read, xreads X5; the 200 s fit). A familiar whose NPC
//! prefab rides its player's bone ([`FamiliarForm::Attached`], the Dracolyte's dragon and the
//! pirate's parrot) is born `behind` its player's facing at its height, never moves and is told
//! nothing after its birth, its place following its player's for newcomers; a class switch brings
//! it or takes it in its own frame ([`crate::Registry::switch_familiar`]), and it stays through its
//! player's death (OBSERVED, 9 lives; the death INFERRED, the Dracolyte's step DR4).
//!
//! An ally lives on its instance's component stores (`entities.rs`, the ally birth): its place,
//! where its leg began and its facing; its team, its NPC prefab's, else the players' 1; and its
//! follow state (`Follow`), its NPC prefab and its leg's velocity, start and pace, from which it is
//! dead-reckoned. Its player's entry names it, so allies follow in their players' session order.
//! It holds no owner entry, birth record, vitals, holder or body: it is never flown, capped, hit
//! or given effects.

use std::f32::consts::{PI, TAU};
use std::time::Instant;

use trove_content::tables::FamiliarForm;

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

/// An ally's pace at its spawn, which its activation gives its clients (troved's
/// `protocol::ally_activation`): a [`WorldEvent::AllyMoved`] changes it from this.
pub const SPAWN_PACE: Pace = Pace::Walk;

/// An ally's walk, in blocks a second: a mob's stat 8 (data/mobs.yaml's birth stats, which
/// troved's ally spawn gives it) times the walking slow, over 10.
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

/// An ally's follow state, its ally store entry (module docs): its leg began at its place.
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
    /// The followers it has: its ally, then its familiar.
    pub(crate) fn followers(&self) -> impl Iterator<Item = EntityId> + use<> {
        let familiar = self.familiar.standing.as_ref().map(|(id, _)| *id);
        self.ally.into_iter().chain(familiar)
    }
}

impl Sim {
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
        let each = asked.into_iter();
        each.flat_map(|session| self.keep_familiar(session, false, now))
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
            prefab
                .and_then(|prefab| prefab.familiar_form())
                .unwrap_or_default()
        };
        let rides = |npc: &str| form(npc) == FamiliarForm::Attached;
        let mut either = stands.iter().map(|(_, npc)| npc).chain(&wanted);
        if attached_only && !either.any(|npc| rides(npc)) {
            return Vec::new();
        }
        let new = wanted.map(|npc| ((self.ids.next(), npc.clone()), form(&npc)));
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

    /// Each follower follows its player at `now` over `terrain` (module docs), in its player's
    /// session order, its familiar brought in line first; what changed goes to every player present.
    pub(crate) fn follow_allies(&mut self, terrain: &impl Terrain, now: Instant) -> Vec<Outgoing> {
        let tuning = self.content.data.tuning().allies;
        let walk = walk_speed(&self.content.data);
        let mut changed = self.keep_familiars(now);
        let followers = self.players.values().flat_map(|player| {
            let each = player.followers();
            each.map(move |id| (player, id))
        });
        for (player, id) in followers {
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
        changed
            .iter()
            .flat_map(|event| self.to_all(event))
            .collect()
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
    /// it is, then for one on its way its leg from there, its pace changed from [`SPAWN_PACE`].
    pub(crate) fn show_allies(&self, to: SessionId, now: Instant) -> Vec<Outgoing> {
        let mut shown = Vec::new();
        let views = self.players.values().flat_map(|player| {
            let (owner, each) = (player.entity, player.followers());
            each.filter_map(move |id| self.follower_view(owner, id, now))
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
            shown.push(Outgoing::new(to, WorldEvent::AllySpawned(view)));
            shown.extend(leg.map(|leg| Outgoing::new(to, leg)));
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

    /// The allies of the world of `session`'s player as it is shown them at `now` (troved: at its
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

    /// At a class switch of `session`'s player, before its update (troved: in the switch's own
    /// frame, OBSERVED): what its new bar `worn` asks of a familiar ([`crate::Registry::wear`]'s
    /// rule), and, when the one that stands or the asked one rides its player, the old one gone
    /// and the new one born at `now`, told to every player of its world (module docs). A follower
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

//! Which mobs each player is shown: those near it, as the official server spawned and dropped
//! mobs per player (OBSERVED, the aw capture of 2026-11-26: mob spawns 66 to 99 blocks out on the
//! ground plane, median 86; drops 64 to 111, median 92; the 3D distances spread far wider).
//!
//! - A player is shown a mob once the mob stands within tuning.yaml's `world.mob_view_enter` of it
//!   on the ground plane, and told it is gone ([`WorldEvent::MobRemoved`]) once it is farther than
//!   `world.mob_view_leave`. The band between the two keeps a mob at the edge from flickering.
//! - A birth goes to the players within the enter radius ([`Sim::admit_near`]); a join is shown
//!   the mobs within it ([`Instance::sight_at_join`], [`Instance::show_mobs`]); each tick's sweep
//!   shows and drops the rest ([`Instance::sweep_sights`]).
//! - Every event about a mob goes to the players shown it ([`Sim::to_all`], [`about`]), and what a
//!   mob's chain casts goes to those shown the mob at the cast's birth, and so does every event
//!   about it after (its `told`, [`Sim::told_of_cast`]). A standing cast (an area, a beam, a
//!   minion; not a flight) is shown with its mob to a player shown the mob later, its birth again,
//!   and told gone when the mob leaves that player's sight ([`Sim::keep_birth`]).
//! - A mob of the world health bar is shown to every player wherever it stands.
//! - `mob_view_leave` 0 shows every mob to every player, as before.
//! - A delve's world sees by the column rule instead, its devices with its mobs ([`columns`]), and
//!   a cave's its companions' followers with them (`crate::geode::companion`).

mod columns;

use std::collections::{BTreeMap, HashSet};
use std::time::Instant;

use super::{Instance, Sim};
use crate::ability_entities::root_of;
use crate::data::WorldMobs;
use crate::delves::events::DelveEvent;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};

pub use columns::ViewData;

/// Which mobs each player is shown (module docs).
#[derive(Clone, Debug, Default)]
pub(crate) struct Sights {
    /// The squared enter and leave radii; `None` shows every mob to every player, but in a
    /// delve's world.
    band: Option<(f32, f32)>,
    /// A delve's world's column view ([`columns`]): its mobs and devices by the column rule.
    columns: Option<Box<columns::Columns>>,
    /// Per player, the mobs (and a delve's devices) it was shown and not since told gone.
    shown: BTreeMap<SessionId, HashSet<EntityId>>,
    /// The mobs removed since the last sweep, whose removal still goes to those shown them.
    gone: HashSet<EntityId>,
    /// The followers told to their own player alone, a companion (`crate::welcome_back`), and that
    /// player: kept past the follower's despawn, so that its removal goes to that player too.
    own: BTreeMap<EntityId, SessionId>,
}

impl Sights {
    /// The sights of tuning.yaml's `world`: its enter radius at most its leave radius, none at a
    /// leave radius of 0.
    pub(crate) fn new(world: &WorldMobs) -> Self {
        let leave = world.mob_view_leave;
        let band = (leave > 0.0).then(|| {
            let enter = world.mob_view_enter.clamp(0.0, leave);
            (enter * enter, leave * leave)
        });
        Self {
            band,
            ..Self::default()
        }
    }

    /// A delve's world's sights: its mobs and devices by the column rule of `data` (D9, plan §1.4;
    /// delves only, §3 Q10), the band off.
    pub(crate) fn columns(&mut self, data: &ViewData) {
        self.band = None;
        self.columns = Some(Box::new(columns::Columns::new(data)));
    }

    /// Whether some players are shown some mobs alone: a band or the column view.
    fn gated(&self) -> bool {
        self.band.is_some() || self.columns.is_some()
    }

    /// Whether the player of `session` is shown the mob (or a delve's device) `mob`.
    pub(crate) fn sees(&self, session: SessionId, mob: EntityId) -> bool {
        !self.gated() || (self.shown.get(&session)).is_some_and(|shown| shown.contains(&mob))
    }

    /// The player of `session` holds no sight: it joined or left.
    pub(crate) fn forget(&mut self, session: SessionId) {
        self.shown.remove(&session);
        if let Some(columns) = self.columns.as_mut() {
            columns.forget(session);
        }
    }

    /// The client of `session`'s player was told everything gone at its transfer: it holds no
    /// sight, and a delve's view sees nothing more for it until it leaves
    /// ([`Instance::view_left`]).
    fn depart(&mut self, session: SessionId) {
        self.shown.remove(&session);
        if let Some(columns) = self.columns.as_mut() {
            columns.depart(session);
        }
    }

    /// The mob (or a delve's device) `mob` was removed: those shown it are told so, and the next
    /// sweep drops it.
    pub(crate) fn removed(&mut self, mob: EntityId) {
        if self.gated() {
            self.gone.insert(mob);
        }
    }

    /// The follower `id` is told to the player of `session` alone.
    pub(crate) fn own(&mut self, id: EntityId, session: SessionId) {
        self.own.insert(id, session);
    }

    /// The player the follower `id` is told to alone, if it is one such.
    pub(crate) fn owner_of(&self, id: EntityId) -> Option<SessionId> {
        self.own.get(&id).copied()
    }

    /// Forgets the followers gone from `followers`, whose removals went out.
    pub(crate) fn keep_own<T>(&mut self, followers: &BTreeMap<EntityId, T>) {
        self.own.retain(|id, _| followers.contains_key(id));
    }

    fn admit(&mut self, session: SessionId, mob: EntityId) {
        self.shown.entry(session).or_default().insert(mob);
    }

    fn drop_mob(&mut self, session: SessionId, mob: EntityId) {
        if let Some(shown) = self.shown.get_mut(&session) {
            shown.remove(&mob);
        }
    }

    /// Drops the removed mobs from every sight, telling no one: their removals went out.
    fn settle_gone(&mut self) {
        if self.gone.is_empty() {
            return;
        }
        for shown in self.shown.values_mut() {
            shown.retain(|mob| !self.gone.contains(mob));
        }
        self.gone.clear();
    }
}

/// Who is told an event ([`Sim::to_all`]).
pub(crate) enum Audience<'s> {
    /// Every player present.
    All,
    /// Those shown this mob.
    Seers(EntityId),
    /// Those told of the birth of the cast it is about, still present.
    Told(&'s [SessionId]),
    /// Its own player alone: a companion's.
    Owner(SessionId),
}

/// The delve device an event is about when it may be one: an update of it, a net event on it, its
/// turn or its removal.
fn device_about(event: &WorldEvent) -> Option<EntityId> {
    use DelveEvent as D;
    match event {
        WorldEvent::Delve(
            D::DeviceUpdate { entity, .. } | D::Net { entity, .. } | D::Turn { entity, .. },
        )
        | WorldEvent::PropRemoved { entity, .. } => Some(*entity),
        _ => None,
    }
}

/// The entity an event is about when it may be a mob or what a mob's chain cast: the mob of a
/// mob's event, the holder of an effect's, the entity of a scale's, a bullet's or a minion's.
pub(crate) fn about(event: &WorldEvent) -> Option<EntityId> {
    use WorldEvent as E;
    Some(match event {
        E::MobSpawned(view) => view.entity,
        E::MobActivated { mob, .. }
        | E::MobAwoke { mob, .. }
        | E::MobMoved { mob, .. }
        | E::MobSteered { mob, .. }
        | E::MobPosition { mob, .. }
        | E::MobPlaced { mob, .. }
        | E::MobVelocity { mob, .. }
        | E::MobPushed { mob, .. }
        | E::MobKnocked { mob, .. }
        | E::MobPace { mob, .. }
        | E::MobCast { mob, .. }
        | E::MobLeapt { mob, .. }
        | E::MobTurned { mob, .. }
        | E::MobState { mob, .. }
        | E::MobAttack { mob, .. }
        | E::MobCooled { mob, .. }
        | E::MobHealed { mob, .. }
        | E::MobHealth { mob, .. }
        | E::MobPartsLost { mob, .. }
        | E::MobHit { mob, .. }
        | E::MobRemoved { mob, .. }
        | E::MobSheetChanged { mob, .. }
        | E::MobAiFlags { mob, .. } => *mob,
        E::EffectAdded { holder, .. }
        | E::EffectRefreshed { holder, .. }
        | E::EffectRemoved { holder, .. }
        | E::EffectMarked { holder, .. }
        | E::DamageModified { holder, .. } => *holder,
        E::Scaled { entity, .. }
        | E::Reshaped { entity, .. }
        | E::AbilityEntityGone { entity, .. } => *entity,
        E::BulletStopped { bullet, .. } | E::BulletTurned { bullet, .. } => *bullet,
        E::MinionActivated { minion }
        | E::WalkerActivated { minion, .. }
        | E::WalkerState { minion, .. }
        | E::MinionTargeted { minion, .. }
        | E::MinionTurned { minion, .. }
        | E::MinionUsed { minion, .. }
        | E::MinionCooled { minion, .. } => *minion,
        _ => return None,
    })
}

/// The squared distance from `a` to `b` on the ground plane.
fn flat(a: [f32; 3], b: [f32; 3]) -> f64 {
    let (dx, dz) = (
        f64::from(a[0]) - f64::from(b[0]),
        f64::from(a[2]) - f64::from(b[2]),
    );
    dx * dx + dz * dz
}

impl Sim {
    /// Whether `id` is a mob as the sights count it: one the world keeps, or one removed since
    /// the last sweep.
    fn is_sighted_mob(&self, id: EntityId) -> bool {
        self.ents.brain.contains_key(&id) || self.sights.gone.contains(&id)
    }

    /// Whether `id` is a delve's device as the sights count it: one standing, or one removed
    /// since the last sweep.
    fn is_sighted_device(&self, id: EntityId) -> bool {
        self.ents.device.contains_key(&id) || self.sights.gone.contains(&id)
    }

    /// Who is told `event` (module docs): every player present but for an event about a mob or
    /// what a mob's chain cast, and in a delve's world about a device (an update, a net event, its
    /// removal).
    pub(crate) fn audience(&self, event: &WorldEvent) -> Audience<'_> {
        let follower = match event {
            WorldEvent::AllySpawned(view) => Some(view.ally),
            WorldEvent::AllyMoved { ally, .. } | WorldEvent::AllyGone { ally, .. } => Some(*ally),
            _ => about(event),
        };
        if let Some(owner) = follower.and_then(|id| self.sights.owner_of(id)) {
            return Audience::Owner(owner);
        }
        // A cave companion's follower goes to those shown it (`crate::geode::companion`).
        if let Some(id) = follower.filter(|id| self.ents.companion_follower.contains_key(id)) {
            return Audience::Seers(id);
        }
        if !self.sights.gated() {
            return Audience::All;
        }
        if let Some(device) = device_about(event).filter(|&id| self.is_sighted_device(id)) {
            return Audience::Seers(device);
        }
        let Some(id) = about(event) else {
            return Audience::All;
        };
        if self.is_sighted_mob(id) {
            return Audience::Seers(id);
        }
        match self.ents.told.get(&id) {
            Some(told) if self.cast_by_mob(id) => Audience::Told(told),
            _ => Audience::All,
        }
    }

    /// Whether a mob's chain cast `id`: its root is a mob, or its spawn says so once that mob is
    /// gone.
    fn cast_by_mob(&self, id: EntityId) -> bool {
        let spawned = self.ents.spawned.get(&id);
        spawned.is_some_and(crate::entities::Spawned::mob)
            || self.is_sighted_mob(root_of(&self.ents, id))
    }

    /// The players present shown the mob `mob`, in session order.
    pub(crate) fn seers(&self, mob: EntityId) -> impl Iterator<Item = SessionId> + '_ {
        let players = self.players.keys().copied();
        players.filter(move |&session| self.sights.sees(session, mob))
    }

    /// Who is told of the birth of an entity `caster` casts, and of all it does after: those
    /// shown the mob its chain is rooted at, else every player present.
    pub(crate) fn told_of_cast(&self, caster: EntityId) -> Vec<SessionId> {
        let root = root_of(&self.ents, caster);
        if self.sights.gated() && self.is_sighted_mob(root) {
            self.seers(root).collect()
        } else {
            self.players.keys().copied().collect()
        }
    }

    /// Keeps the birth `event` of the cast `id` where a mob's chain cast it and it stands (an
    /// area, a beam, a minion; not a flight), for the players shown its mob later (module docs).
    pub(crate) fn keep_birth(&mut self, id: EntityId, event: &WorldEvent) {
        let stands = match event {
            WorldEvent::AbilityEntitySpawned(view) => !view.flies,
            WorldEvent::MinionSpawned(_) => true,
            _ => false,
        };
        if stands && self.sights.gated() && self.cast_by_mob(id) {
            self.ents.birth.insert(id, event.clone());
        }
    }

    /// The standing casts of the chain rooted at the mob `mob`, in id order.
    fn casts_of(&self, mob: EntityId) -> Vec<EntityId> {
        let kept = self.ents.birth.keys().copied();
        kept.filter(|&id| root_of(&self.ents, id) == mob).collect()
    }

    /// Whether the player of `session` is told of the cast `id`.
    fn told_cast(&self, session: SessionId, id: EntityId) -> bool {
        (self.ents.told.get(&id)).is_some_and(|told| told.contains(&session))
    }

    /// The player of `session`, now shown the mob `mob`, is told of its standing casts from now
    /// on: those it was not told of.
    fn tell_casts(&mut self, session: SessionId, mob: EntityId) -> Vec<EntityId> {
        let new: Vec<EntityId> = (self.casts_of(mob).into_iter())
            .filter(|&id| !self.told_cast(session, id))
            .collect();
        for &id in &new {
            self.ents.told.entry(id).or_default().push(session);
        }
        new
    }

    /// The standing cast `id` as a player who comes after its birth is shown it: its birth, then
    /// a minion's activation once it is active.
    fn shown_cast(&self, id: EntityId) -> Vec<WorldEvent> {
        let Some(birth) = self.ents.birth.get(&id) else {
            return Vec::new();
        };
        let active = self.ents.minion.get(&id).filter(|minion| minion.active);
        let activation = active.map(|minion| minion.activation(id));
        [birth.clone()].into_iter().chain(activation).collect()
    }

    /// The player of `session`, no longer shown the mob `mob`, is told its standing casts are
    /// gone, where they stopped or stand, and nothing of them after.
    fn drop_casts(&mut self, session: SessionId, mob: EntityId) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for id in self.casts_of(mob) {
            let Some(told) = self.ents.told.get_mut(&id) else {
                continue;
            };
            let before = told.len();
            told.retain(|&other| other != session);
            if told.len() == before {
                continue;
            }
            let place = self.ents.place.get(&id).map(|place| place.at);
            let position = self.ents.stopped.get(&id).copied().or(place);
            let gone = WorldEvent::AbilityEntityGone {
                entity: id,
                position: position.unwrap_or_default(),
            };
            events.push(Outgoing::new(session, gone));
        }
        events
    }

    /// Whether every player is shown the mob of `id` wherever it stands: one of the world health
    /// bar.
    fn shown_everywhere(&self, id: EntityId) -> bool {
        (self.ents.brain.get(&id)).is_some_and(|mind| mind.world_health)
    }

    /// The mob `mob` born at `at` is shown to the players within the enter radius (in a delve's
    /// world, those whose view holds its column, [`columns`]), or to every player for one of the
    /// world health bar; its birth then goes to them.
    pub(crate) fn admit_near(&mut self, mob: EntityId, at: [f32; 3]) {
        let everywhere = self.shown_everywhere(mob);
        if let Some(columns) = self.sights.columns.as_deref() {
            let viewers = if everywhere {
                self.players.keys().copied().collect()
            } else {
                columns.viewers(columns::column_at(at))
            };
            for session in viewers {
                self.sights.admit(session, mob);
            }
            return;
        }
        let Some((enter, _)) = self.sights.band else {
            return;
        };
        let near: Vec<SessionId> = (self.players.iter())
            .filter(|(_, player)| {
                everywhere || flat(player.position.to_array(), at) <= f64::from(enter)
            })
            .map(|(&session, _)| session)
            .collect();
        for session in near {
            self.sights.admit(session, mob);
        }
    }
}

/// A change of one player's sight that a sweep found.
enum Change {
    Show(SessionId, EntityId),
    Drop(SessionId, EntityId, [f32; 3]),
}

impl Instance {
    /// The player of `session` who just joined is shown the live mobs within the enter radius of
    /// where it stands and those of the world health bar, where they stood at the last tick (their
    /// births' places before any), and their standing casts: what its join's
    /// [`Instance::show_mobs`] then shows it. It was told of no cast before, though its session
    /// was here once.
    pub(crate) fn sight_at_join(&mut self, session: SessionId) -> Vec<Outgoing> {
        for told in self.sim.ents.told.values_mut() {
            told.retain(|&other| other != session);
        }
        if self.sim.sights.columns.is_some() {
            let now = self.last_tick.unwrap_or_else(Instant::now);
            return self.join_columns(session, now);
        }
        let sim = &self.sim;
        let (Some((enter, _)), Some(player)) = (sim.sights.band, sim.players.get(&session)) else {
            return Vec::new();
        };
        let feet = player.position.to_array();
        let near: Vec<EntityId> = (sim.ents.brain.iter())
            .filter(|&(&id, _)| !sim.ents.dead(id))
            .filter(|&(_, mind)| {
                let at = self
                    .last_tick
                    .map_or(mind.view.position, |now| mind.ai.position(now));
                mind.world_health || flat(feet, at) <= f64::from(enter)
            })
            .map(|(&id, _)| id)
            .collect();
        for mob in near {
            self.sim.sights.admit(session, mob);
            self.sim.tell_casts(session, mob);
        }
        Vec::new()
    }

    /// The standing casts of the mob `mob` that the player of `session` is told of, as it is
    /// shown them after their births ([`Sim::shown_cast`]).
    pub(crate) fn shown_casts(&self, session: SessionId, mob: EntityId) -> Vec<WorldEvent> {
        let told = self.sim.casts_of(mob).into_iter();
        let told = told.filter(|&id| self.sim.told_cast(session, id));
        told.flat_map(|id| self.sim.shown_cast(id)).collect()
    }

    /// The sight sweep of the tick at `now` (module docs): the mobs removed since drop out of every
    /// sight, then each player, in session order, is told gone the mobs past the leave radius and
    /// shown those within the enter radius, each mob in spawn order.
    pub(crate) fn sweep_sights(&mut self, now: Instant) -> Vec<Outgoing> {
        self.sim.sights.settle_gone();
        if self.sim.sights.columns.is_some() {
            return self.sweep_columns(now);
        }
        let Some((enter, leave)) = self.sim.sights.band else {
            return Vec::new();
        };
        if self.sim.players.is_empty() {
            return Vec::new();
        }
        let (enter, leave) = (f64::from(enter), f64::from(leave));
        let sim = &self.sim;
        let mobs: Vec<(EntityId, [f32; 3], bool, bool)> = (sim.ents.brain.iter())
            .map(|(&id, mind)| {
                let everywhere = mind.world_health;
                (id, mind.ai.position(now), everywhere, sim.ents.dead(id))
            })
            .collect();
        let mut changes = Vec::new();
        for (&session, player) in &sim.players {
            let feet = player.position.to_array();
            for &(mob, at, everywhere, dead) in &mobs {
                let distance = flat(feet, at);
                if sim.sights.sees(session, mob) {
                    if !everywhere && distance > leave {
                        changes.push(Change::Drop(session, mob, at));
                    }
                } else if !dead && (everywhere || distance <= enter) {
                    changes.push(Change::Show(session, mob));
                }
            }
        }
        let mut events = Vec::new();
        for change in changes {
            match change {
                Change::Drop(session, mob, position) => {
                    self.sim.sights.drop_mob(session, mob);
                    events.extend(self.sim.drop_casts(session, mob));
                    let gone = WorldEvent::MobRemoved { mob, position };
                    events.push(Outgoing::new(session, gone));
                }
                Change::Show(session, mob) => {
                    self.sim.sights.admit(session, mob);
                    self.sim.tell_casts(session, mob);
                    let mut shown = self.shown_mob(mob, now);
                    shown.extend(self.shown_casts(session, mob));
                    events.extend(shown.into_iter().map(|event| Outgoing::new(session, event)));
                }
            }
        }
        events
    }
}

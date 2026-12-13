//! Invasions (trvd's event calendar, data/events.yaml `invasions`): while one is on in an Elite or
//! higher adventure world (an event's, or in an Uber world made while none is, the standard one's
//! Shadow Giant, WIKI), its invader comes for each living player every `every`
//! ([`Invasion`]): the world is warned of a point 27 to 42 blocks from the player
//! (`WillSpawnInvader`, which the host tells), and 4 s later the invader is born there, at the
//! zone level, tagged [`INVADER_TAG`], fighting.
//!
//! OBSERVED (aw, 2026-11-26, Turkeytopia): 8 warnings at 5 moments in Elite to U10 worlds, one
//! point per player 27 to 42 blocks away, the invader born 4.0 to 4.05 s after it, an ordinary
//! tiered mob of its prefab, born fighting; the kill moves `InvadersKilled`. INFERRED: the
//! service's 300 s the period (6 of 11 stays of 138 to 280 s saw none) and its 0x142 360 s
//! the invader's lifetime, after which it goes. Ours: the first warning one period after the
//! world's invasion begins, the point at the player's height (its birth sets it on the ground),
//! the tag's name, no `invasion_explosion` spawn.
//!
//! The Shores of the Everdark's Shadow Colosseum runs an invasion as its quest (data/everdark.yaml
//! `colosseum`; OBSERVED c1101b conn 8, one run): its one Cursed Skull ([`crate::skulls`]) stands
//! at its kit's quest spot, which is its boss spot, and a player's interaction starts it. From
//! then the world is warned of a point within `reach` of the skull every `every_ms`
//! ([`InvasionEvent::Warned`], told on the world's `invasion` service), and `warning_ms` later an
//! invader of the quest is born there, fighting, with an `invasion_explosion`
//! ([`InvasionEvent::Exploded`]); each wave's first a Darknik Warbot while they are due. Once
//! `golems` of them died and `survive_s` passed since the start (WIKI), the quest has ended as a
//! boss's: the Colosseum is cleared, the Everdark Vault ([`crate::dungeon_runs::Prop::InvasionVault`])
//! stands at the quest's rewards point, locked for the players in it ([`crate::locks`]), and the
//! tiny quest offer beside it. Ours: the invaders still alive stay; a wipe takes them away and arms
//! the skull again, as the Cursed Skulls' does.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::{debug, warn};

use crate::data::MobId;
use crate::dungeon_runs::{Prop, RunKey, RunProp, stand};
use crate::dungeons::PlacedDungeon;
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::instance::Instance;
use crate::mobs::MobRole;
use crate::registry::Registry;
use crate::skulls::{Running, changed};
use crate::worlds::everdark::Colosseum;
use libretrv_store::WorldId;

/// The tag an invader carries beside its seed's (INFERRED: a 7-byte tag on the 6 invaders seen,
/// masked; ours its text), by which its kill moves `InvadersKilled`.
pub const INVADER_TAG: &str = "invader";

/// From the warning to the birth (OBSERVED, 4.01 to 4.05 s at 5 of 5 moments).
const WARNING: Duration = Duration::from_secs(4);

/// How long an invader lives unkilled (INFERRED: its 0x142 f0 360.0).
const LIFETIME: Duration = Duration::from_secs(360);

/// How far from its player an invader comes, horizontally (OBSERVED: 27.3 to 41.9 blocks).
const NEAREST: f32 = 27.0;
const FARTHEST: f32 = 42.0;

/// An invasion on in a world: the data's mob that invades and how often.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invasion {
    /// The invader.
    pub kind: MobId,
    /// The time between two warnings.
    pub every: Duration,
}

/// A world's invasion as it runs ([`Instance::invading`]).
#[derive(Debug)]
pub(crate) struct Invading {
    invasion: Invasion,
    /// The next warnings' time.
    next: Instant,
    /// The points warned of, each with its birth's time.
    warned: Vec<(Instant, [f32; 3])>,
    /// The invaders alive, each with its birth's time.
    invaders: Vec<(EntityId, Instant)>,
    dice: u64,
}

/// What an invasion's tick did ([`Registry::tick_invasion`]).
#[derive(Debug, Default)]
pub struct InvasionTick {
    /// The points warned of, each told to the world as `WillSpawnInvader` by the host.
    pub warned: Vec<[f32; 3]>,
    /// The invaders born.
    pub born: Vec<EntityId>,
    /// What their births and the old ones' leaving tell.
    pub events: Vec<Outgoing>,
}

impl Registry {
    /// `world`'s invasion from `now` on, none for `None`; one already on as `invasion` runs on.
    /// Nothing for a world not loaded.
    pub fn set_invasion(&mut self, world: WorldId, invasion: Option<Invasion>, now: Instant) {
        if let Some(instance) = self.instance_mut(world) {
            instance.set_invasion(invasion, now);
        }
    }

    /// Whether `world` runs an invasion.
    #[must_use]
    pub fn invaded(&self, world: WorldId) -> bool {
        self.instance(world)
            .is_some_and(|instance| instance.invading.is_some())
    }

    /// `world`'s invasion brought up to `now` (module docs): its old invaders gone, the invaders
    /// warned of born, and new points warned of when its time came.
    pub fn tick_invasion(&mut self, world: WorldId, now: Instant) -> InvasionTick {
        self.instance_mut(world)
            .map(|instance| instance.tick_invasion(now))
            .unwrap_or_default()
    }
}

impl Instance {
    fn set_invasion(&mut self, invasion: Option<Invasion>, now: Instant) {
        let same = |running: &Invading| Some(running.invasion) == invasion;
        if self.invading.as_ref().is_some_and(same) {
            return;
        }
        self.invading = invasion.map(|invasion| Invading {
            invasion,
            next: now + invasion.every,
            warned: Vec::new(),
            invaders: Vec::new(),
            dice: crate::worldgen::mix(self.id().0.cast_unsigned() ^ 0x1A7A_D3D0),
        });
    }

    fn tick_invasion(&mut self, now: Instant) -> InvasionTick {
        let mut tick = InvasionTick::default();
        let Some(mut invading) = self.invading.take() else {
            return tick;
        };
        // Those whose time ran out go; the dead are the kill's.
        let (old, kept): (Vec<_>, Vec<_>) = (invading.invaders.drain(..))
            .filter(|(mob, _)| self.sim.ents.brain.contains_key(mob))
            .partition(|(_, born)| *born + LIFETIME <= now);
        invading.invaders = kept;
        let mut removed = Vec::new();
        for (mob, _) in old {
            tick.events.extend(self.sim.drop_ability_entities_of(mob));
            if let Some(position) = self.sim.remove_mob(mob, now) {
                removed.push(WorldEvent::MobRemoved { mob, position });
            }
        }
        tick.events.extend(self.sim.to_all_each(&removed));
        // The points warned of whose time came.
        let (due, later): (Vec<_>, Vec<_>) =
            (invading.warned.drain(..)).partition(|(at, _)| *at <= now);
        invading.warned = later;
        let level = self
            .adventure_ground()
            .map(|ground| ground.world().tier.get());
        if let Some(level) = level.filter(|_| !due.is_empty()) {
            let mut seed = self
                .content()
                .mob_seed(invading.invasion.kind, level, MobRole::Normal);
            if !seed.tags.iter().any(|tag| tag == INVADER_TAG) {
                seed.tags.push(INVADER_TAG.to_owned());
            }
            for (_, at) in due {
                let home = at.map(|axis| axis.floor() as i32);
                let view = self.born(&seed, at, home, 0.0, now);
                tick.events.extend(self.birth_told(&view, now));
                let activate = now + crate::dungeon_runs::ACTIVATE_AFTER;
                self.runs.activations.push((activate, view.entity, true));
                invading.invaders.push((view.entity, now));
                tick.born.push(view.entity);
            }
            tick.events.extend(self.tell_world_health());
        }
        // A point for each living player when the time came.
        if now >= invading.next {
            invading.next = now + invading.invasion.every;
            let players = self.sim.players.values();
            let living = players.filter(|player| player.death.is_none());
            let at: Vec<[f32; 3]> = living.map(|player| player.position.to_array()).collect();
            for feet in at {
                invading.dice = crate::worldgen::mix(invading.dice);
                let unit = |bits: u64| (bits >> 11) as f32 / (1_u64 << 53) as f32;
                let angle = unit(invading.dice) * std::f32::consts::TAU;
                let reach = NEAREST + unit(invading.dice.rotate_left(29)) * (FARTHEST - NEAREST);
                let x = (feet[0] + angle.cos() * reach).floor() + 0.5;
                let z = (feet[2] + angle.sin() * reach).floor() + 0.5;
                let point = [x, feet[1].floor() + 1.0, z];
                invading.warned.push((now + WARNING, point));
                tick.warned.push(point);
            }
        }
        if !tick.warned.is_empty() || !tick.born.is_empty() {
            debug!(
                world = %self.id(),
                warned = tick.warned.len(),
                born = tick.born.len(),
                "an invasion's tick"
            );
        }
        self.invading = Some(invading);
        tick
    }
}

/// The Shadow Colosseum's data when `dungeon` is it (module docs).
pub(crate) fn colosseum_of(dungeon: &PlacedDungeon) -> Option<&'static Colosseum> {
    let colosseum = &crate::worlds::Everdark::builtin().colosseum;
    (dungeon.kit.name == colosseum.kit).then_some(colosseum)
}

/// The Shadow Colosseum's invasion quest's own wire items (module docs).
#[derive(Debug, Clone, PartialEq)]
pub enum InvasionEvent {
    /// `WillSpawnInvader` of `point` on the world's `invasion` service.
    Warned {
        /// The point.
        point: [f32; 3],
    },
    /// An `invasion_explosion` born with an invader.
    Exploded {
        /// Its entity.
        entity: EntityId,
        /// Its prefab.
        prefab: String,
        /// Where.
        at: [f32; 3],
    },
}

/// What the Colosseum's quest called while it runs: its next warning, the points warned of with
/// their births' times, how many invaders came and the golems among them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Called {
    next: Instant,
    warned: Vec<(Instant, [f32; 3])>,
    born: usize,
    golems: Vec<EntityId>,
    dice: u64,
}

impl Called {
    /// Whether the quest is won by `now` (module docs): its golems dead among `mobs`, the wave's
    /// mobs with whether each died, and its `survive_s` passed since `since`.
    pub(crate) fn won(
        &self,
        colosseum: &Colosseum,
        mobs: &[(EntityId, bool)],
        since: Instant,
        now: Instant,
    ) -> bool {
        let dead = mobs
            .iter()
            .filter(|(mob, died)| *died && self.golems.contains(mob));
        dead.count() >= colosseum.golems && now >= since + Duration::from_secs(colosseum.survive_s)
    }
}

impl Instance {
    /// The Colosseum's skull `prop`, in the dungeon woken at `origin`, starts its quest at `now`
    /// (module docs): its first warning comes at the next tick.
    pub(crate) fn begin_invasion_quest(
        &mut self,
        origin: [i32; 3],
        prop: EntityId,
        now: Instant,
    ) -> Vec<Outgoing> {
        let world = self.id().0.cast_unsigned();
        let run = self.runs.runs.get_mut(&origin);
        let Some(totem) = run.and_then(|run| run.totems.iter_mut().find(|t| t.prop == prop)) else {
            return Vec::new();
        };
        let called = Called {
            next: now,
            warned: Vec::new(),
            born: 0,
            golems: Vec::new(),
            dice: crate::worldgen::mix(world ^ totem.quest.0 ^ 0xC0_1055),
        };
        let wave = Running {
            index: 0,
            mobs: Vec::new(),
            since: now,
            titan: false,
            called: Some(called),
        };
        let change = changed(totem, wave.stage());
        let at = totem.at;
        totem.wave = Some(wave);
        self.runs.started.get_or_insert(now);
        self.runs.next_check = Some(now);
        self.arm(prop, false);
        debug!(world = %self.id(), ?at, "the Colosseum's invasion begins");
        self.quest_told(origin, at, &change)
    }

    /// The Colosseum's quest in the dungeon woken at `origin`, if it runs, brought up to `now`
    /// (module docs): the invaders warned of born, then a new point warned of when its time came.
    pub(crate) fn call_invaders(&mut self, origin: [i32; 3], now: Instant) -> Vec<Outgoing> {
        let run = self.runs.runs.get(&origin);
        let found = run.and_then(|run| {
            run.totems.iter().find_map(|totem| {
                let called = totem.wave.as_ref()?.called.clone()?;
                let colosseum = Arc::clone(totem.skulls.invasion.as_ref()?);
                Some((totem.prop, totem.at, totem.level, colosseum, called))
            })
        });
        let Some((prop, at, level, colosseum, mut called)) = found else {
            return Vec::new();
        };
        let mut told = Vec::new();
        let (due, later): (Vec<_>, Vec<_>) =
            (called.warned.drain(..)).partition(|(when, _)| *when <= now);
        called.warned = later;
        let content = Arc::clone(self.content());
        let mut born = Vec::new();
        for (_, point) in due {
            let prefab = colosseum.invader(called.born, called.golems.len());
            let golem = prefab == colosseum.golem;
            called.born += 1;
            let Some(kind) = content.data.by_prefab(prefab) else {
                warn!(world = %self.id(), prefab, "a Colosseum invader is not in the roster");
                continue;
            };
            let mut seed = content.mob_seed(kind, level, MobRole::Wave);
            if !seed.tags.iter().any(|tag| tag == INVADER_TAG) {
                seed.tags.push(INVADER_TAG.to_owned());
            }
            let home = point.map(|axis| axis.floor() as i32);
            let view = self.born(&seed, point, home, 0.0, now);
            told.extend(self.birth_told(&view, now));
            let activate = now + crate::dungeon_runs::ACTIVATE_AFTER;
            self.runs.activations.push((activate, view.entity, true));
            if golem {
                called.golems.push(view.entity);
            }
            born.push(view.entity);
            let blast = InvasionEvent::Exploded {
                entity: self.sim.ids.next(),
                prefab: colosseum.explosion.clone(),
                at: point,
            };
            told.extend(self.to_all(&WorldEvent::Invasion(blast)));
        }
        if !born.is_empty() {
            told.extend(self.tell_world_health());
        }
        if now >= called.next {
            let every = Duration::from_millis(colosseum.every_ms);
            called.next = (called.next + every).max(now);
            let side = usize::try_from(2 * colosseum.reach + 1).unwrap_or(1);
            let cells = self.wave_places(at, colosseum.reach, side * side);
            called.dice = crate::worldgen::mix(called.dice);
            let pick = usize::try_from(called.dice % cells.len().max(1) as u64).unwrap_or(0);
            let point = stand(cells.get(pick).copied().unwrap_or(at));
            called
                .warned
                .push((now + Duration::from_millis(colosseum.warning_ms), point));
            told.extend(self.to_all(&WorldEvent::Invasion(InvasionEvent::Warned { point })));
        }
        // The dungeons' next look comes by the next call or birth.
        let due = called
            .warned
            .iter()
            .map(|&(at, _)| at)
            .chain([called.next])
            .min();
        if let Some(due) = due {
            let next = self.runs.next_check.map_or(due, |next| next.min(due));
            self.runs.next_check = Some(next);
        }
        let mut change = None;
        if let Some(run) = self.runs.runs.get_mut(&origin) {
            run.mobs.extend(&born);
            let totem = run.totems.iter_mut().find(|totem| totem.prop == prop);
            if let Some(totem) = totem
                && let Some(wave) = &mut totem.wave
            {
                wave.mobs.extend(born.iter().map(|&mob| (mob, false)));
                wave.called = Some(called);
                let stage = (!born.is_empty()).then(|| wave.stage());
                change = stage.map(|stage| changed(totem, stage));
            }
        }
        told.extend(
            change
                .iter()
                .flat_map(|event| self.quest_told(origin, at, event)),
        );
        told
    }

    /// The Colosseum woken at `origin` leaves its tiny quest offer beside its vault at `vault`
    /// (module docs), shown to every player present.
    pub(crate) fn stand_offer(&mut self, origin: [i32; 3], vault: [f32; 3]) -> Vec<Outgoing> {
        let off = crate::worlds::Everdark::builtin().colosseum.offer_at;
        let at = [vault[0] + off[0], vault[1] + off[1], vault[2] + off[2]];
        let id = self.sim.ids.next();
        let entry = RunProp {
            prop: Prop::Offer,
            run: RunKey::Dungeon(origin),
            partner: None,
        };
        self.spawn_prop(id, entry, at);
        let shown = self.prop_shown(id).into_iter();
        shown.flat_map(|event| self.to_all(&event)).collect()
    }
}

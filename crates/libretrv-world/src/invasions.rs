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
//! The Shores of the Everdark's Shadow Colosseum runs an invasion as its quest
//! (data/adventure2/everdark.yaml `colosseum`; OBSERVED c1101b conn 8, one run): its one Cursed
//! Skull ([`crate::skulls`]) stands
//! at its kit's quest spot, which is its boss spot, on the cell the official holds under it
//! (`SKULL_CELL` and its record, `skull_record`; shown before the skull, gone with it), and a
//! player's interaction starts it. Its quest is the official invasion form, not the Cursed
//! Skulls' assault ([`InvasionQuest`], [`InvasionChange`]; trvd's 0x2DC): the client shows
//! "Survive" with the time left and the golems' count, and takes the skull out of sight at the
//! start and shows it again at a wipe itself, finding it through its cell. From then the world is
//! warned of a point every `every_ms` ([`InvasionEvent::Warned`], told on the world's `invasion`
//! service), on the arena's circle at `ring` of its radius from the skull, on its floor
//! (`Instance::arena`; OWNER 2026-12-15, the official points 8 to 47 blocks off), and
//! `warning_ms` later an invader of the quest is born there, fighting, with an `invasion_explosion`
//! ([`InvasionEvent::Exploded`]); each wave's first a Darknik Warbot while they are due. Once
//! `golems` of them died and `survive_s` passed since the start (WIKI), the quest has ended as a
//! boss's: the Colosseum is cleared, the Everdark Vault ([`crate::dungeon_runs::Prop::InvasionVault`])
//! stands at the quest's rewards point, locked for the players in it ([`crate::locks`]), and the
//! tiny quest offer beside it; no portal stands (OBSERVED). The invaders still alive stay and leave
//! the quest's count (OBSERVED); ours: a wipe takes them away and arms the skull again, as the
//! Cursed Skulls' does.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::{debug, warn};

use crate::data::MobId;
use crate::dungeon_runs::{Prop, RunKey, RunProp, stand};
use crate::dungeons::PlacedDungeon;
use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::geom::BlockPos;
use crate::instance::Instance;
use crate::mobs::MobRole;
use crate::registry::Registry;
use crate::skulls::Running;
use crate::worlds::adventure2::Colosseum;
use libretrv_content::kiwi::Cell;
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
    crate::worlds::adventure2::colosseum().filter(|colosseum| dungeon.kit.name == colosseum.kit)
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

/// What the Colosseum's quest names, as its 0x2DC's spawn tells it (module docs): the invaders
/// that come besides its golem, the golem, how many golems must die and how long it lasts.
#[derive(Debug, Clone, PartialEq)]
pub struct InvasionQuest {
    /// The other invaders.
    pub others: Vec<String>,
    /// The golem, whose deaths it counts.
    pub golem: String,
    /// How many golems must die.
    pub golems: usize,
    /// How long it lasts from its start, in seconds.
    pub survive_s: u64,
}

impl InvasionQuest {
    /// The quest of `colosseum`.
    pub(crate) fn of(colosseum: &Colosseum) -> Self {
        Self {
            others: colosseum.others.clone(),
            golem: colosseum.golem.clone(),
            golems: colosseum.golems,
            survive_s: colosseum.survive_s,
        }
    }
}

/// A change of the Colosseum's quest, told as its 0x2DC's (module docs; OBSERVED c1101b conn 8,
/// every change of the one run).
#[derive(Debug, Clone, PartialEq)]
pub enum InvasionChange {
    /// It started at `at`: its skull passes hits and shows its sign; the client takes the skull
    /// out of sight itself (FACT, `FUN_1403c66d0` at the quest's start).
    Started {
        /// When.
        at: Instant,
    },
    /// An invader was called at `at`, a golem when `golem`.
    Called {
        /// When.
        at: Instant,
        /// Whether it is a golem.
        golem: bool,
    },
    /// An invader was born.
    Born {
        /// The invader.
        invader: EntityId,
        /// Its prefab.
        prefab: String,
    },
    /// Invaders died, or went at its end; `golems`, when one of them was a golem, the golems dead
    /// since its start.
    Gone {
        /// The invaders.
        invaders: Vec<EntityId>,
        /// The golems dead.
        golems: Option<usize>,
    },
    /// A wipe or its dungeon's sleep: it waits again, its skull armed and back in sight (FACT,
    /// `FUN_1403c6d50` at the quest's stop).
    Waiting,
    /// As it runs, for a player who comes.
    Running(InvasionState),
}

/// The Colosseum's quest as it runs ([`InvasionChange::Running`]).
#[derive(Debug, Clone, PartialEq)]
pub struct InvasionState {
    /// When it started.
    pub started: Instant,
    /// The last call's time, and the last golem call's.
    pub called: Option<Instant>,
    /// The last golem call's time.
    pub golem_called: Option<Instant>,
    /// The invaders alive, each with its prefab.
    pub invaders: Vec<(EntityId, String)>,
    /// The golems dead.
    pub golems: usize,
}

/// The Colosseum's arena round its skull: the height its players stand at on its floor and the
/// radius of its circle (`Instance::arena`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arena {
    /// The height of the feet on its floor.
    pub feet: i32,
    /// Its radius, from the middle of the skull's cell.
    pub radius: f32,
}

/// The cell the Colosseum's skull stands on while it stands: kind 5, the client's "With Game
/// Object", protected (data bit 30), with its record ([`skull_record`]). OBSERVED c1101b conn 9,
/// the skull's cell in its column; FACT: the client finds a quest's trigger through such a cell at
/// the quest's s0 f2 (`FUN_14082ff80`), and hides it at the quest's start and shows it again at
/// its stop itself (module docs).
pub(crate) const SKULL_CELL: Cell = Cell {
    kind: 5,
    data: 0x4000_0000,
    light: crate::columns::SOLID_LIGHT,
};

/// The record the Colosseum's skull's cell carries in its column: `{0: the skull's prefab, 1: its
/// entity id, 2: ""}` (OBSERVED c1101b conn 9, the record on the skull's cell beside the skull's
/// and its quest's entities; FACT, the client takes a cell's game object from its record,
/// `FUN_14082ff80`).
pub(crate) fn skull_record(prefab: &str, skull: EntityId) -> Vec<u8> {
    use libretrv_content::binfab::{Field, Object, Value, encode_sections};
    let fields = vec![
        Field {
            number: 0,
            value: Value::Bytes(prefab.as_bytes()),
        },
        Field {
            number: 1,
            value: Value::Fixed64(skull.0),
        },
        Field {
            number: 2,
            value: Value::Bytes(b""),
        },
    ];
    encode_sections(&[Object { fields }])
}

/// The rays the arena is measured along ([`Instance::arena`]).
const RAYS: usize = 32;

/// How far a ray runs at most, in blocks (ours: past the official kit's 56-block half width).
const LONGEST_RAY: f32 = 80.0;

/// How far under the skull's feet a ray looks for the floor (ours: the official kit's floor is 4
/// under them).
const FLOOR_DEPTH: i32 = 12;

/// What the Colosseum's quest called while it runs: its next call, the points warned of with
/// their births' times and their invaders, how many invaders it called and the golems among them,
/// the invaders born and the golems among them, and its arena.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Called {
    next: Instant,
    warned: Vec<(Instant, [f32; 3], String)>,
    calls: usize,
    golem_calls: usize,
    last: Option<Instant>,
    last_golem: Option<Instant>,
    born: Vec<(EntityId, String)>,
    golems: Vec<EntityId>,
    arena: Option<Arena>,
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
        self.golems_dead(mobs) >= colosseum.golems
            && now >= since + Duration::from_secs(colosseum.survive_s)
    }

    /// How many golems died among `mobs`.
    fn golems_dead(&self, mobs: &[(EntityId, bool)]) -> usize {
        let dead = mobs
            .iter()
            .filter(|(mob, died)| *died && self.golems.contains(mob));
        dead.count()
    }

    /// The change that `gone` of `mobs` died or went (they are marked died in `mobs`).
    pub(crate) fn gone(&self, gone: Vec<EntityId>, mobs: &[(EntityId, bool)]) -> InvasionChange {
        let golem = gone.iter().any(|mob| self.golems.contains(mob));
        InvasionChange::Gone {
            invaders: gone,
            golems: golem.then(|| self.golems_dead(mobs)),
        }
    }

    /// The quest as it runs, started at `started`, `mobs` its wave's.
    pub(crate) fn state(&self, started: Instant, mobs: &[(EntityId, bool)]) -> InvasionState {
        let alive = |mob: &EntityId| mobs.iter().any(|(m, died)| m == mob && !died);
        InvasionState {
            started,
            called: self.last,
            golem_called: self.last_golem,
            invaders: (self.born.iter().filter(|(mob, _)| alive(mob)).cloned()).collect(),
            golems: self.golems_dead(mobs),
        }
    }
}

impl Instance {
    /// The Colosseum's skull `prop`, in the dungeon woken at `origin`, starts its quest at `now`
    /// (module docs), with its first call.
    pub(crate) fn begin_invasion_quest(
        &mut self,
        origin: [i32; 3],
        prop: EntityId,
        now: Instant,
    ) -> Vec<Outgoing> {
        let world = self.id().0.cast_unsigned();
        let run = self.runs.runs.get(&origin);
        let Some(totem) = run.and_then(|run| run.totems.iter().find(|t| t.prop == prop)) else {
            return Vec::new();
        };
        let (at, quest) = (totem.at, totem.quest);
        let arena = self.arena(at);
        let called = Called {
            next: now,
            warned: Vec::new(),
            calls: 0,
            golem_calls: 0,
            last: None,
            last_golem: None,
            born: Vec::new(),
            golems: Vec::new(),
            arena,
            dice: crate::worldgen::mix(world ^ quest.0 ^ 0xC0_1055),
        };
        let wave = Running {
            index: 0,
            mobs: Vec::new(),
            since: now,
            titan: false,
            called: Some(called),
        };
        let run = self.runs.runs.get_mut(&origin);
        if let Some(totem) = run.and_then(|run| run.totems.iter_mut().find(|t| t.prop == prop)) {
            totem.wave = Some(wave);
        }
        self.runs.started.get_or_insert(now);
        self.runs.next_check = Some(now);
        self.arm(prop, false);
        debug!(world = %self.id(), ?at, ?arena, "the Colosseum's invasion begins");
        let started = WorldEvent::InvasionChanged {
            quest,
            totem: prop,
            change: InvasionChange::Started { at: now },
        };
        let mut told = self.quest_told(origin, at, &started);
        told.extend(self.call_invaders(origin, now));
        told
    }

    /// The Colosseum's quest in the dungeon woken at `origin`, if it runs, brought up to `now`
    /// (module docs): the invaders warned of born, then a new point warned of when its time came.
    pub(crate) fn call_invaders(&mut self, origin: [i32; 3], now: Instant) -> Vec<Outgoing> {
        let run = self.runs.runs.get(&origin);
        let found = run.and_then(|run| {
            run.totems.iter().find_map(|totem| {
                let called = totem.wave.as_ref()?.called.clone()?;
                let colosseum = Arc::clone(totem.skulls.invasion.as_ref()?);
                Some((
                    totem.prop,
                    totem.quest,
                    totem.at,
                    totem.level,
                    colosseum,
                    called,
                ))
            })
        });
        let Some((prop, quest, at, level, colosseum, mut called)) = found else {
            return Vec::new();
        };
        let mut told = Vec::new();
        let mut changes = Vec::new();
        let (due, later): (Vec<_>, Vec<_>) =
            (called.warned.drain(..)).partition(|(when, ..)| *when <= now);
        called.warned = later;
        let content = Arc::clone(self.content());
        let mut born = Vec::new();
        for (_, point, prefab) in due {
            let Some(kind) = content.data.by_prefab(&prefab) else {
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
            if prefab == colosseum.golem {
                called.golems.push(view.entity);
            }
            called.born.push((view.entity, prefab.clone()));
            born.push(view.entity);
            changes.push(InvasionChange::Born {
                invader: view.entity,
                prefab,
            });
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
            let prefab = colosseum
                .invader(called.calls, called.golem_calls)
                .to_owned();
            let golem = prefab == colosseum.golem;
            called.calls += 1;
            called.last = Some(now);
            if golem {
                called.golem_calls += 1;
                called.last_golem = Some(now);
            }
            called.dice = crate::worldgen::mix(called.dice);
            let point = self.ring_point(at, called.arena, colosseum.ring, called.dice);
            let birth = now + Duration::from_millis(colosseum.warning_ms);
            called.warned.push((birth, point, prefab));
            told.extend(self.to_all(&WorldEvent::Invasion(InvasionEvent::Warned { point })));
            changes.push(InvasionChange::Called { at: now, golem });
        }
        // The dungeons' next look comes by the next call or birth.
        let due = called
            .warned
            .iter()
            .map(|&(at, ..)| at)
            .chain([called.next])
            .min();
        if let Some(due) = due {
            let next = self.runs.next_check.map_or(due, |next| next.min(due));
            self.runs.next_check = Some(next);
        }
        if let Some(run) = self.runs.runs.get_mut(&origin) {
            run.mobs.extend(&born);
            let totem = run.totems.iter_mut().find(|totem| totem.prop == prop);
            if let Some(wave) = totem.and_then(|totem| totem.wave.as_mut()) {
                wave.mobs.extend(born.iter().map(|&mob| (mob, false)));
                wave.called = Some(called);
            }
        }
        for change in changes {
            let event = WorldEvent::InvasionChanged {
                quest,
                totem: prop,
                change,
            };
            told.extend(self.quest_told(origin, at, &event));
        }
        told
    }

    /// The arena round the Colosseum's skull at `at` (module docs), from the world's cells: each
    /// of [`RAYS`] rays from the middle of the skull's cell runs over cells a player stands on, at
    /// most [`FLOOR_DEPTH`] under the skull's feet and not above them, and ends at the first other
    /// or at a rise of more than a step (the wall; through a gate it runs on). The radius is the rays' median, so the gates' do not
    /// count; the floor the most common top the rays crossed in the circle's outer half, past the
    /// skull's dais. `None` where no ray leaves the skull.
    pub(crate) fn arena(&self, at: [i32; 3]) -> Option<Arena> {
        let open = self.is_open();
        let solid = |x, y, z| {
            let cell = self.cell_at(BlockPos::new(x, y, z), open);
            cell.is_some_and(|cell| cell.is_solid())
        };
        let [cx, cy, cz] = at;
        // The top a player stands on in the column, if any.
        let top = |x: i32, z: i32| {
            let tops = (cy - FLOOR_DEPTH..cy).rev();
            let mut tops = tops.filter(|&y| solid(x, y, z) && !solid(x, y + 1, z));
            let y = tops.next()?;
            (!solid(x, y + 2, z)).then_some(y)
        };
        let mut rays = Vec::with_capacity(RAYS);
        for ray in 0..RAYS {
            let angle = ray as f32 * std::f32::consts::TAU / RAYS as f32;
            let (dx, dz) = (angle.cos(), angle.sin());
            let mut crossed: Vec<(f32, i32)> = Vec::new();
            let mut length = LONGEST_RAY;
            let mut step = 1.0;
            while step < LONGEST_RAY {
                let x = (cx as f32 + 0.5 + dx * step).floor() as i32;
                let z = (cz as f32 + 0.5 + dz * step).floor() as i32;
                let last = crossed.last().map(|&(_, y)| y);
                // A rise of more than a step is the wall, as no top is.
                match top(x, z).filter(|&y| last.is_none_or(|last| y <= last + 1)) {
                    Some(y) => crossed.push((step, y)),
                    None => {
                        length = step;
                        break;
                    }
                }
                step += 0.5;
            }
            rays.push((length, crossed));
        }
        let mut lengths: Vec<f32> = rays.iter().map(|(length, _)| *length).collect();
        lengths.sort_by(f32::total_cmp);
        let radius = lengths[RAYS / 2];
        if radius <= 1.0 {
            return None;
        }
        let mut tops: Vec<i32> = (rays.iter())
            .flat_map(|(_, crossed)| crossed.iter())
            .filter(|(step, _)| *step >= radius / 2.0)
            .map(|&(_, y)| y)
            .collect();
        tops.sort_unstable();
        let floor = (tops.chunk_by(|a, b| a == b))
            .max_by_key(|run| run.len())
            .map(|run| run[0])?;
        Some(Arena {
            feet: floor + 1,
            radius,
        })
    }

    /// A point warned of round the Colosseum's skull at `at` (module docs): on the floor of its
    /// `arena`, `ring` of its radius from the middle of the skull's cell, in the direction `dice`
    /// draws or the next of [`RAYS`] where a player stands there; a cell's middle at the feet.
    /// Without an arena, the skull's cell.
    fn ring_point(&self, at: [i32; 3], arena: Option<Arena>, ring: f32, dice: u64) -> [f32; 3] {
        let Some(arena) = arena else {
            return stand(at);
        };
        let open = self.is_open();
        let solid = |x, y, z| {
            let cell = self.cell_at(BlockPos::new(x, y, z), open);
            cell.is_some_and(|cell| cell.is_solid())
        };
        let unit = (dice >> 11) as f32 / (1_u64 << 53) as f32;
        let first = unit * std::f32::consts::TAU;
        let reach = arena.radius * ring;
        let cell = |k: usize| {
            let angle = first + k as f32 * std::f32::consts::TAU / RAYS as f32;
            let x = (at[0] as f32 + 0.5 + angle.cos() * reach).floor() as i32;
            let z = (at[2] as f32 + 0.5 + angle.sin() * reach).floor() as i32;
            [x, arena.feet, z]
        };
        let stands =
            |&[x, y, z]: &[i32; 3]| solid(x, y - 1, z) && !solid(x, y, z) && !solid(x, y + 1, z);
        let found = (0..RAYS).map(cell).find(stands);
        stand(found.unwrap_or_else(|| cell(0)))
    }

    /// The Colosseum's quest of the totem `prop` ended (module docs): its invaders still alive
    /// among `mobs`, its wave's, leave its count, told to its column's holders; they stay in the
    /// world (OBSERVED c1101b conn 8: the last one left the quest's f10 with its end and was not
    /// removed).
    pub(crate) fn end_invasion(
        &self,
        origin: [i32; 3],
        (prop, quest, at): (EntityId, EntityId, [i32; 3]),
        mobs: &[(EntityId, bool)],
    ) -> Vec<Outgoing> {
        let ents = &self.sim.ents;
        let alive = |mob: &EntityId| ents.brain.contains_key(mob) && !ents.dead(*mob);
        let left: Vec<EntityId> = (mobs.iter().map(|&(mob, _)| mob)).filter(alive).collect();
        if left.is_empty() {
            return Vec::new();
        }
        let gone = WorldEvent::InvasionChanged {
            quest,
            totem: prop,
            change: InvasionChange::Gone {
                invaders: left,
                golems: None,
            },
        };
        self.quest_told(origin, at, &gone)
    }

    /// The Colosseum's skull `skull` stands on the cell `at` (module docs): the cell shown there
    /// [`SKULL_CELL`] with the record that names it ([`skull_record`]), told to every player
    /// present that holds its column, before the skull's spawn; `None`, it went and the world's
    /// cell is shown again.
    pub(crate) fn stand_skull_cell(
        &mut self,
        at: [i32; 3],
        skull: Option<EntityId>,
    ) -> Vec<Outgoing> {
        let pos = BlockPos::from(at);
        match skull {
            Some(skull) => {
                let prefab = self.content().data.prop_prefab(Prop::Skulls);
                let record = skull_record(prefab, skull);
                self.set_bodies.set(pos, Arc::from(record));
                self.set_anchor(pos, Some(SKULL_CELL))
            }
            None => {
                self.set_bodies.remove(pos);
                self.set_anchor(pos, None)
            }
        }
    }

    /// The Colosseum woken at `origin` leaves its tiny quest offer beside its vault at `vault`
    /// (module docs), shown to every player present.
    pub(crate) fn stand_offer(&mut self, origin: [i32; 3], vault: [f32; 3]) -> Vec<Outgoing> {
        let Some(colosseum) = crate::worlds::adventure2::colosseum() else {
            return Vec::new();
        };
        let off = colosseum.offer_at;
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

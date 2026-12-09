//! The delve_service 0x3ac model, its dirty fields and their deltas (D0b; plan D0b, exe.md "Delve
//! service 0x3ac").
//!
//! [`DelveService`] holds the service's values twice: as they are now and as its players hold
//! them (what its entry and the deltas since told). A unit changes the values; a flush
//! ([`DelveService::take_deltas`], `hooks::flush_service`) compares the two and gives what
//! differs as [`ServiceDelta`]s, so a field goes out only when its value changed, whatever was set
//! in between. The deltas' forms (exe.md; OBSERVED, the delve captures):
//!
//! - f0 and f1 grow by appends: the count, the reset at the first new index (`reset@k`), the new
//!   elements whole ([`ServiceChange::SpawnsAppended`], [`ServiceChange::TiersAppended`]);
//! - their elements change in place by index, the changed fields alone, a tier's players
//!   (T.f6, a `bigmap`) by op 1 for a new one and op 2 for a changed one
//!   ([`ServiceChange::SpawnsChanged`], [`ServiceChange::TiersChanged`]);
//! - f3 (the requirement tree, polymorphic), f9 (the deltaliths), f17 (the rooms) and f19 go
//!   whole, a vector in them from its reset at 0;
//! - the other fields alone ([`ServiceChange::Scalars`]).
//!
//! A value an element holds at the schema's default is left out of a fresh element, as the
//! official server left it out. The world crate holds no schema: trvd's
//! `protocol::delves::service` writes the deltas, and its test pins their bytes.

use super::{DelveOrder, WorldData};
use crate::events::EntityId;

/// A field value of the service, as its schema types it.
#[derive(Debug, Clone, PartialEq)]
pub enum SVal {
    /// `int` and `enum`.
    Int(i64),
    /// `bool`.
    Bool(bool),
    /// `float`.
    F32(f32),
    /// `double`.
    F64(f64),
    /// `int64` and `uint64`: eight bytes.
    I64(i64),
    /// `string`.
    Str(String),
    /// An `array` of strings.
    Strs(Vec<String>),
    /// `coordinate`.
    Coord([i32; 3]),
}

/// Numbered fields.
pub type Fields = Vec<(u64, SVal)>;

/// The fields of `now` that differ from `was` (every field of both lists, in `now`'s order).
fn changed(was: &Fields, now: &Fields) -> Fields {
    now.iter()
        .filter(|(num, value)| was.iter().find(|(n, _)| n == num).map(|(_, v)| v) != Some(value))
        .cloned()
        .collect()
}

/// `all` without the fields at their defaults `defaults`.
fn set_only(all: Fields, defaults: &Fields) -> Fields {
    all.into_iter()
        .filter(|field| !defaults.contains(field))
        .collect()
}

/// f0's element, `DelveSpawnData`: one path creature group.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SpawnRow {
    /// f0: the prefab.
    pub prefab: String,
    /// f1: its tags (`fragile`, `delveAntumbral`, the modifier tags).
    pub tags: Vec<String>,
    /// f2: its tier.
    pub tier: i64,
    /// f3: how many were killed.
    pub killed: i64,
    /// f4: how many there are.
    pub total: i64,
    /// f5: a boss's.
    pub boss: bool,
}

impl SpawnRow {
    /// Every field.
    #[must_use]
    pub fn all_fields(&self) -> Fields {
        vec![
            (0, SVal::Str(self.prefab.clone())),
            (1, SVal::Strs(self.tags.clone())),
            (2, SVal::Int(self.tier)),
            (3, SVal::Int(self.killed)),
            (4, SVal::Int(self.total)),
            (5, SVal::Bool(self.boss)),
        ]
    }

    /// The fields a fresh element writes: those off the schema's defaults.
    #[must_use]
    pub fn fields(&self) -> Fields {
        set_only(self.all_fields(), &Self::default().all_fields())
    }
}

/// T.f6's value, `DelvePlayerData`: one player's presence and scores in a tier.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerData {
    /// f0: the player's entity id (default -1).
    pub player: i64,
    /// f1: its presence so far, ms (FACT, exe.md presence).
    pub presence_ms: i64,
    /// f2: Unix ms it came, nonzero while present (FACT).
    pub entered_ms: i64,
    /// f3 (default 1500.0; INFERRED a rating before the run).
    pub f3: f32,
    /// f4 (default 1500.0; INFERRED a rating after it).
    pub f4: f32,
    /// f5 (default -1).
    pub f5: i64,
    /// f6 (default -1).
    pub f6: i64,
    /// f7, a `uint` (default 4294967295).
    pub f7: i64,
    /// f8, a `uint` (default 4294967295).
    pub f8: i64,
    /// f9, a `uint` (default 0).
    pub f9: i64,
    /// f10 (default 1.0).
    pub f10: f32,
    /// f11 (default 1.0).
    pub f11: f32,
    /// f12 (default 1.0).
    pub f12: f32,
    /// f13 (default 0).
    pub f13: i64,
    /// f14 (default 0).
    pub f14: i64,
}

impl Default for PlayerData {
    fn default() -> Self {
        Self {
            player: -1,
            presence_ms: 0,
            entered_ms: 0,
            f3: 1500.0,
            f4: 1500.0,
            f5: -1,
            f6: -1,
            f7: i64::from(u32::MAX),
            f8: i64::from(u32::MAX),
            f9: 0,
            f10: 1.0,
            f11: 1.0,
            f12: 1.0,
            f13: 0,
            f14: 0,
        }
    }
}

impl PlayerData {
    /// The player `player`'s, every other field at its default.
    #[must_use]
    pub fn of(player: EntityId) -> Self {
        Self {
            player: player.0.cast_signed(),
            ..Self::default()
        }
    }

    /// Every field.
    #[must_use]
    pub fn all_fields(&self) -> Fields {
        vec![
            (0, SVal::I64(self.player)),
            (1, SVal::I64(self.presence_ms)),
            (2, SVal::I64(self.entered_ms)),
            (3, SVal::F32(self.f3)),
            (4, SVal::F32(self.f4)),
            (5, SVal::Int(self.f5)),
            (6, SVal::Int(self.f6)),
            (7, SVal::Int(self.f7)),
            (8, SVal::Int(self.f8)),
            (9, SVal::Int(self.f9)),
            (10, SVal::F32(self.f10)),
            (11, SVal::F32(self.f11)),
            (12, SVal::F32(self.f12)),
            (13, SVal::Int(self.f13)),
            (14, SVal::Int(self.f14)),
        ]
    }

    /// The fields a fresh entry writes: those off the schema's defaults.
    #[must_use]
    pub fn fields(&self) -> Fields {
        set_only(self.all_fields(), &Self::default().all_fields())
    }
}

/// f1's element, `DelveTierData`: one tier reached.
#[derive(Debug, Clone, PartialEq)]
pub struct TierRecord {
    /// f0: Unix ms the path began.
    pub path_start_ms: i64,
    /// f1: Unix ms it ended.
    pub path_end_ms: i64,
    /// f2: Unix ms the boss fight began.
    pub boss_start_ms: i64,
    /// f3: Unix ms it ended.
    pub boss_end_ms: i64,
    /// f4: the tier id (default -1).
    pub tier: i64,
    /// f5: an entity the client resolves (default -1; INFERRED the boss or the portal).
    pub entity: i64,
    /// f6: the players, by their entity ids (the map's key is the id).
    pub players: Vec<PlayerData>,
    /// f8 (default 0.5).
    pub f8: f32,
    /// f9: the lair's cell (INFERRED; default 0, 0, 0).
    pub f9: [i32; 3],
    /// f10 (default 0.5; INFERRED the boss's health taken).
    pub f10: f32,
    /// f11: the music state.
    pub music: String,
}

impl Default for TierRecord {
    fn default() -> Self {
        Self {
            path_start_ms: 0,
            path_end_ms: 0,
            boss_start_ms: 0,
            boss_end_ms: 0,
            tier: -1,
            entity: -1,
            players: Vec::new(),
            f8: 0.5,
            f9: [0; 3],
            f10: 0.5,
            music: String::new(),
        }
    }
}

impl TierRecord {
    /// Every field but f6 (the players) and f7 (the accomplishments, which no unit keeps yet).
    #[must_use]
    pub fn all_fields(&self) -> Fields {
        vec![
            (0, SVal::I64(self.path_start_ms)),
            (1, SVal::I64(self.path_end_ms)),
            (2, SVal::I64(self.boss_start_ms)),
            (3, SVal::I64(self.boss_end_ms)),
            (4, SVal::Int(self.tier)),
            (5, SVal::I64(self.entity)),
            (8, SVal::F32(self.f8)),
            (9, SVal::Coord(self.f9)),
            (10, SVal::F32(self.f10)),
            (11, SVal::Str(self.music.clone())),
        ]
    }

    /// The fields a fresh element writes: those off the schema's defaults (f9's default the
    /// origin, ours: the coordinate's).
    #[must_use]
    pub fn fields(&self) -> Fields {
        set_only(self.all_fields(), &Self::default().all_fields())
    }

    /// The player `player`'s record, if it has one.
    #[must_use]
    pub fn player(&self, player: EntityId) -> Option<&PlayerData> {
        let id = player.0.cast_signed();
        self.players.iter().find(|data| data.player == id)
    }

    /// The player `player`'s record, made at its defaults when it has none.
    pub fn player_mut(&mut self, player: EntityId) -> &mut PlayerData {
        let id = player.0.cast_signed();
        let at = match self.players.iter().position(|data| data.player == id) {
            Some(at) => at,
            None => {
                self.players.push(PlayerData::of(player));
                self.players.len() - 1
            }
        };
        &mut self.players[at]
    }
}

/// A requirement node of f3's tree (exe.md "Objectives"): a polymorphic object, its key and its
/// own fields; a set node (`setall`, `setany`, `setnone`) holds its children in its own f0.
#[derive(Debug, Clone, PartialEq)]
pub struct Requirement {
    /// Its key (`setall`, `checkpoints`, `crowd`, `monoliths`, `bossphase`, ...).
    pub key: String,
    /// Its own fields (its class's second section), its children aside.
    pub fields: Fields,
    /// A set node's children; empty for a leaf.
    pub children: Vec<Requirement>,
}

impl Requirement {
    /// A leaf `key` with its own `fields`.
    #[must_use]
    pub fn leaf(key: &str, fields: Fields) -> Self {
        Self {
            key: key.to_owned(),
            fields,
            children: Vec::new(),
        }
    }

    /// `setall` of `children`: every one.
    #[must_use]
    pub fn set_all(children: Vec<Self>) -> Self {
        Self::set("setall", children)
    }

    /// `setany` of `children`: one of them.
    #[must_use]
    pub fn set_any(children: Vec<Self>) -> Self {
        Self::set("setany", children)
    }

    /// `setnone` of `children`: none of them.
    #[must_use]
    pub fn set_none(children: Vec<Self>) -> Self {
        Self::set("setnone", children)
    }

    fn set(key: &str, children: Vec<Self>) -> Self {
        Self {
            key: key.to_owned(),
            fields: Vec::new(),
            children,
        }
    }

    /// `checkpoints`: `rooms` rooms to empty (f0; OBSERVED 5 in run 1's tier 0).
    #[must_use]
    pub fn checkpoints(rooms: i64) -> Self {
        Self::leaf("checkpoints", vec![(0, SVal::Int(rooms))])
    }

    /// `crowd`: a share `fraction` of the players within `radius` of the skull pile (f0, f1;
    /// OBSERVED 0.25 and 30.0).
    #[must_use]
    pub fn crowd(fraction: f32, radius: f32) -> Self {
        Self::leaf(
            "crowd",
            vec![(0, SVal::F32(fraction)), (1, SVal::F32(radius))],
        )
    }

    /// `monoliths`: the monoliths left (service f11).
    #[must_use]
    pub fn monoliths() -> Self {
        Self::leaf("monoliths", Vec::new())
    }

    /// `bossphase`.
    #[must_use]
    pub fn boss_phase() -> Self {
        Self::leaf("bossphase", Vec::new())
    }

    /// `interphasepostpath`.
    #[must_use]
    pub fn post_path() -> Self {
        Self::leaf("interphasepostpath", Vec::new())
    }

    /// `interphasepostbosscontinue`.
    #[must_use]
    pub fn post_boss_continue() -> Self {
        Self::leaf("interphasepostbosscontinue", Vec::new())
    }

    /// `interphasepostbossstopped`.
    #[must_use]
    pub fn post_boss_stopped() -> Self {
        Self::leaf("interphasepostbossstopped", Vec::new())
    }
}

/// f17's element: one room of the path (exe.md f17).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Room {
    /// f0: its least corner.
    pub min: [i32; 3],
    /// f1: its greatest corner.
    pub max: [i32; 3],
    /// f2: its id.
    pub id: i64,
    /// f3: its distance index.
    pub distance: i64,
    /// f4: its creature key (`$DelvePathCreature_*`).
    pub creature: String,
    /// f5: its modifier key (`$DelveCreatureMod_*`).
    pub modifier: String,
    /// f6.
    pub f6: String,
    /// f7: cleared.
    pub cleared: bool,
}

impl Room {
    /// Every field.
    #[must_use]
    pub fn all_fields(&self) -> Fields {
        vec![
            (0, SVal::Coord(self.min)),
            (1, SVal::Coord(self.max)),
            (2, SVal::Int(self.id)),
            (3, SVal::Int(self.distance)),
            (4, SVal::Str(self.creature.clone())),
            (5, SVal::Str(self.modifier.clone())),
            (6, SVal::Str(self.f6.clone())),
            (7, SVal::Bool(self.cleared)),
        ]
    }

    /// The fields its element writes: those off the schema's defaults (a coordinate always).
    #[must_use]
    pub fn fields(&self) -> Fields {
        let defaults = Self::default().all_fields();
        let coordinate = |num: &u64| *num <= 1;
        (self.all_fields().into_iter())
            .filter(|field| coordinate(&field.0) || !defaults.contains(field))
            .collect()
    }
}

/// f17: the path's rooms and their count.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rooms {
    /// f0.
    pub rooms: Vec<Room>,
    /// f1: the count the HUD shows (12 in run 1).
    pub count: i64,
}

/// f19: the path-pulse timer (exe.md f19).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pulse {
    /// f0: the tier (-1 off).
    pub tier: i64,
    /// f1.
    pub f1: bool,
    /// f2.
    pub f2: bool,
    /// f3.
    pub f3: String,
    /// f4.
    pub f4: String,
}

/// The service's single fields: f2, f4 to f8, f10 to f16, f18 and f20 to f22 (exe.md).
#[derive(Debug, Clone, PartialEq)]
pub struct Scalars {
    /// f2: the current tier's index into f1 (default -1).
    pub index: i64,
    /// f4: the timer's timepoint, world seconds.
    pub timer: f64,
    /// f5: the tier's name key.
    pub tier_name: String,
    /// f6: the zone level's key.
    pub zone_level: String,
    /// f7: the depth.
    pub depth: i64,
    /// f8 (1 in private runs).
    pub private: bool,
    /// f10: the rooms cleared.
    pub rooms_cleared: i64,
    /// f11: the monoliths left (255 none; default 255).
    pub monoliths_left: i64,
    /// f12: the creation type (default -1).
    pub mode: i64,
    /// f13: the world's shutdown timepoint (default f64::MAX).
    pub shutdown: f64,
    /// f14: the tier's deadline.
    pub deadline: f64,
    /// f15: the boss phase on.
    pub boss_phase: bool,
    /// f16: the path phase on.
    pub path_phase: bool,
    /// f18 (default true).
    pub f18: bool,
    /// f20: the tier's origin x.
    pub tier_origin: i64,
    /// f21 (default 12.0).
    pub f21: f32,
    /// f22 (default 12.0).
    pub f22: f32,
}

impl Default for Scalars {
    fn default() -> Self {
        Self {
            index: -1,
            timer: 0.0,
            tier_name: String::new(),
            zone_level: String::new(),
            depth: 0,
            private: false,
            rooms_cleared: 0,
            monoliths_left: 255,
            mode: -1,
            shutdown: f64::MAX,
            deadline: 0.0,
            boss_phase: false,
            path_phase: false,
            f18: true,
            tier_origin: 0,
            f21: 12.0,
            f22: 12.0,
        }
    }
}

impl Scalars {
    /// Every field.
    #[must_use]
    pub fn all_fields(&self) -> Fields {
        vec![
            (2, SVal::Int(self.index)),
            (4, SVal::F64(self.timer)),
            (5, SVal::Str(self.tier_name.clone())),
            (6, SVal::Str(self.zone_level.clone())),
            (7, SVal::Int(self.depth)),
            (8, SVal::Bool(self.private)),
            (10, SVal::Int(self.rooms_cleared)),
            (11, SVal::Int(self.monoliths_left)),
            (12, SVal::Int(self.mode)),
            (13, SVal::F64(self.shutdown)),
            (14, SVal::F64(self.deadline)),
            (15, SVal::Bool(self.boss_phase)),
            (16, SVal::Bool(self.path_phase)),
            (18, SVal::Bool(self.f18)),
            (20, SVal::Int(self.tier_origin)),
            (21, SVal::F32(self.f21)),
            (22, SVal::F32(self.f22)),
        ]
    }
}

/// The service's values (module docs).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ServiceState {
    /// f0.
    pub spawns: Vec<SpawnRow>,
    /// f1.
    pub tiers: Vec<TierRecord>,
    /// f3; `None` before the first tree.
    pub requirement: Option<Requirement>,
    /// f9: the deltaliths' prefabs.
    pub deltaliths: Vec<String>,
    /// f17.
    pub rooms: Rooms,
    /// f19.
    pub pulse: Pulse,
    /// The rest.
    pub scalars: Scalars,
}

impl ServiceState {
    /// The state a delve of `order` enters with, its first tier begun at world age `w0`, Unix
    /// ms `started_ms`: the values trvd's entry writes (`protocol::delves::entry::service_body`,
    /// D0a; entry.md §4.1), from data/delves/world.yaml.
    #[must_use]
    pub fn entry(data: &WorldData, order: &DelveOrder, w0: f64, started_ms: i64) -> Self {
        let (timers, defaults) = (&data.timers, &data.service_defaults);
        let record = &defaults.record;
        let first = TierRecord {
            path_start_ms: started_ms,
            tier: record.f4,
            f8: record.f8,
            f10: record.f10,
            ..TierRecord::default()
        };
        let mode = data.creation.types.of(order.mode);
        let (f0, f1, f2, f3, f4) = defaults.f19.clone();
        Self {
            spawns: Vec::new(),
            tiers: vec![first],
            requirement: None,
            deltaliths: Vec::new(),
            rooms: Rooms {
                rooms: Vec::new(),
                count: defaults.rooms_f1,
            },
            pulse: Pulse {
                tier: f0,
                f1,
                f2,
                f3,
                f4,
            },
            scalars: Scalars {
                index: 0,
                timer: w0 + timers.f4_placeholder_s,
                depth: i64::from(order.depth),
                private: mode == data.creation.types.private,
                rooms_cleared: 0,
                monoliths_left: defaults.f11,
                mode,
                shutdown: w0 + timers.shutdown_s,
                deadline: w0 + timers.path_s,
                boss_phase: defaults.f15,
                path_phase: defaults.f16,
                f18: defaults.f18,
                tier_origin: 0,
                f21: defaults.f21,
                f22: defaults.f22,
                ..Scalars::default()
            },
        }
    }
}

/// A change of a tier's record in place.
#[derive(Debug, Clone, PartialEq)]
pub struct TierChange {
    /// Its fields that changed.
    pub fields: Fields,
    /// Its players (f6) that came or changed.
    pub players: Vec<(EntityId, PlayerOp)>,
}

/// What a delta does to a tier's player (T.f6). A player stays in a tier's record once in it (a
/// record taken out of `players` is not told).
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerOp {
    /// Op 1: a fresh entry with these fields (its record's off the defaults).
    Insert(Fields),
    /// Op 2: these fields of the entry the client holds.
    Patch(Fields),
}

/// One change of the 0x3ac service (module docs); a delta's writer puts its fields in number
/// order.
#[derive(Debug, Clone, PartialEq)]
pub enum ServiceChange {
    /// f0 grows to `count`: its rows from `from` on, after a reset at `from`; from 0, f0 whole
    /// (a fresh vector, or one that shrank).
    SpawnsAppended {
        /// f0's count after it.
        count: u64,
        /// The first new index.
        from: u64,
        /// The new rows' fields.
        rows: Vec<Fields>,
    },
    /// f0's rows changed in place, by index: their changed fields.
    SpawnsChanged {
        /// f0's count.
        count: u64,
        /// Index and changed fields.
        rows: Vec<(u64, Fields)>,
    },
    /// f1 grows to `count`: its records from `from` on, after a reset at `from`; from 0, f1 whole.
    TiersAppended {
        /// f1's count after it.
        count: u64,
        /// The first new index.
        from: u64,
        /// The new records' fields and players (each fresh, op 1).
        tiers: Vec<(Fields, Vec<(EntityId, Fields)>)>,
    },
    /// f1's records changed in place, by index.
    TiersChanged {
        /// f1's count.
        count: u64,
        /// Index and change.
        tiers: Vec<(u64, TierChange)>,
    },
    /// f3 whole.
    Requirement(Requirement),
    /// f9 whole.
    Deltaliths(Vec<String>),
    /// f17 whole.
    Rooms(Rooms),
    /// f19 whole.
    Pulse(Pulse),
    /// Single fields.
    Scalars(Fields),
}

/// One delta of the service entity `entity`: its changes, in field order.
#[derive(Debug, Clone, PartialEq)]
pub struct ServiceDelta {
    /// The service's entity.
    pub entity: EntityId,
    /// What changed.
    pub changes: Vec<ServiceChange>,
}

/// The 0x3ac model of a delve's world (module docs).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DelveService {
    entity: Option<EntityId>,
    now: ServiceState,
    told: ServiceState,
}

impl DelveService {
    /// The service whose players hold `state` (its entry's).
    #[must_use]
    pub fn new(state: ServiceState) -> Self {
        Self {
            entity: None,
            now: state.clone(),
            told: state,
        }
    }

    /// Its entity, once the host named it ([`DelveService::set_entity`]).
    #[must_use]
    pub fn entity(&self) -> Option<EntityId> {
        self.entity
    }

    /// Its entity is `entity` (the entry's delve_service).
    pub fn set_entity(&mut self, entity: EntityId) {
        self.entity = Some(entity);
    }

    /// Its players hold `state` now, from an entry made anew: nothing is pending.
    pub fn reset(&mut self, state: ServiceState) {
        self.now = state.clone();
        self.told = state;
    }

    /// Its values now.
    #[must_use]
    pub fn state(&self) -> &ServiceState {
        &self.now
    }

    /// Its values, to change; a flush tells what changed.
    pub fn state_mut(&mut self) -> &mut ServiceState {
        &mut self.now
    }

    /// The values its players hold: its entry's and the deltas since, a late joiner's entry
    /// (D4, trvd's `protocol::delves::service::body`).
    #[must_use]
    pub fn told(&self) -> &ServiceState {
        &self.told
    }

    /// Whether a value differs from what its players hold.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.now != self.told
    }

    /// What changed since the last flush, as deltas of its entity in the order to send (module
    /// docs): f0's and f1's changes in place come in a delta before their appends, which take a
    /// delta of their own (a vector delta holds one reset). Nothing before the host named its
    /// entity, nor when nothing changed. Its players hold the new values after it.
    pub fn take_deltas(&mut self) -> Vec<ServiceDelta> {
        let Some(entity) = self.entity else {
            return Vec::new();
        };
        let (was, now) = (&self.told, &self.now);
        let mut first = Vec::new();
        let mut appends = Vec::new();
        // f0: a shorter one goes whole (from 0), else its changes in place and its append.
        let count = now.spawns.len() as u64;
        let from = if now.spawns.len() < was.spawns.len() {
            0
        } else {
            was.spawns.len()
        };
        let rows: Vec<(u64, Fields)> = (0..from)
            .filter_map(|i| {
                let diff = changed(&was.spawns[i].all_fields(), &now.spawns[i].all_fields());
                (!diff.is_empty()).then_some((i as u64, diff))
            })
            .collect();
        if !rows.is_empty() {
            first.push(ServiceChange::SpawnsChanged { count, rows });
        }
        if now.spawns.len() > from {
            appends.push(ServiceChange::SpawnsAppended {
                count,
                from: from as u64,
                rows: now.spawns[from..].iter().map(SpawnRow::fields).collect(),
            });
        }
        // f1, alike.
        let count = now.tiers.len() as u64;
        let from = if now.tiers.len() < was.tiers.len() {
            0
        } else {
            was.tiers.len()
        };
        let tiers: Vec<(u64, TierChange)> = (0..from)
            .filter_map(|i| tier_change(&was.tiers[i], &now.tiers[i]).map(|c| (i as u64, c)))
            .collect();
        if !tiers.is_empty() {
            first.push(ServiceChange::TiersChanged { count, tiers });
        }
        if now.tiers.len() > from {
            let fresh = |tier: &TierRecord| {
                let players = tier.players.iter();
                let players = players.map(|p| (EntityId(p.player.cast_unsigned()), p.fields()));
                (tier.fields(), players.collect())
            };
            appends.push(ServiceChange::TiersAppended {
                count,
                from: from as u64,
                tiers: now.tiers[from..].iter().map(fresh).collect(),
            });
        }
        // The rest; the writer puts every field in number order.
        let mut rest = Vec::new();
        if now.requirement != was.requirement
            && let Some(requirement) = &now.requirement
        {
            rest.push(ServiceChange::Requirement(requirement.clone()));
        }
        if now.deltaliths != was.deltaliths {
            rest.push(ServiceChange::Deltaliths(now.deltaliths.clone()));
        }
        if now.rooms != was.rooms {
            rest.push(ServiceChange::Rooms(now.rooms.clone()));
        }
        if now.pulse != was.pulse {
            rest.push(ServiceChange::Pulse(now.pulse.clone()));
        }
        let scalars = changed(&was.scalars.all_fields(), &now.scalars.all_fields());
        if !scalars.is_empty() {
            rest.push(ServiceChange::Scalars(scalars));
        }
        self.told = self.now.clone();
        let mut deltas = Vec::new();
        if appends.is_empty() {
            first.extend(rest);
            if !first.is_empty() {
                deltas.push(ServiceDelta {
                    entity,
                    changes: first,
                });
            }
        } else {
            if !first.is_empty() {
                deltas.push(ServiceDelta {
                    entity,
                    changes: first,
                });
            }
            appends.extend(rest);
            deltas.push(ServiceDelta {
                entity,
                changes: appends,
            });
        }
        deltas
    }
}

/// A tier record's change from `was` to `now`; `None` for none.
fn tier_change(was: &TierRecord, now: &TierRecord) -> Option<TierChange> {
    let fields = changed(&was.all_fields(), &now.all_fields());
    let mut players = Vec::new();
    for data in &now.players {
        let id = EntityId(data.player.cast_unsigned());
        match was.players.iter().find(|old| old.player == data.player) {
            None => players.push((id, PlayerOp::Insert(data.fields()))),
            Some(old) => {
                let diff = changed(&old.all_fields(), &data.all_fields());
                if !diff.is_empty() {
                    players.push((id, PlayerOp::Patch(diff)));
                }
            }
        }
    }
    (!fields.is_empty() || !players.is_empty()).then_some(TierChange { fields, players })
}

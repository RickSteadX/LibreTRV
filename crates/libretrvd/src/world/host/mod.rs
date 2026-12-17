//! The world host: libretrv-world's [`Registry`] with every world instance, plus what trvd adds
//! around it: the outbox that carries each player's events to its game connection, the movement
//! relay, and the translation of libretrv-world's events into wire messages ([`crate::protocol`]).
//!
//! The host is split by concern: the outboxes (the `outbox` module), the encode table and what
//! the others are shown of a player (`encode`), the map data and the cells shown (`mapdata`), a
//! player's craft (`crafting`) and upgrade (`forge`), and the pass-throughs of the admin socket,
//! trvd's domain operations and the admin chat commands (`admin`). The players' requests and
//! the delivery of the encode table's frames are here.
//!
//! # Threading and flow control
//!
//! The host lives on the store thread ([`crate::store_actor`]) next to the store it writes, so
//! world logic and SQLite never run on the async runtime. A connection awaits its requests, one in
//! flight, and posts its movement ticks, at most [`TICKS_IN_FLIGHT`] per session.
//!
//! # Movement
//!
//! The real client moves with the `MovementUpdate` net event (OBSERVED,
//! docs/research/s1-gameplay-messages.md section 3.1), which the game connection posts as a
//! [`Tick`]; libretrv-world keeps the position and names who should hear of it. They get a
//! `SetVelocity` of the mover once its velocity differs from the one they were last told by more
//! than [`Relaying::velocity_deadband`] (1 block a second, the client authority's own rule, FACT
//! `FUN_1408fa410` and `DAT_141364138`; 99.7 % of the official relays' consecutive pairs differ by
//! more, OBSERVED in the 103-473 capture of 2026-11-26) and once at its stop (the client's motion
//! step moves the player by it, FACT, `FUN_1408fa410`; the official relay sent it about every
//! 41 ms while the player moved, OBSERVED, docs/research/s7-net-events.md section 3.5), and
//! its transform at the first update, at a stop and every [`TRANSFORM_PERIOD`], or at once past
//! [`MAX_DRIFT`]. A velocity goes along only when finite and at most [`MAX_SPEED`]. The mover's
//! relay is built once and given to each player in range.
//!
//! # Block edits
//!
//! A player's build requests ([`build::BuildRequest`]) reach [`WorldHost::build`]: a block placed
//! or taken away is libretrv-world's edit, sent to every player of the world on its map-data
//! connection, and a refused edit sends the editor alone the cell as the world holds it
//! ([`libretrv_world::Instance::cell_at`]): where the world shows its generated terrain and the hub
//! has the entry's columns ([`MapStream`], with or without streaming), the model's own cell, in the
//! variant in force. The entry's map data holds none of the world's stored edits, so a player
//! entering gets them after it, nearest first, at most [`build::MAX_ENTRY_EDITS`]. libretrv-world
//! decides damage and regrowth ([`libretrv_world::wear`]); the host gives it the block tool
//! ([`BlockTool`]), keeps the reach and sends the events.
//!
//! # Placed objects
//!
//! A held item that places an object reaches [`WorldHost::build`] as [`BuildRequest::PlaceObject`]:
//! libretrv-world places and stores it, and every player of the world gets its spawn, the placer too
//! (OBSERVED: the official server spawned the placed station for its placer). Objects follow their
//! map column, as stored edits do ([`Registry::show_objects`]), and survive a restart.
//!
//! # Mobs alive, and combat
//!
//! Every [`libretrv_world::mobs::TICK`] the store thread runs [`WorldHost::think`], which runs
//! libretrv-world's tick ([`Registry::tick`]), and the host sends its events as the encode table says.
//! A player's attacks reach the host as [`Strike`]s, and libretrv-world decides every hit
//! ([`Registry::strike`]); the host tells it which players the attacker sees.
//!
//! # Game actions
//!
//! What a player's actions show the others (jumps, facing, conveyances, interactions;
//! `crate::world::actions`) is built by its game connection and handed to [`WorldHost::relay`],
//! which delivers it to the other players of its world within libretrv-world's interest radius. An
//! outbox holds frames, so messages that share a frame on the official wire (a jump's two events)
//! share one here too.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use libretrv_admin::results::{OutboxRow, ThinkPhases, WorldMetrics, WorldTraffic};
use libretrv_codec::RawMessage;
use libretrv_content::tables::{
    BlockConverter, EffectMappings, HUB_PORTAL, ItemDef, Picker, PlacedPortal, Polymorph,
    PortalBook, UseKind, collection_type, prefab_key,
};
use libretrv_store::{
    Aabb, AccountId, Actor, Store, StoreError, Wallet, World, WorldId, WorldKind,
};
use libretrv_world::abilities::{AbilityInput, CLASS_WORN, PickedBy, engine_begins};
use libretrv_world::ability_entities::ShotHit;
use libretrv_world::adventure::Decorations;
use libretrv_world::adventure::pools::LandPools;
use libretrv_world::adventure::sky::water::WaterRule;
use libretrv_world::attack::{AttackReach, converter_tool};
use libretrv_world::combat::MeleeReach;
use libretrv_world::dungeons::{Kits, PieceSource};
use libretrv_world::fishing::{self, FishInput};
use libretrv_world::geode::explorer::Stripped;
use libretrv_world::golden_thread::Switch;
use libretrv_world::ground_pool::GroundPool;
use libretrv_world::inventory::{ContainerKind, InventoryUpdate, resolve_global};
use libretrv_world::locks::{EARNED, Souls};
use libretrv_world::loot::ItemStack;
use libretrv_world::loot::LootDrop;
use libretrv_world::nets::NetRefusal;
use libretrv_world::placement_rules::AT_MAX_GARDENING;
use libretrv_world::progress::Track;
use libretrv_world::sockets::HeldSwap;
use libretrv_world::tower::{Clears, Difficulty, Times, Tower, TowerData};
use libretrv_world::wear::BlockTool;
use libretrv_world::worlds::{Realm, TierWorld, ZoneLevel};
use libretrv_world::{
    AdventureGround, Block, BlockId, BlockPos, ClassId, ColumnSet, ColumnTerrain, EditApplied,
    EntityId, EntityIds, FlatWorlds, InventoryError, InventoryRequest, ObjectView, Outgoing,
    PlayerSeed, Position, Progress, Registry, RegistryOptions, Rotation, SessionId, ShellTemplate,
    StreamSettings, WorldContent, WorldError, WorldEvent, WorldFactory, WorldSpec,
};
use libretrv_world::{InitialArea, InstanceSetup, RejectReason, Rest, npcs};
use tokio::sync::mpsc::UnboundedSender;
use tracing::{debug, error, info, trace, warn};

use crate::protocol;
use crate::world::actions::{self, PickedSwings, PlannedSwing, SwingHit, SwingPlan, WorldClock};
use crate::world::build::{self, BuildRequest};
use crate::world::classes::ClassNumbering;
use crate::world::columns::{self, BlockEntities, StreamPacing};
use crate::world::content::{
    self, Calendar, Catalog, Equippable, EventSchedule, HubEntry, Look, MobCatalog, Override,
    OwnIds, Pick, PlayerProfile, Schedule, boat_mappings, tower_update,
};
use crate::world::inbox::Inbox;
use crate::world::net_event::MovementUpdate;
use crate::world::walker::Walker;

mod admin;
mod adventures;
mod badges;
mod bag;
mod barbershop;
mod battle;
mod boards;
mod broadcasts;
mod calendar;
mod carry;
mod challenges;
mod chaos_factor;
mod identity;
pub(crate) use barbershop::HeadEdit;
pub(crate) use challenges::ChallengeRefusal;
mod claims;
mod club_fixtures;
mod club_heroes;
mod club_hq;
mod club_progress;
mod clubs;
pub(crate) use claims::{AdHoc, Gift, GiftRefusal, REDEEMED};
pub(crate) use club_fixtures::{FixtureBlueprints, wanted_blueprints as wanted_fixture_blueprints};
pub(crate) use clubs::CardTake;
pub(crate) use renames::ItemRename;
mod contests;
pub(crate) use contests::Contests;
pub(crate) use golden_thread::{GoldenThreadChange, begins_in_tutorial};
pub(crate) use motion::{EXCUSE_INTERACTION, EXCUSE_TELEPORT};
pub(crate) use prefs::FlagChange;
pub(crate) use progression::ProgressionRefused;
pub(crate) use star_bar::DailySet;
pub(crate) use subclass::SubclassRefused;
pub(crate) use tomes::TomeSet;
mod collections;
pub(crate) use collections::AllyLookKind;
mod crafting;
mod daily_bonus;
mod deals;
mod deconstruct;
pub(crate) mod delves;
mod doublers;
mod duel;
mod encode;
mod five_star;
mod flask;
mod forge;
mod forms;
mod garden;
pub(crate) mod geode;
mod golden_thread;
mod likes;
mod linked_portals;
mod lootbox;
mod mapdata;
mod market;
mod merchants;
mod minigame;
mod motion;
mod new_player;
mod outbox;
mod paragon;
mod plots;
mod prefs;
mod progress;
mod progression;
mod pvp;
mod quest_ledger;
mod referrals;
pub(crate) use pvp::{MatchSetup, OpenMatch, PvpRefusal};
mod renames;
mod rested;
mod star_bar;
mod starter;
mod subclass;
mod tally;
pub(crate) mod terraform;
mod tether;
pub(crate) mod timed_loot;
mod titles;
mod tomes;
mod trade;
mod unlocks;
mod unsaved;
pub(crate) mod upgrades;
mod usage;
mod visibility;
mod wallet;
mod welcome_back;

use admin::LastStamp;
pub(crate) use admin::{
    ObjectRefusal, ObjectsSpawned, PickupRefusal, StampRefusal, Stamped, SwitchRefusal,
    Whereabouts, WorldSwitch,
};
pub(crate) use bag::BagCause;
pub(crate) use broadcasts::{PhoneRefusal, PhoneUse, TOO_SPAMMY_KEY};
pub(crate) use deconstruct::{Deconstruct, Operation};
use encode::Via;
pub(crate) use encode::class_switch_update;
pub(crate) use forge::UpgradeItem;
pub(crate) use identity::world_identity;
pub(crate) use mapdata::MapStream;
use mapdata::teleport_of;
pub(crate) use market::Sold;
pub(crate) use outbox::{
    Delivery, FRAME_BYTES, FRAME_MESSAGES, Lane, LaneSettings, MAP_OUTBOX_BYTES, MAP_OUTBOX_FRAMES,
    Outbox, OutboxReader, Pushed, map_outbox, outbox,
};
pub(crate) use progress::{
    DEVELOPER_PRIVILEGE, MasteryMade, PLAYER_PRIVILEGE, PRIVILEGE_KEY, ProgressMade,
    ProgressRefusal, STAFF_PRIVILEGE,
};
pub(crate) use tally::{DRAGONS, SOULS_ROW, row_name};
pub(crate) use wallet::ClassBought;

/// Most movement ticks of one session waiting for the store thread; ours.
pub(crate) const TICKS_IN_FLIGHT: usize = 32;

/// Fastest velocity passed on to other players, in blocks per second (the vector's length); ours.
/// S1's falls reached about 25 blocks per second (docs/research/s1-gameplay-messages.md section
/// 7). A client's velocity above it, or not finite, is not passed on.
pub(crate) const MAX_SPEED: f32 = 512.0;

/// How often the others get a moving player's transform: about once a second, as the official
/// server sent a moving player's 0x2E every 1.06 s (OBSERVED, docs/research/s7-net-events.md
/// section 3.5); one with every `MovementUpdate` rubber-banded a puppet.
pub(crate) const TRANSFORM_PERIOD: std::time::Duration = std::time::Duration::from_millis(1050);

/// How far, in blocks, a player may stand from where the others' clients carry it (its last
/// transform along the velocities told since) before its transform goes at once, a teleport say;
/// ours.
pub(crate) const MAX_DRIFT: f32 = 1.0;

/// How the host relays movement and hands each player's world events to its connection
/// (`network` in trvd.yaml).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Relaying {
    /// The players' world lanes ([`LaneSettings`]); their map-data lanes always send at once.
    pub(crate) lanes: LaneSettings,
    /// A moving player's velocity goes to the others once it differs from the one they were last
    /// told by more than this, in blocks per second (`network.velocity_deadband`); `None` sends it
    /// with every update while the player moves. A stop always goes.
    pub(crate) velocity_deadband: Option<f32>,
}

impl Default for Relaying {
    /// trvd.yaml's defaults: lanes that send at once, held back past
    /// [`DEFAULT_OUTBOX_LATENCY`] of the drain, and the authority's deadband of 1 block a second.
    fn default() -> Self {
        Self {
            lanes: LaneSettings {
                per_think: false,
                latency: Some(DEFAULT_OUTBOX_LATENCY),
            },
            velocity_deadband: Some(DEFAULT_VELOCITY_DEADBAND),
        }
    }
}

/// The client authority's `SetVelocity` threshold, in blocks per second (FACT, `FUN_1408fa410`,
/// `DAT_141364138`): `network.velocity_deadband`'s default.
pub(crate) const DEFAULT_VELOCITY_DEADBAND: f32 = 1.0;

/// `network.outbox_latency_ms`'s default: about a quarter second of what the connection drains
/// (potato study net.md section 2, finding 4; ours).
pub(crate) const DEFAULT_OUTBOX_LATENCY: std::time::Duration =
    std::time::Duration::from_millis(250);

/// Whether a velocity `now` must be told to the others, who were last told `told` (`f32` bits):
/// at the first, at a stop, and past `deadband` of difference, or at any change without one
/// ([`Relaying::velocity_deadband`]).
fn velocity_due(told: Option<[u32; 3]>, now: [f32; 3], deadband: Option<f32>) -> bool {
    let Some(told) = told else {
        return true;
    };
    match deadband {
        Some(deadband) if now != [0.0; 3] => {
            let told = told.map(f32::from_bits);
            let squared: f32 = (0..3).map(|i| (now[i] - told[i]).powi(2)).sum();
            squared > deadband * deadband
        }
        _ => told != now.map(f32::to_bits),
    }
}

/// One movement tick on its way to the host. Holding it holds one of its session's
/// [`TICKS_IN_FLIGHT`] slots.
pub(crate) struct Tick {
    session: SessionId,
    position: Position,
    /// The client's velocity, if plausible ([`MAX_SPEED`]).
    velocity: Option<[f32; 3]>,
    /// The client's clock at the update, which a `Correct` repeats.
    time: f64,
    /// Whether a teleport, a respawn or an interaction just before excuses a far move (`motion`).
    excused: bool,
    /// When its `MovementUpdate` arrived.
    arrived: Instant,
    _slot: TickSlot,
}

impl Tick {
    pub(crate) fn arrived(&self) -> Instant {
        self.arrived
    }

    /// This tick, its move excused when `excused` (`motion`).
    #[must_use]
    pub(crate) fn excused(mut self, excused: bool) -> Self {
        self.excused = excused;
        self
    }
}

struct TickSlot(Arc<AtomicUsize>);

impl Drop for TickSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Counts one session's ticks in flight.
#[derive(Clone, Default)]
pub(crate) struct TickGate(Arc<AtomicUsize>);

impl TickGate {
    /// A tick for the host from a `MovementUpdate`, or `None` when [`TICKS_IN_FLIGHT`] are
    /// already waiting.
    pub(crate) fn tick(&self, session: SessionId, update: &MovementUpdate) -> Option<Tick> {
        if self.0.fetch_add(1, Ordering::AcqRel) >= TICKS_IN_FLIGHT {
            self.0.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        let [x, y, z] = update.position;
        Some(Tick {
            session,
            position: Position::new(x, y, z),
            velocity: plausible_velocity(update.velocity),
            time: update.time,
            excused: false,
            arrived: Instant::now(),
            _slot: TickSlot(Arc::clone(&self.0)),
        })
    }
}

/// `velocity` if it is finite and at most [`MAX_SPEED`] long. libretrv-world checks the position;
/// the velocity goes to the other players unread, so it is checked here.
fn plausible_velocity(velocity: [f32; 3]) -> Option<[f32; 3]> {
    let [x, y, z] = velocity;
    let speed = (x * x + y * y + z * z).sqrt();
    (speed.is_finite() && speed <= MAX_SPEED).then_some(velocity)
}

/// Who plays a member of a world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seat {
    /// A game client.
    Client,
    /// A puppet trvd runs itself (`crate::world::puppets`); a hidden one is shown to puppets
    /// only.
    Puppet { visible: bool },
}

/// A player entering a world at its `WORLD_READY`, or a puppet.
pub(crate) struct Join {
    pub(crate) world: WorldId,
    pub(crate) session: SessionId,
    pub(crate) account: AccountId,
    /// The entity id handed out at the world login (unique across worlds).
    pub(crate) entity: EntityId,
    pub(crate) outbox: Outbox,
    /// The map-data connection's outbox ([`map_outbox`]); `None` for a puppet.
    pub(crate) map: Option<Outbox>,
    pub(crate) seat: Seat,
    /// The ids of the entities its own entity's bar embeds (its abilities and chosen
    /// collectables), the same the others' entity of it names ([`HubEntry::others_entity`]).
    pub(crate) embedded: Vec<u64>,
    /// The name the others' view shows instead of the account's display name (a puppet's
    /// `puppet.add` name); `None` for a client.
    pub(crate) shown_name: Option<String>,
    /// Its world's clock (a client's instance's); `None` for a puppet. The host keeps the first it
    /// gets of each world for the spawns that carry the world's time
    /// ([`WorldHost::world_time_at`]).
    pub(crate) clock: Option<Arc<WorldClock>>,
    /// When its login began, its AS session's start; `None` for a puppet, whose login is now.
    pub(crate) started: Option<std::time::SystemTime>,
}

/// What the adventure world of a tier and the Sky Realm are made of besides their tier, seed and
/// recipe (docs/worldgen.md sections 6 to 8 and 11): the fixed parts of its
/// columns' chunks, the decorations its ground grows, the Sky Realm's arrival island, and how far
/// its columns stream.
#[derive(Clone)]
pub(crate) struct AdventureGrounds {
    /// The fixed parts: the hub's model's when the hub has map columns, else blank ones.
    pub(crate) template: ShellTemplate,
    /// The install's decorations; none on content without them.
    pub(crate) decorations: Arc<Decorations>,
    /// The dungeon kits its ground places; none on content without them.
    pub(crate) dungeons: Kits,
    /// The Shadow Tower, whose lobby a [`WorldKind::TowerLobby`] world stands on.
    pub(crate) tower: Option<Arc<Tower>>,
    /// The Sky Realm's arrival island, the dungeon archive's blueprint read as a one-piece kit,
    /// with where its cells come from; without it the Sky Realm stands on a stand-in
    /// (`libretrv_world::adventure::sky`).
    pub(crate) arrival: Option<(Arc<libretrv_content::dungeon::Kit>, Arc<dyn PieceSource>)>,
    /// The blueprint stamped over a Sky Realm lair whose quest ends, and over a Large in a world
    /// whose file says (`libretrv_world::dungeon_runs::end_marks`).
    pub(crate) marker: Option<Arc<libretrv_content::blueprint::Blueprint>>,
    /// The spawn pads of its starting zones (`libretrv_world::adventure::shrines`); without
    /// them no shrine stands.
    pub(crate) shrines: Option<Arc<libretrv_world::adventure::shrines::ShrinePads>>,
    /// The delves' room templates (`world.delve_rooms`); without them trvd's own
    /// (`libretrv_world::delves::ground::fallback`).
    pub(crate) delve_rooms: Option<Arc<libretrv_world::delves::ground::templates::Rooms>>,
    /// The caves' kits (`world.dungeon_archive`, with `world.geode_caves` on); without them a
    /// cave stands on its ground's own (`libretrv_world::geode::ground`).
    pub(crate) cave_kits: Option<Arc<libretrv_world::geode::ground::CaveKits>>,
    /// `world.geode_caves`: the geode hub's cave portals lead in (`geode::travel`).
    pub(crate) geode_caves: bool,
    /// The adventure2 worlds whose placed portals lead in (`world.everdark`, `world.drowned`,
    /// `world.skylands`; [`crate::travel::portal_destination`]).
    pub(crate) adventure2: Vec<libretrv_world::worlds::WorldKey>,
    /// The event calendar, whose live events at a world's making are in force in its zones
    /// ([`AdventureGround::with_events`]) and its dungeons' draw.
    pub(crate) calendar: Arc<Calendar>,
    /// Its columns past the entry's go to a player as it walks, within this radius.
    pub(crate) stream: StreamSettings,
    /// The size of its ore nodes, the config's in place of data/tuning.yaml's.
    pub(crate) ore_scale: Option<libretrv_world::adventure::ore::NodeScale>,
    /// The threads that make its generated columns ahead of the stream
    /// ([`libretrv_world::ground_pool`]); none in tests, which make a column when it is sent.
    pub(crate) pool: Option<Arc<GroundPool>>,
    /// The deflate level of the columns its terrains encode (`world.column_deflate_level`).
    pub(crate) column_level: u32,
    /// The geode hub (`world.geode_hub`), which the factory makes beside these; without it a
    /// geode hub world is no instance and its visits are refused (`crate::travel`).
    pub(crate) geode: Option<GeodeGround>,
}

/// The geode hub trvd serves when `world.geode_hub` names its capture (`crate::travel`): its
/// entry with the players built in, and its ground, the entry's and the captured columns with
/// flat ground beyond, as the hub's (no generated ground), every block protected and no mob.
#[derive(Clone)]
pub(crate) struct GeodeGround {
    /// What a player entering it gets: its captured entry ([`HubEntry::sibling`]).
    pub(crate) entry: Arc<HubEntry>,
    /// Its terrain and its columns' block-entity updates, streamed as the hub's are.
    pub(crate) map: MapStream,
    /// The blocks its columns cover ([`columns::extent`]): its bounds and its one protected area.
    pub(crate) bounds: Aabb,
}

impl AdventureGrounds {
    /// Blank fixed parts, no decorations and the default radius: trvd's tests.
    #[cfg(test)]
    pub(crate) fn blank() -> Self {
        Self {
            template: ShellTemplate::blank(),
            decorations: Arc::new(Decorations::default()),
            dungeons: Kits::none(),
            tower: None,
            arrival: None,
            marker: None,
            shrines: None,
            delve_rooms: None,
            cave_kits: None,
            geode_caves: false,
            adventure2: Vec::new(),
            calendar: Arc::new(Calendar::off()),
            stream: StreamSettings::default(),
            ore_scale: None,
            pool: None,
            column_level: libretrv_content::kiwi::COLUMN_DEFLATE_LEVEL,
            geode: None,
        }
    }

    /// `terrain`, with its generated columns made by the pool, if there is one, at the column
    /// deflate level.
    fn pooled(&self, terrain: ColumnTerrain) -> ColumnTerrain {
        if let Some(pool) = &self.pool {
            terrain.attach_pool(pool);
        }
        terrain.set_deflate_level(self.column_level);
        terrain
    }

    /// The terrain of the adventure world `world`: its ground ([`AdventureGround`]), its ore
    /// nodes at the config's scale or `content`'s tuning's, with its cornerstone lots by
    /// `content`'s data, a Sky Realm's arrival island and an adventure world's spawn shrines,
    /// behind a model of
    /// map columns of `content`'s blocks, whose entry sends the columns around the spawn
    /// ([`columns::adventure_entry`]).
    pub(crate) fn terrain(
        &self,
        world: TierWorld,
        placed: &[libretrv_store::PlacedDungeonRow],
        content: &WorldContent,
    ) -> Result<ColumnTerrain, WorldError> {
        let scale = (self.ore_scale).unwrap_or(content.data.tuning().ore.node_scale);
        // The events on at its making, the entry's too (`crate::world::adventure_entry`).
        let live = self.calendar.live_at(crate::tower::now_ms());
        let mut ground = AdventureGround::new(world, self.template.clone())?
            .with_ore_scale(scale)
            .with_events(&live);
        if let Some((kit, source)) = self.arrival.as_ref().filter(|_| world.realm == Realm::Sky) {
            ground = match ground
                .clone()
                .with_arrival(Arc::clone(kit), source.as_ref())
            {
                Ok(ground) => ground,
                Err(error) => {
                    warn!(%error, "the Sky Realm's arrival island does not read: a stand-in takes its place");
                    ground
                }
            };
        }
        let marked = world.realm == Realm::Sky
            || libretrv_world::dungeon_runs::large_end_mark(world.realm).is_some();
        if let Some(marker) = self.marker.as_ref().filter(|_| marked) {
            ground = ground.with_quest_marker(Arc::clone(marker));
        }
        if let Some(pads) = &self.shrines {
            ground = ground.with_shrines(pads);
        }
        let ground = ground
            .with_decorations(Arc::clone(&self.decorations))
            .with_dungeons(self.dungeons.for_events(&live))
            .with_placed(placed.iter().map(|row| {
                (
                    libretrv_world::zones::Hex::new(row.q, row.r),
                    row.kit.clone(),
                )
            }))
            .with_lots(&content.data)
            .with_water(WaterRule::of(&content.data, &content.blocks))
            .with_pools(LandPools::of(&content.data, &content.blocks));
        let spawn = ground.spawn_column();
        let set = ColumnSet::adventure(ground, columns::adventure_entry(spawn))?;
        Ok(self.pooled(ColumnTerrain::from_set(set, &content.blocks, spawn)?))
    }
}

/// The setup of the geode hub, `geode`: the hub's `config` within its columns' extent, its
/// captured terrain, streamed as the hub's are when streaming is on, every block protected (ours:
/// the official one refused building, INFERRED as in the hub), nothing placed and no residents.
fn geode_setup(
    geode: &GeodeGround,
    config: &libretrv_world::InstanceConfig,
    adventure: &AdventureGrounds,
) -> InstanceSetup {
    let mut config = config.clone();
    config.bounds = geode.bounds;
    config.stream = geode.map.settings;
    InstanceSetup {
        config,
        generator: Box::new(adventure.pooled(geode.map.terrain.clone())),
        initial_protection: vec![InitialArea {
            bounds: geode.bounds,
            label: format!("the {}", WorldKind::GeodeHub),
        }],
        initial_objects: Vec::new(),
        geode: None,
    }
}

/// The creatures of `entry` that walk about, on the hub's captured ground
/// ([`libretrv_world::npcs`]): its spawns whose prefab has the `wanderer` brain, with their
/// entity and where they stand.
fn entry_walkers(entry: &HubEntry, content: &WorldContent) -> Vec<(EntityId, [f32; 3])> {
    let walks = |prefab: String| {
        let prefab = prefab.trim_start_matches('!').to_owned();
        content.npc_brains.brain(&prefab) == Some(libretrv_world::npcs::WANDERER)
    };
    (entry.spawn_burst())
        .filter(|spawn| crate::world::content::spawn_prefab(spawn).is_some_and(walks))
        .filter_map(|spawn| {
            let at = crate::world::content::spawn_position(spawn)?;
            Some((EntityId(spawn.entity_id?), at))
        })
        .collect()
}

/// The setup of a club's world `spec`, made with the template of `version` and its terraformed
/// zones ([`libretrv_world::club_world`], [`libretrv_world::terraform`]), streamed as an
/// adventure world within `config`'s settings, with no residents, dungeons or traps: template 1's
/// flat ground, template 2's land and sea from the adventure world-gen with `adventure`'s
/// decorations and ore nodes at an adventure world's scale, or a vault club's island on empty sky.
/// A vault club's world holds data/clubs.yaml's `vault_objects` and has every block protected, as
/// the Shadow Tower's lobby is (WIKI: a vault club's world is not modifiable).
fn club_setup(
    content: &WorldContent,
    adventure: &AdventureGrounds,
    config: &libretrv_world::InstanceConfig,
    spec: &WorldSpec<'_>,
    version: u32,
) -> Result<InstanceSetup, WorldError> {
    use libretrv_world::club_world::{ClubTemplate, Ground};
    let data = content.data.clubs();
    let vault = spec.kind == WorldKind::VaultClub;
    let terraformed = libretrv_world::terraform::zones_of(spec.terraformed);
    let template = ClubTemplate::of(data, version, vault)?.with_terraformed(terraformed);
    // A club's world's row holds its club's id as its seed (libretrv-store).
    let club = libretrv_world::clubs::ClubId(spec.seed.unwrap_or_default());
    let column = template.spawn_column(club);
    let entry = columns::adventure_entry(column);
    let shell = adventure.template.clone();
    let set = match template.ground() {
        Ground::Flat => ColumnSet::flat_ground(template.column(&shell)?, entry, shell)?,
        Ground::Land => {
            let scale = (adventure.ore_scale).unwrap_or(content.data.tuning().ore.node_scale);
            let land = template
                .land(club, shell)
                .with_ore_scale(scale)
                .with_decorations(Arc::clone(&adventure.decorations));
            ColumnSet::adventure(land, entry)?
        }
        Ground::Island => {
            let mut set = ColumnSet::flat_ground(ClubTemplate::sky(&shell)?, entry, shell.clone())?;
            set.add_captured(template.island(&shell)?.into_iter().map(Arc::new));
            set
        }
    };
    let mut config = config.clone();
    let (min, max) = libretrv_world::club_world::BOUNDS;
    config.bounds = Aabb::from_corners(min, max);
    config.column_views = true;
    config.stream = Some(adventure.stream);
    let initial_protection = if vault {
        vec![InitialArea {
            bounds: config.bounds,
            label: format!("a {} world", spec.kind),
        }]
    } else {
        Vec::new()
    };
    let initial_objects = if vault {
        template.objects(club, &data.vault_objects)
    } else {
        Vec::new()
    };
    let terrain = ColumnTerrain::from_set(set, &content.blocks, column)?;
    Ok(InstanceSetup {
        config,
        generator: Box::new(adventure.pooled(terrain)),
        initial_protection,
        initial_objects,
        geode: None,
    })
}

/// What a host is made of and set up with (`crate::server`): the store thread's, and each world
/// thread's, which [`HostRecipe::build`] makes alike. Cheap to clone.
#[derive(Clone)]
pub(crate) struct HostRecipe {
    pub(crate) content: Arc<WorldContent>,
    pub(crate) entry: Arc<HubEntry>,
    pub(crate) classes: ClassNumbering,
    pub(crate) map: Option<MapStream>,
    pub(crate) adventure: AdventureGrounds,
    pub(crate) starter_class: Option<ClassId>,
    /// libretrv-world's one counter of entity ids, shared by every host ([`WorldHost::start`]).
    pub(crate) ids: EntityIds,
    pub(crate) lifetime: Option<std::time::Duration>,
    pub(crate) stream_pacing: StreamPacing,
    pub(crate) relaying: Relaying,
    pub(crate) player_health: f64,
    pub(crate) player_death: bool,
    pub(crate) void_rescue: libretrv_world::void_rescue::VoidRescue,
    /// `world.shed_on_rest` ([`WorldHost::fell_asleep`]).
    pub(crate) shed_on_rest: bool,
    /// `world.chaos_forge_event` ([`WorldHost::set_chaos_forge_event`]).
    pub(crate) chaos_forge_event: bool,
    /// `world.snap_back` (`motion`).
    pub(crate) snap_back: bool,
    /// `world.email_opt_in` (`adventures`).
    pub(crate) email_opt_in: bool,
    /// The config switches on (`crate::reach::on`), which `auto_complete` rows wait for.
    pub(crate) switches: BTreeSet<Switch>,
    pub(crate) contests: Option<Arc<Contests>>,
    pub(crate) admins: Vec<AccountId>,
    pub(crate) catalog: Arc<Catalog>,
    pub(crate) mobs: Option<Arc<MobCatalog>>,
    pub(crate) tower: Option<(Arc<Tower>, UnboundedSender<crate::tower::Ask>)>,
    /// Where the world changes placed portals ask for go ([`crate::travel::serve_trips`]).
    pub(crate) trips: UnboundedSender<crate::travel::Trip>,
    /// Where the clubs whose fixtures a host changed go ([`crate::clubs::serve_fixture_news`]).
    pub(crate) club_news: UnboundedSender<libretrv_store::ClubId>,
    /// Where the lines for every player go ([`crate::broadcasts::serve`]).
    pub(crate) shouts: crate::broadcasts::Shouts,
    /// The Loot Collector's records, shared by every host
    /// ([`libretrv_world::Registry::share_logs`]).
    pub(crate) logs: libretrv_world::deconstruct::SharedLogs,
    /// The worlds trvd serves, which `crate::world::WorldManager` keeps
    /// ([`libretrv_world::Registry::share_served`]).
    pub(crate) served: libretrv_world::ServedWorlds,
    /// The club book, shared with `crate::clubs` ([`WorldHost::set_clubs`]).
    pub(crate) clubs: libretrv_world::clubs::SharedClubs,
    /// Where the hosts' club log entries and club experience go (`crate::clubs::serve_posts`).
    pub(crate) club_posts: UnboundedSender<crate::clubs::ClubPost>,
    /// The hourly challenges' schedule, built once at the start, and the admin's hold on it, one
    /// cell for every host.
    pub(crate) schedule: Arc<Schedule>,
    pub(crate) challenge_override: Arc<Mutex<Override>>,
    /// The PvP match whose lobby the hub's portal leads to, one cell for every host (`pvp`).
    pub(crate) pvp_open: Arc<Mutex<Option<OpenMatch>>>,
    /// The live events, built once at the start from the hub entry's; `None` without them.
    pub(crate) live_events: Option<Arc<EventSchedule>>,
    /// The coin games trvd plays, `None` without the dungeon archive.
    pub(crate) minigames: Option<Arc<crate::world::content::Minigames>>,
    /// The server's telemetry, which each host counts into ([`WorldHost::set_telemetry`]).
    pub(crate) telemetry: Arc<crate::telemetry::Telemetry>,
    /// The Public Delve Queue's sign link, with `world.delves` ([`WorldHost::set_delve_sign`]).
    pub(crate) delve_sign: Option<crate::delves::public::SignLink>,
    /// The Delves' desk, which the hub's gateways reach ([`WorldHost::set_delves`]).
    pub(crate) delves: crate::delves::DeskLink,
}

impl HostRecipe {
    /// A host with no world loaded ([`WorldHost::empty`]), set up.
    pub(crate) fn build(&self, store: &mut Store) -> Result<WorldHost, WorldError> {
        // Players at any distance, as the official server replicates them.
        let mut host = WorldHost::empty(
            Arc::clone(&self.content),
            Arc::clone(&self.entry),
            self.classes.clone(),
            None,
            self.map.clone(),
            self.adventure.clone(),
            self.starter_class,
            self.ids.clone(),
        )?;
        host.set_world_lifetime(self.lifetime);
        host.set_stream_pacing(self.stream_pacing);
        host.set_relaying(self.relaying);
        host.set_player_health(self.player_health);
        host.set_player_death(self.player_death);
        host.registry.set_void_rescue(self.void_rescue);
        host.registry.set_item_limits(self.entry.item_limits());
        host.shed_on_rest = self.shed_on_rest;
        host.set_chaos_forge_event(self.chaos_forge_event);
        host.snap_back = self.snap_back;
        host.email_opt_in = self.email_opt_in;
        host.switches.clone_from(&self.switches);
        host.set_admins(self.admins.iter().copied());
        host.set_catalog(Arc::clone(&self.catalog));
        host.set_contests(store, self.contests.clone());
        if let Some(mobs) = &self.mobs {
            host.set_mobs(Arc::clone(mobs));
        }
        if let Some((tower, asks)) = &self.tower {
            host.set_tower(Arc::clone(tower), asks.clone());
        }
        host.set_trips(self.trips.clone());
        host.set_club_news(self.club_news.clone());
        host.set_shouts(self.shouts.clone());
        host.registry.share_logs(self.logs.clone());
        host.registry.share_served(self.served.clone());
        host.set_schedule(Arc::clone(&self.schedule));
        host.share_challenge_override(Arc::clone(&self.challenge_override));
        host.pvp_open = Arc::clone(&self.pvp_open);
        host.set_live_events(self.live_events.clone());
        host.set_minigames(self.minigames.clone());
        host.set_telemetry(Arc::clone(&self.telemetry));
        host.set_clubs(Arc::clone(&self.clubs));
        host.set_club_posts(self.club_posts.clone());
        host.set_delve_sign(self.delve_sign.clone());
        host.set_delves(self.delves.clone());
        Ok(host)
    }
}

/// What a joining player is sent before anything of its outbox ([`WorldHost::join_deferred`]):
/// a message, or a present player's arrival still to be built.
pub(crate) enum Direct {
    Message(RawMessage),
    Arrival(Box<Arrival>),
}

impl Direct {
    /// The message; `None` for an arrival whose entity does not build (a bug, logged).
    pub(crate) fn build(self) -> Option<RawMessage> {
        match self {
            Self::Message(message) => Some(message),
            Self::Arrival(arrival) => arrival.build(),
        }
    }
}

/// A player's `WORLD_PLAYER_FULL_DATA` before it is built ([`Arrival::build`]): what the hub
/// entry builds the others' entity of the player from. It builds on any thread.
pub(crate) struct Arrival {
    entry: Arc<HubEntry>,
    entity: u64,
    profile: PlayerProfile,
    ids: OwnIds,
    social_id: i64,
}

impl Arrival {
    /// The message ([`HubEntry::others_entity`], [`protocol::player_full_data_of`]); `None` when
    /// the builder fails (a bug, logged).
    pub(crate) fn build(&self) -> Option<RawMessage> {
        let entity = (self.entry).others_entity(&self.profile, &self.ids, self.social_id)?;
        Some(protocol::player_full_data_of(self.entity, &entity))
    }
}

/// A world as the host reports it: its store row and the block players appear on, `None` when
/// it could not be loaded (it is then not served).
#[derive(Debug, Clone)]
pub(crate) struct HostedWorld {
    pub(crate) world: World,
    pub(crate) spawn: Option<[i32; 3]>,
    /// For an adventure world of a tier, its map's dungeons as its entry lists them
    /// ([`WorldHost::entry_dungeon_map`]).
    pub(crate) dungeon_map: Option<Vec<u8>>,
    /// For a run's world, its floor's zone level, which its entry's definition gives
    /// (`crate::protocol::WorldDefinition::tower`).
    pub(crate) level: Option<ZoneLevel>,
    /// The world services its entry adds to the hub's: a club's world's chests
    /// ([`WorldHost::club_services`]), a coin game's game and scoreboard.
    pub(crate) services: Vec<crate::world::content::ServiceEntity>,
    /// For a coin game's or a PvP match's world, its map, which its entry's definition gives
    /// ([`crate::world::minigame_entry`]).
    pub(crate) map: Option<GameMap>,
    /// For a run's world, its Pinnacle's pad, zone name and lighting
    /// ([`libretrv_world::pads::Pads::pinnacle_zone`]), which its entry's definition gives.
    pub(crate) pinnacle: Option<libretrv_world::tower::PinnacleZone>,
    /// For a club's world, its terraformed zones (`libretrv_world::terraform`), which its entry's
    /// definition lists.
    pub(crate) terraformed: Vec<libretrv_world::club_world::ClubZone>,
}

/// A coin game's or a PvP match's map and look, for its entry ([`crate::world::minigame_entry`]).
#[derive(Debug, Clone)]
pub(crate) struct GameMap {
    /// The map's path: the challenge table's, or the archive's for a match.
    pub(crate) path: String,
    /// A PvP match's scenario key and display name; `None` for a coin game.
    pub(crate) pvp: Option<[String; 2]>,
    /// Its `pvpteams` teams.
    pub(crate) teams: Vec<crate::protocol::minigames::Team>,
}

/// The client's text of placement bit 0x04 (FACT, "There is a limit to how many plants can be
/// placed in a club").
const MAX_GARDENING: &str = "$PlaceableNotWhenAtMaxGardening";

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's chosen collectables:
/// an object from the `KCollectionType` (as text) to the key (`WorldHost::equip`).
pub(crate) const COLLECTIONS_KEY: &str = "collections";

/// The key of `profile_meta`'s `extra` under which trvd keeps the Shadow Tower floors a player
/// cleared ([`libretrv_world::tower::Clears`]).
pub(crate) const CLEARS_KEY: &str = "shadow_tower";

/// The key of `profile_meta`'s `extra` under which trvd keeps the weeks a player was given a
/// Shadow Tower floor's souls ([`libretrv_world::locks::Souls`]).
pub(crate) const SOULS_KEY: &str = "shadow_tower_souls";

/// The key of `profile_meta`'s `extra` under which trvd keeps the best times of a player's
/// Shadow Tower clears ([`libretrv_world::tower::Times`]).
pub(crate) const TIMES_KEY: &str = "shadow_tower_times";

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's styles: an object from
/// the class wire number (as text) to an object from the item type (as text) to the style's name
/// (`WorldHost::style`).
pub(crate) const STYLES_KEY: &str = "styles";

/// Each class's styles by item type ([`PlayerProfile::styles`]).
type Styles = BTreeMap<i64, BTreeMap<i64, String>>;

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's loot-all rarity, an
/// integer (`SetMinLootAllRarity`, `WorldHost::set_loot_all_rarity`).
pub(crate) const LOOT_RARITY_KEY: &str = "loot_all_rarity";

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's costumes: an object
/// from the class wire number (as text) to the skin's stem (`WorldHost::costume`).
pub(crate) const COSTUMES_KEY: &str = "costumes";

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's secondary skins: an
/// object from the class wire number (as text) to the list of their stems (`WorldHost::costume`).
pub(crate) const SECONDARY_SKINS_KEY: &str = "secondary_skins";

/// `profile`, whose active class is at `progress` after a level up of `levels`, as it was before:
/// that class at the level it came from ([`HubEntry::changes`] lays both out).
pub(crate) fn before_level_up(
    profile: &PlayerProfile,
    progress: Progress,
    levels: u32,
) -> PlayerProfile {
    let mut before = profile.clone();
    before.progress.insert(
        profile.active_class,
        Progress::at(progress.level.saturating_sub(levels), 0),
    );
    before
}

/// Why a collectable was not chosen ([`WorldHost::equip`]). Messages hold no key.
#[derive(Debug, thiserror::Error)]
pub(crate) enum EquipRefusal {
    #[error("the player is in no world")]
    NotInWorld,
    #[error("no collectable of that kind and key is owned")]
    Unknown,
    #[error("the player's flask did not read")]
    FlaskUnread,
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Why a style was not put on or taken off ([`WorldHost::style`]). Messages hold no name.
#[derive(Debug, thiserror::Error)]
pub(crate) enum StyleRefusal {
    #[error("the player is in no world")]
    NotInWorld,
    #[error("no style of that name")]
    Unknown,
    #[error("the style's item type hangs on no part of the player's class")]
    NotForClass,
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Why a costume or a secondary skin was not put on or taken off ([`WorldHost::costume`]).
/// Messages hold no name.
#[derive(Debug, thiserror::Error)]
pub(crate) enum CostumeRefusal {
    #[error("the player is in no world")]
    NotInWorld,
    #[error("no costume or secondary skin of that name")]
    Unknown,
    #[error("the costume is another class's")]
    NotForClass,
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Why a class switch did not happen. Messages hold local ids and class numbers only.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ClassRefusal {
    #[error("the player is not in a world")]
    NotInWorld,
    #[error("class number {0} is not in the class table")]
    UnknownNumber(i64),
    #[error("the product names a class that is not in the class table or has no class number")]
    UnknownKey,
    #[error(transparent)]
    World(#[from] WorldError),
}

/// A class switch that happened, or a class bought in the store and made active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassSwitch {
    pub(crate) class: ClassId,
    /// Its wire number ([`ClassNumbering`]).
    pub(crate) wire: i64,
    /// The class file stem (game vocabulary, safe to log).
    pub(crate) key: String,
    /// Whether the class changed (false when the player already had it).
    pub(crate) changed: bool,
    /// The class's subclass, its wire number, -1 for none: the reply's `OnSubclassChangeComplete`
    /// ([`protocol::class_switch_reply`]).
    pub(crate) subclass: i64,
    /// The ids of the player's own entity from the switch on: its entity id and those of the
    /// entities it embeds, fresh from the counter for the items the new class replaced
    /// ([`HubEntry::renewed_roles`]), the others kept.
    pub(crate) ids: OwnIds,
    /// The switcher's own update ([`HubEntry::changes`]), which its connection sends after the
    /// reply (`crate::world::game`): empty when the class did not change, or without the
    /// player's profile.
    pub(crate) own: Vec<(u64, Vec<u8>)>,
}

impl ClassSwitch {
    /// The update of the switcher's own entity ([`ClassSwitch::own`]); `None` when the class did
    /// not change or nothing was built.
    pub(crate) fn own_update(&self) -> Option<RawMessage> {
        (self.changed && !self.own.is_empty())
            .then(|| class_switch_update(self.ids.entity, self.own.clone()))
    }
}

/// Who hears a player speak ([`WorldHost::listeners`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listeners {
    /// The name the others know the speaker by: its entity's, the one their clients look a chat
    /// line's sender up by (`crate::protocol::player_line`).
    pub(crate) name: String,
    /// The accounts of the game clients that hear it, in no order.
    pub(crate) accounts: Vec<AccountId>,
}

/// A player's attack, as its game connection reports it (module docs): libretrv-world's
/// ([`libretrv_world::Strike`]).
pub(crate) use libretrv_world::Strike;

/// A player's last melee swing on a bone ([`WorldHost::melee_of`]).
#[derive(Debug, Clone, PartialEq)]
struct LastSwing {
    /// The ability prefab whose swings it played.
    ability: String,
    /// Which of them.
    variant: usize,
    /// When it began.
    began: Instant,
    /// How fast its animation played ([`WorldHost::attack_rate`]).
    rate: f32,
}

impl LastSwing {
    /// How far into its animation it is at `now`, in seconds at speed 1.
    fn elapsed(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.began).as_secs_f32() * self.rate
    }
}

/// The attack speed stat, `AttackSpeed` (FACT, the stat names of `FUN_140873600`).
const ATTACK_SPEED: usize = 15;

/// A player in a world, as the host tracks it.
struct Member {
    account: AccountId,
    entity: EntityId,
    /// Its world connection's outbox.
    world: Lane,
    /// How often its lossy messages were dropped because its client stopped reading.
    dropped: u64,
    /// Since its world last counted it ([`WorldHost::metrics`]), beside its lanes' counts: the
    /// movement relays its movement ticks sent ...
    relayed: u64,
    /// ... the map columns streamed to it ...
    streamed: u64,
    /// ... and the times streaming found its map-data outbox too full ([`WorldTraffic`]).
    held_back: u64,
    seat: Seat,
    /// When its login began, in milliseconds since the epoch ([`Join::started`]): what its bait is
    /// kept with across a world change (`lootbox::BAIT_KEY`); `None` for a puppet.
    login: Option<u64>,
    /// The yaw its last movement update carried (`f32` bits), so a turn goes out once.
    told_yaw: Option<u32>,
    /// The velocity the others were last told of (`f32` bits), so a change goes out once.
    told_velocity: Option<[u32; 3]>,
    /// When the others were last told its transform ([`TRANSFORM_PERIOD`]).
    transform_at: Option<Instant>,
    /// Where the others' clients have it, and when: its last transform carried along the
    /// velocities told since ([`MAX_DRIFT`]).
    carried: Option<([f32; 3], Instant)>,
    /// Its map-data connection's outbox, `None` for a puppet.
    map: Option<Lane>,
    /// When it joined: map streaming holds its columns for a while after ([`StreamPacing`]).
    joined: Instant,
    /// When map streaming last sent it columns ([`StreamPacing::period`]).
    streamed_at: Option<Instant>,
    /// A teleport's columns still to go at once, as the ground pool makes them
    /// ([`WorldHost::send_burst`]).
    burst: Option<mapdata::Burst>,
    /// A dungeon portal's trip it took, when it goes and where ([`WorldHost::portal_trip`]).
    trip: Option<(Instant, [f32; 3])>,
    /// The ids of the entities its own entity embeds ([`Join::embedded`]): a class switch renews
    /// those of the class abilities it replaces ([`ClassSwitch::ids`]), a level up those of the
    /// abilities it unlocks, and a newly chosen collectable its own alone ([`WorldHost::equip`]).
    embedded: Vec<u64>,
    /// While a level up is told: the ids its own entity had before it, which the own client and
    /// the others still hold ([`WorldHost::strike`]).
    level_up_ids: Option<OwnIds>,
    /// The swaps its bar was last built with ([`WorldHost::swap_ins`]), against which an
    /// effect's swap is told ([`WorldHost::follow_swaps`]).
    swaps: BTreeMap<String, Equippable>,
    /// What its pickers play ([`WorldHost::picks_now`]), with no slot swap laid over.
    picks: BTreeMap<String, Pick>,
    /// The slot swaps its player held when its bar was last told
    /// ([`WorldHost::follow_slot_swaps`]).
    slot_swaps: Vec<HeldSwap>,
    /// The polymorph its player wore when its look was last told ([`WorldHost::follow_form`]).
    form: Option<Polymorph>,
    /// The key of the conveyance form its player holds ([`WorldHost::start_form`]).
    shape: Option<String>,
    /// Its client mounted in the form, which then ends when the client is off again
    /// ([`WorldHost::ride_while_blocked`]).
    leaving: bool,
    /// What its fuel pickers were last told to play, by key, none when absent
    /// ([`WorldHost::follow_fuel_picks`]).
    fuel_picks: BTreeMap<String, String>,
    /// The use its last picker's begin started ([`WorldHost::picked_begin`]).
    picked: Option<PickedUse>,
    /// The name the others see instead of the display name ([`Join::shown_name`]).
    shown_name: Option<String>,
    /// Its last melee swing on a bone ([`WorldHost::melee_of`]).
    swing: Option<LastSwing>,
    /// The collectables it chose, by kind, as the store keeps them ([`COLLECTIONS_KEY`]): read
    /// at the join and kept with each choice, so that its own entity and the others' view of it
    /// hold the same ones.
    selected: BTreeMap<i64, String>,
    /// The collectables it starred, as the store keeps them (`collections`'s
    /// [`collections::FAVORITES_KEY`]): read at the join and kept with each star.
    favorites: crate::world::content::Favorites,
    /// The emblems it put in the flask's two slots, as the store keeps them (`flask`'s
    /// [`flask::FLASK_KEY`]): read at the join and kept with each placement.
    emblems: [String; 2],
    /// The styles it put over its gear, as the store keeps them ([`STYLES_KEY`]).
    styles: Styles,
    /// The looks it put on its ally by class, as the store keeps them (`collections`'s
    /// [`collections::ALLY_LOOKS_KEY`]).
    ally_looks: BTreeMap<i64, crate::world::content::AllyLook>,
    /// Its Recently Acquired and Recently Equipped lists, as the store keeps them (`collections`'s
    /// [`collections::RECENT_KEY`]).
    recent: crate::world::content::RecentLists,
    /// The geode companions its bags took that it had not earned, collected at the next think
    /// ([`WorldHost::collect_companions`]).
    companions: Vec<String>,
    /// Its classes' barbershop heads, as the store keeps them (`barbershop`'s
    /// [`barbershop::HEADS_KEY`]), and the head its open preview has chosen so far.
    heads: (
        crate::world::content::CustomHeads,
        Option<crate::world::content::CustomHead>,
    ),
    /// Its weapon slot's hide mask, as its client last set it ([`WorldHost::hide_weapon`]).
    weapon_hidden: i64,
    /// The item and interaction counter of the use waiting for its client's answer
    /// (`lootbox`'s [`WorldHost::use_box`], [`WorldHost::answer_use`]).
    asking: Option<(i64, i64)>,
    /// The slot of the conveyance it rides, through a glide the one it rode before, as its client
    /// last told it ([`WorldHost::ride`]).
    riding: Option<i64>,
    /// What it rides as a newcomer's copy of it is spawned with it ([`WorldHost::ride`],
    /// [`WorldHost::shown_profile`]).
    mount: protocol::MountState,
    /// While it rides: the kind and key of each collectable it rides (the conveyance, the wings
    /// through a glide), which its bar keeps showing and owns until the ride ends, whatever its
    /// account's ownership says (`collections`).
    ride_pin: Vec<(i64, String)>,
    /// The launchers on its bar while it rides that conveyance ([`PlayerProfile::launchers`]).
    launchers: Vec<Equippable>,
    /// The block converters that conveyance gives it, which wear what it passes
    /// ([`WorldHost::ride`]).
    converters: Vec<BlockConverter>,
    /// The riding abilities of that conveyance that water or harvest what it passes (`garden`).
    tenders: Vec<garden::Tender>,
    /// The tenders its chosen ally's effects give it, ridden or not (`garden`).
    ally_tenders: Vec<garden::Tender>,
    /// Its watering can's or Insta-Grower's hold under way (`garden`).
    hold: Option<garden::Hold>,
    /// The particle mappings of the boat it sails ([`PlayerProfile::boat`]).
    boat: EffectMappings,
    /// The costume it chose per class, as the store keeps them ([`COSTUMES_KEY`]).
    costumes: BTreeMap<i64, String>,
    /// The secondary skins it put on per class, as the store keeps them
    /// ([`SECONDARY_SKINS_KEY`]).
    secondary: BTreeMap<i64, Vec<String>>,
    /// Its look as its own client and the others were last told it (`crate::world::content`'s look
    /// of gear): what an equip's look is told against ([`WorldHost::keep_look`]).
    look: Option<Look>,
    /// Its TRV mastery, as the store keeps it (`progress::MASTERY_KEY`).
    mastery: libretrv_world::progress::Mastery,
    /// Its Geode mastery, as the store keeps it (`progress::GEODE_MASTERY_KEY`).
    geode_mastery: libretrv_world::progress::Mastery,
    /// Its Battle Level, as the store keeps it (`progress::BATTLE_MASTERY_KEY`).
    battle_mastery: libretrv_world::progress::Mastery,
    /// Its loot-all rarity, as the store keeps it ([`LOOT_RARITY_KEY`]): `Loot (0)` takes gear
    /// from it up.
    loot_rarity: i64,
    /// Its class list's sort, as the store keeps it (`progress::CLASS_SORT_KEY`).
    class_sort: i64,
    /// Its privilege level, as the store keeps it (`progress::PRIVILEGE_KEY`); 0 a player's.
    privilege: i64,
    /// When its account's Patron ends, Unix milliseconds by the registry's wall clock
    /// ([`WorldHost::patron_at_join`]); `None` when it is no Patron.
    patron: Option<i64>,
    /// Its Chaos Factor, as the store keeps it (`chaos_factor::CHAOS_FACTOR_KEY`).
    chaos_factor: chaos_factor::ChaosRecord,
    /// Its Star Bar, as the store keeps it (`star_bar::STAR_BAR_KEY`), on its day; `None` when the
    /// stored one did not read, its chests then giving it nothing ([`WorldHost::chest_rewards`]).
    star_bar: Option<star_bar::StarBar>,
    /// The weekday its Daily Bonus is of (`daily_bonus`).
    bonus_day: i64,
    /// Its account's rested pool (`rested`).
    rested: rested::Pool,
    /// Its tome bars, as the store keeps them (`tomes::TOMES_KEY`), in this week; `None` when the
    /// stored ones did not read, its chests then charging nothing.
    tomes: Option<protocol::Tomes>,
    /// Its hourly challenges (`challenges::CHALLENGES_KEY`), as its own 0x250 holds them; `None`
    /// when the stored ones did not read, its player then taking no part.
    challenger: Option<challenges::Challenger>,
    /// Its quest record and its owner (`quest_ledger`), as its own 0x23A holds it; `None` when
    /// the store could not be read, its player then taking none.
    quests: Option<quest_ledger::QuestLedger>,
    /// Whether it came back after Welcome Back's absence and is put on its effect once in play
    /// (`welcome_back`).
    welcome_due: bool,
    /// Where it last moved and the blocks walked since its last `walk` step
    /// ([`WorldHost::walked`]).
    walk: Option<([f32; 3], f32)>,
    /// Its New Player Rewards' days (`new_player::NEW_PLAYER_KEY`); `None` when the schedule does
    /// not run or the stored days did not read, its window then shut.
    new_player: Option<protocol::LoginDays>,
    /// Whether its account holds hidden waiting claims, which its
    /// chests retry until they pay ([`WorldHost::pay_hidden`]).
    hidden: bool,
    /// The community chest whose window it opened last ([`WorldHost::world_interaction`]): the
    /// one its moves on the world's `gmworldinventory` service go to.
    open_chest: Option<EntityId>,
    /// What its account earned of the collectables, and its all-collections switch
    /// ([`WorldHost::stored_collected`]).
    collected: crate::world::content::Collected,
    /// The recipes its account unlocked ([`WorldHost::stored_recipes`]).
    recipes: std::collections::BTreeSet<String>,
    /// Its lockbox karma, as the store keeps it (`lootbox::KARMA_KEY`), kept with each open that
    /// changes it; `None` when the stored value did not read, its opens then storing nothing.
    karma: Option<libretrv_world::lootbox::Karma>,
    /// The claims its Claims window lists, as its client was told them ([`WorldHost::listed_claims`]).
    claims: Vec<claims::Listed>,
    /// When its last CLAIM was paid or refused ([`WorldHost::claim`]).
    claimed: Option<Instant>,
    /// When its last CLAIM ALL was answered ([`WorldHost::claim_all`]).
    claimed_all: Option<Instant>,
    /// When it last typed `/redeem` ([`WorldHost::redeem_code`]).
    redeemed: Option<Instant>,
    /// Its counters (`tally`); `None` when the stored ones did not read, its play then counting
    /// nothing.
    tally: Option<tally::Tally>,
    /// Its leaderboard requests (`boards`).
    asks: boards::Asks,
    /// Its ability inputs, which its game connection fills ([`WorldHost::drain_inbox`]).
    inbox: Inbox,
    /// What its client was told of the maps whose deltas carry their size (`encode::Told`).
    told: encode::Told,
    /// Its progression statuses by system, as the store keeps them (`progression`'s
    /// [`progression::PROGRESSION_KEY`]).
    progression: BTreeMap<String, libretrv_world::progression::Status>,
    /// The merchant's hub-entry spawn whose store it has open (`merchants`), until its
    /// `NotifyFinished` or its leave.
    merchant: Option<EntityId>,
    /// The gated entities its client holds, by entity id, and its own entries there
    /// (`visibility`).
    gated: BTreeMap<u64, visibility::Gated>,
    /// Its account's NPC store purchases by offer key, as the store keeps them (`merchants`'
    /// [`merchants::NPC_PURCHASES_KEY`]).
    npc_purchases: BTreeMap<String, i64>,
    /// What its own Marketplace slots were told (`market`).
    market: market::MarketView,
    /// The fixture buffs of its primary club it was last given (`club_fixtures`).
    club_buffs: Vec<libretrv_content::tables::Modifier>,
    /// The fixture effects beyond buffs it last wore (`club_fixtures`,
    /// [`libretrv_world::abilities::FIXTURE_WORN`]).
    club_worn: Vec<String>,
    /// Its titles and name colours, as the store keeps them (`titles`).
    titles: titles::Held,
    /// The flags its client set, as the store keeps them (`prefs`).
    flags: crate::world::content::ClientFlags,
    /// Its movement checks in this world (`motion`).
    moves: motion::MoveCheck,
}

/// The connections a [`Member`]'s lanes feed, as its logs name them ([`Member::note`]).
const WORLD: &str = "world";
const MAP_DATA: &str = "map-data";

impl Member {
    /// Its mastery of `track`.
    fn track(&self, track: Track) -> libretrv_world::progress::Mastery {
        match track {
            Track::Trv => self.mastery,
            Track::Geode => self.geode_mastery,
            Track::Pvp => self.battle_mastery,
        }
    }

    /// Its mastery of `track`, to change.
    fn track_mut(&mut self, track: Track) -> &mut libretrv_world::progress::Mastery {
        match track {
            Track::Trv => &mut self.mastery,
            Track::Geode => &mut self.geode_mastery,
            Track::Pvp => &mut self.battle_mastery,
        }
    }

    /// Adds what it counted since the last call to `world`'s traffic.
    fn count_into(&mut self, world: &mut WorldTraffic) {
        world.add(&WorldTraffic {
            world: self.world.take_counts(),
            map: self.map.as_mut().map(Lane::take_counts).unwrap_or_default(),
            relays: std::mem::take(&mut self.relayed),
            columns: std::mem::take(&mut self.streamed),
            held_back: std::mem::take(&mut self.held_back),
        });
    }

    /// Its outboxes now.
    fn outboxes(&self) -> OutboxRow {
        OutboxRow {
            world: self.world.occupancy(),
            map: self.map.as_ref().map(Lane::occupancy).unwrap_or_default(),
        }
    }

    /// Counts and logs what a send to its `connection`'s lane did ([`Lane::send`]).
    fn note(&mut self, connection: &'static str, pushed: Pushed) {
        match pushed {
            Pushed::Queued => {}
            Pushed::Dropped => {
                self.dropped += 1;
                if self.dropped.is_power_of_two() {
                    debug!(
                        account = %self.account,
                        connection,
                        dropped = self.dropped,
                        "the client reads too slowly; lossy messages waiting for it dropped"
                    );
                }
            }
            Pushed::FellBehind => info!(
                account = %self.account,
                connection,
                "the client stopped reading (what waits for it is full); that connection closes"
            ),
            Pushed::Gone => trace!(account = %self.account, connection, "outbox closed"),
        }
    }
}

/// A kill's experience for its killer's own client, as libretrv-world's `ExperienceGained` gives it
/// ([`WorldHost::route_with_progress`]).
struct Gain {
    amount: u32,
    progress: Progress,
    levels: u32,
}

/// libretrv-world's registry and trvd's delivery around it (module docs).
pub(crate) struct WorldHost {
    registry: Registry,
    classes: ClassNumbering,
    members: HashMap<SessionId, Member>,
    /// Each member's session by its player's entity.
    by_entity: HashMap<EntityId, SessionId>,
    /// The entities of the hidden puppets, which only puppets are told of
    /// ([`WorldHost::shown_to`]).
    hidden: HashSet<u64>,
    /// Each world's clock, from the first client that joined it ([`Join::clock`]).
    clocks: HashMap<WorldId, Arc<WorldClock>>,
    /// The maximum health the players get at their entry, in their seeds' base stats (module
    /// docs); their stats' modifiers add to it ([`libretrv_world::stats`]).
    player_health: f64,
    /// Whether the hubs' terrain is the entry's map columns (module docs): a hub's columns are
    /// then streamed and sent again after a protection switch, and its entry's map data encoded
    /// for the map-data connections ([`WorldHost::entry_map_data`]). Every hub is the entry's: a
    /// hub that takes over from an expired one is the same hub anew.
    hub_columns: bool,
    /// The hub's columns' block-entity updates, which the model does not hold and every message
    /// of their column carries ([`columns::block_entity_overrides`]).
    block_entities: BlockEntities,
    /// No block-entity updates, those of every other world's columns.
    no_block_entities: BlockEntities,
    /// The geode hub (`world.geode_hub`): its entry, whose spawns its players see, and its
    /// columns' block-entity updates.
    geode: Option<GeodeGround>,
    /// The caves' doors (`geode::travel`): `world.geode_caves`, and whether the caves' kits were
    /// read.
    caves: geode::travel::Doors,
    /// The adventure2 worlds whose placed portals lead in ([`AdventureGrounds::adventure2`]).
    adventure2: Vec<libretrv_world::worlds::WorldKey>,
    /// The hub stations' upgrades under way (`upgrades`, G9a).
    upgrades: upgrades::Upgrades,
    /// Each player's Egg Incubator and Reliquary Revealer (`timed_loot`, G9b).
    timed_loot: timed_loot::TimedLootHost,
    /// The block tool of every player, as libretrv-world decides its hits with it
    /// ([`Registry::hit_blocks`]): its power ([`build::BLOCK_TOOL_POWER`]) and what one hit does
    /// ([`build::hit_damage`]), the same for all, since every player trvd builds has trvd's
    /// base stats, stat 14 among them ([`BaseStats::of`]).
    tool: BlockTool,
    /// The hub entry: how the players see each other and each other's class switches
    /// ([`WorldHost::arrival`], [`WorldHost::class_change`]).
    entry: Arc<HubEntry>,
    /// The mob catalog that builds the births of `!spawn`'s mobs from the install's prefabs
    /// ([`WorldHost::set_mobs`]); `None` on content without them.
    mobs: Option<Arc<MobCatalog>>,
    /// Each admin's last blueprint stamp, for `!unstamp`; in memory only ([`WorldHost::stamp`]).
    stamps: HashMap<AccountId, LastStamp>,
    /// The accounts that may take any placed object away (`admin.chat_accounts`).
    admins: HashSet<AccountId>,
    /// How often a moving player's transform goes to the others ([`TRANSFORM_PERIOD`]; the
    /// host's tests set it to 0, a transform with every tick).
    transform_period: std::time::Duration,
    /// How map streaming paces the columns past a player's entry ([`StreamPacing::OFFICIAL`];
    /// trvd's tests stream at once).
    stream_pacing: StreamPacing,
    /// How movement is relayed and world events handed out ([`WorldHost::set_relaying`]).
    relaying: Relaying,
    /// The messages of the engine pass under way, by player, which go out at its end
    /// ([`WorldHost::route_engine`]); `None` outside one.
    pass: Option<BTreeMap<SessionId, Pass>>,
    /// The Shadow Tower, and where its stations' uses go ([`WorldHost::set_tower`]).
    tower: Option<(Arc<Tower>, UnboundedSender<crate::tower::Ask>)>,
    /// The Delve Gateways standing in this host's hubs, and the desk ([`delves::gateway`]).
    gateways: delves::gateway::Gateways,
    /// Where the world changes its placed portals ask for go ([`WorldHost::set_trips`]).
    trips: Option<UnboundedSender<crate::travel::Trip>>,
    /// The terraformers' picks and the map columns of their areas still to send
    /// ([`terraform::Terraforms`]).
    terraforms: terraform::Terraforms,
    /// The store's catalogue, whose claims play pays ([`WorldHost::set_catalog`]).
    catalog: Option<Arc<Catalog>>,
    /// Whether the players were last told a flash deal is live ([`WorldHost::tell_flash`]).
    flash: bool,
    /// What the NPC stores' clock last saw ([`WorldHost::follow_store_clock`]).
    store_clock: merchants::StoreClock,
    /// The hub entries' gated spawns and when the gates are next tested (`visibility`).
    entry_gates: visibility::EntryGates,
    /// The hub entries' store catalogs by prefab, read at their first use
    /// ([`WorldHost::hub_stores`]).
    hub_stores: std::sync::OnceLock<merchants::HubStores>,
    /// How many times the store's books had changed when the players were last told
    /// ([`WorldHost::tell_store`]); `None` before the first tick.
    store_changes: Option<usize>,
    /// The times of [`WorldHost::think`]'s phases, for `server.metrics`.
    think_phases: ThinkPhases,
    /// When the members' counters are written next (`tally`); `None` before the first timer.
    tallies_due: Option<Instant>,
    /// The class progress of members the store has not been given yet, by account and class
    /// wire number: written on the store thread's timer, at a leave and at shutdown
    /// ([`WorldHost::write_progress`]), not at each kill.
    progress_due: BTreeMap<(AccountId, u32), Progress>,
    /// The seats of the accounts whose changes a leave left unsaved, held until they are written
    /// (`unsaved`).
    held_seats: BTreeMap<AccountId, crate::world_threads::SeatGuard>,
    /// When the members were last told their changed counters (`tally`).
    tallies_told: Option<Instant>,
    /// The recipes the gardening badge's tier asks known (`badges`); none when its items teach
    /// none.
    badge_recipes: Option<BTreeSet<String>>,
    /// What each loaded world's players were sent, as its members last counted it
    /// ([`WorldHost::metrics`]).
    traffic: HashMap<WorldId, WorldTraffic>,
    /// The leaderboards tracked (`boards`), the first end of their periods to come, their
    /// rankings as last read, each with when, and whether it removes their old periods' scores
    /// ([`WorldHost::prune_board_scores`]).
    boards: Arc<boards::Boards>,
    boards_end: Option<i64>,
    /// Whether falling asleep sheds the worlds' ground caches ([`WorldHost::fell_asleep`]).
    shed_on_rest: bool,
    /// Whether an impossible teleport is put back (`world.snap_back`, `motion`); off in the
    /// host's tests.
    snap_back: bool,
    /// Whether every player counts as opted in to the e-mails (`world.email_opt_in`), which its
    /// `emailoptinstatus` objectives read (`adventures`).
    pub(crate) email_opt_in: bool,
    /// The config switches on (`crate::reach::on`): a data/golden_thread.yaml `auto_complete`
    /// step that waits for one's world completes at once only while it is off (`quest_ledger`).
    /// None in a host of the tests unless set.
    pub(crate) switches: BTreeSet<Switch>,
    /// The quest records of players who left that a leave could not write, by account
    /// (`quest_ledger`): written at each flush, handed over with the account's seat (`unsaved`).
    quests_due: BTreeMap<AccountId, libretrv_world::adventures::Adventurer>,
    rankings: HashMap<i64, (Instant, Arc<Vec<protocol::BoardRow>>)>,
    prunes_boards: bool,
    /// The contests it lists and pays and since when they pay, `None` while they are off
    /// ([`WorldHost::set_contests`]), when the next pays every member, and the ended periods'
    /// rankings they paid by, by board and end (`contests`).
    contests: Option<(Arc<Contests>, i64)>,
    contests_at: Option<i64>,
    contest_rankings: HashMap<(i64, i64), Arc<Vec<protocol::BoardRow>>>,
    /// The hourly challenges' schedule, trvd's one ([`WorldHost::set_schedule`]), the admin's
    /// hold on it, shared by every host, and what each world's players were last told of it
    /// (`challenges`).
    schedule: Arc<Schedule>,
    challenge_override: Arc<Mutex<Override>>,
    challenge_runs: HashMap<WorldId, challenges::Told>,
    /// The live events, which each entry shows at its time and a craft is checked by
    /// ([`WorldHost::set_live_events`]); `None` without the entry's, when no event is on.
    live_events: Option<Arc<EventSchedule>>,
    /// The event calendar, what it has on today ([`WorldHost::follow_calendar`]), the hub
    /// entry's invasion service, which warns of each invader, and the worlds (with their seeds)
    /// whose invasion is decided (`calendar`).
    calendar: Arc<Calendar>,
    today: content::Today,
    /// The wall time the host first followed the calendar, Unix ms: the cleanup lists dated
    /// before it are not run (`calendar`).
    calendar_since: Option<i64>,
    invasion_service: Option<u64>,
    invasions_decided: HashSet<(WorldId, Option<i64>)>,
    /// Whether the Chaos Forge's weekly event is on ([`WorldHost::set_chaos_forge_event`]).
    chaos_forge_event: bool,
    /// The coin games trvd plays, `None` without the dungeon archive
    /// ([`WorldHost::set_minigames`]), the game of each coin game's world here, and the portal
    /// the hub here stands for its challenge (`minigame`).
    minigames: Option<Arc<crate::world::content::Minigames>>,
    games: HashMap<WorldId, minigame::Game>,
    minigame_portal: Option<Option<String>>,
    /// The PvP match of each match's world here, the cell naming the one whose lobby the hub's
    /// portal leads to, and the portal the hub here stands for it (`pvp`).
    matches: HashMap<WorldId, pvp::Match>,
    /// The tether groups of each world here (`tether`).
    tethers: HashMap<WorldId, tether::Tethers>,
    /// The players queued at the private PvP matchmakers here (`duel`).
    private_queues: duel::Queues,
    /// The Public Delve Queue's sign, with `world.delves` (`delves::public`).
    delve_sign: Option<delves::public::Sign>,
    pvp_open: Arc<Mutex<Option<OpenMatch>>>,
    pvp_portal: Option<Option<String>>,
    /// The yearly events whose daily adventures the players and the hub here were last shown
    /// (`adventures`).
    events_shown: adventures::EventsShown,
    /// What the givers were last told offering (`adventures`).
    givers_told: adventures::GiversTold,
    /// How far each Geode cave's events were read (`adventures`, G12).
    caves_read: adventures::CavesRead,
    /// The server's telemetry and what this host counted for it since the last metrics copy,
    /// `None` while it is off ([`WorldHost::merge_telemetry`]).
    telemetry: Arc<crate::telemetry::Telemetry>,
    tally: Option<crate::telemetry::book::HostTally>,
    /// The club book (`crate::clubs`), which 0x188 shows; none before [`WorldHost::set_clubs`].
    clubs: Option<libretrv_world::clubs::SharedClubs>,
    /// Where club log entries and club experience go ([`WorldHost::set_club_posts`]).
    club_posts: Option<UnboundedSender<crate::clubs::ClubPost>>,
    /// The hub's club portals (`club_hq`).
    club_hq: club_hq::ClubHq,
    /// Where the clubs whose fixtures this host changed go, for `crate::clubs` to tell their
    /// members ([`WorldHost::set_club_news`]); none in a test.
    club_news: Option<UnboundedSender<libretrv_store::ClubId>>,
    /// Where the lines for every player go ([`WorldHost::set_shouts`]); none in a test.
    shouts: Option<crate::broadcasts::Shouts>,
    /// The end of the rent period the fixture buffs were last given for (`club_fixtures`).
    fixture_period_end: Option<i64>,
    /// The last think's phases (inbox, worlds, route, flush) and the engine events it routed,
    /// for a slow think's sample ([`WorldHost::after_think`]).
    last_think: ([std::time::Duration; 4], usize),
    /// The columns the worlds had made at the last metrics copy, while telemetry is on.
    columns_at_copy: u64,
    /// The titles of the hub entry's `TitleService` (`titles`).
    titles: Arc<libretrv_content::tables::TitleBook>,
    /// Each loaded world's ended quests, by quest entity id: their cell and region shape, as 0xC6
    /// f6 lists them (`golden_thread`'s `note_quest_end`).
    quests_done: HashMap<libretrv_store::WorldId, BTreeMap<u64, ([i32; 3], i64)>>,
}

/// One player's messages of an engine pass: its world events, its block hits and regrowth, which
/// go lossy, and its block changes, which go reliably.
#[derive(Default)]
struct Pass {
    world: Vec<(RawMessage, Delivery)>,
    damage: Vec<RawMessage>,
    changes: Vec<RawMessage>,
}

/// The use a picker's begin started ([`WorldHost::picked_begin`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PickedUse {
    /// Its interaction's counter.
    counter: i64,
    /// The entity id of the item it plays.
    item: u64,
    /// That item's slot type, which `VerifySlot` should name.
    slot: i64,
    /// The slot type of the weapon that chose it (the 0x224's f1); `None` for a bare picker's,
    /// which no 0x224 follows.
    weapon_slot: Option<i64>,
    /// Whether the game connection swings it ([`WorldHost::picked_swings`]), so the host tells
    /// the others of it, and the use lasts until its end.
    melee: bool,
    /// Whether it plays a charged shooter (0xBE), which a slot swap's start or end releases
    /// ([`WorldHost::follow_slot_swaps`]).
    charged: bool,
}

/// Which equip request a player sent ([`WorldHost::equip_request`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EquipRequest {
    /// `EquipItem`.
    Equip,
    /// `UnequipItem`.
    Unequip,
    /// `UnequipAndRemove`.
    Remove,
}

/// A request of the gem window, on the gems component 0x2D6 (`libretrv_world::sockets`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GemRequest {
    /// `Equip (gem slot, source slot, source container)`.
    Socket {
        /// The active class's gem slot, 0 to 11.
        index: i64,
        /// The gem's slot in its container.
        slot: i64,
        /// The container's registry index.
        container: i64,
    },
    /// `Unequip (gem slot, gem entity, keep, target slot)`.
    Remove {
        /// The active class's gem slot, 0 to 11.
        index: i64,
        /// The gem's entity id.
        gem: i64,
        /// Whether the gem goes to the bag (else it is destroyed).
        keep: bool,
        /// The bag slot it goes to, when that is free.
        target: i64,
    },
}

/// The world service whose `ServiceInventory` the client's community chest window uses
/// ([`WorldHost::chest_service`]; OBSERVED, the hub's entry and the rig).
const CHEST_SERVICE: &str = "gmworldinventory";

/// Whether a placed object of prefab `path` is a chest whose window the client opens: the
/// personal chest (FACT, the install's one prefab with 0xF0), a community chest or a club's
/// (`libretrv_world::chests`).
fn is_chest(content: &libretrv_world::WorldContent, path: &str) -> bool {
    path.eq_ignore_ascii_case(PERSONAL_CHEST) || content.chest_kind(path).is_some()
}

/// The personal chest's prefab (FACT, the install: the only prefab with component 0xF0, which
/// names PersonalChest1).
const PERSONAL_CHEST: &str = "placeable/chest_personal_basic_interactive";

/// How far `at` is from the middle of `cell`, in blocks.
fn away(cell: BlockPos, at: Position) -> f32 {
    let [x, y, z] = cell.to_array().map(|at| at as f32 + 0.5);
    ((x - at.x).powi(2) + (y - at.y).powi(2) + (z - at.z).powi(2)).sqrt()
}

/// The portal data of the captured spawn `spawn`: its prefab's in `book` when it names one (`!`
/// before its path, as captured), else its own entity's 0x134.
fn spawn_portal(
    spawn: &protocol::messages::WorldSpawnEntity,
    book: &PortalBook,
) -> Option<PlacedPortal> {
    match spawn.asset_path.as_deref() {
        Some(path) => book.get(path.trim_start_matches('!')).cloned(),
        None => {
            let entity = libretrv_content::binfab::parse_entity(&spawn.entity).ok()?;
            PlacedPortal::of(&entity)
        }
    }
}

/// The block a position stands in, as spawn coordinates (`[0, 0, 0]` for one outside the `i32`
/// range, which libretrv-world never lets a player reach).
fn block_of(position: Position) -> [i32; 3] {
    position.block().map_or([0, 0, 0], BlockPos::to_array)
}

/// An entity id as an int64 parameter or field: its eight bytes as they are.
fn id64(entity: EntityId) -> i64 {
    entity.0 as i64
}

/// `time` in nanoseconds, as `server.metrics` gives times.
fn nanos(time: std::time::Duration) -> u64 {
    u64::try_from(time.as_nanos()).unwrap_or(u64::MAX)
}

/// The world map's dungeons of the loaded adventure world `world` ([`WorldHost::entry_dungeon_map`]).
fn dungeon_map_of(registry: &Registry, world: WorldId) -> Option<Vec<u8>> {
    let ground = registry.instance(world)?.adventure_ground()?;
    let mapped = crate::world::content::map_records(&ground);
    info!(world = %world, dungeons = mapped.len(), "the world map lists the world's dungeons");
    Some(crate::world::content::dungeon_map_body(&mapped))
}

/// [`dungeon_map_of`] with the dungeons found since after it and the cleared ones marked: the
/// body every whole update of the map sends ([`WorldHost::dungeon_marks`]), the arrival still
/// first.
fn marked_map_of(registry: &Registry, world: WorldId) -> Option<Vec<u8>> {
    let (mapped, cleared) = map_now(registry, world)?;
    Some(crate::world::content::dungeon_map_body_with(
        &mapped, &cleared,
    ))
}

/// The world map's records of the loaded adventure world `world` now, the dungeons found since its
/// load after its own (`Instance::found_dungeons`), and the origins of those cleared.
fn map_now(
    registry: &Registry,
    world: WorldId,
) -> Option<(Vec<crate::world::content::MapRecord>, Vec<[i32; 3]>)> {
    let instance = registry.instance(world)?;
    let ground = instance.adventure_ground()?;
    let found = instance.found_dungeons();
    let mapped = crate::world::content::map_records_found(&ground, found);
    let cleared: Vec<[i32; 3]> = (mapped.iter())
        .map(|record| record.origin)
        .filter(|&origin| instance.dungeon_cleared(origin))
        .collect();
    Some((mapped, cleared))
}

/// Each player and delve mob of `events` whose asset-form birth (`libretrv_world::delves`'
/// `SpawnForm::Asset`) the player is told with its activation later in the same events
/// ([`WorldHost::route`]).
fn riding_births(events: &[Outgoing]) -> HashSet<(SessionId, EntityId)> {
    use libretrv_world::delves::types::SpawnForm;
    let mut born = HashSet::new();
    let mut riding = HashSet::new();
    for out in events {
        match &out.event {
            WorldEvent::MobSpawned(view)
                if (view.delve.as_ref()).is_some_and(|birth| birth.form == SpawnForm::Asset) =>
            {
                born.insert((out.to, view.entity));
            }
            WorldEvent::MobActivated { mob, .. } if born.contains(&(out.to, *mob)) => {
                riding.insert((out.to, *mob));
            }
            _ => {}
        }
    }
    riding
}

/// Where the grants of the first quest's end in `events` stop: after the last experience gained
/// between its `QuestCompleted` and the next prop's spawn, its chest; `None` for no quest's end
/// with experience.
fn quest_grants_end(events: &[Outgoing]) -> Option<usize> {
    let ended = |out: &Outgoing| matches!(out.event, WorldEvent::QuestCompleted { .. });
    let first = events.iter().position(ended)?;
    let chest = |out: &Outgoing| matches!(out.event, WorldEvent::PropSpawned { .. });
    let until = events[first..].iter().position(chest);
    let until = until.map_or(events.len(), |at| first + at);
    let gained = |out: &Outgoing| matches!(out.event, WorldEvent::ExperienceGained { .. });
    let last = events[first..until].iter().rposition(gained)?;
    Some(first + last + 1)
}

/// The player entity an event is about, if it is about one.
fn event_subject(event: &WorldEvent) -> Option<u64> {
    match event {
        WorldEvent::PlayerSpawned(view) => Some(view.entity.0),
        WorldEvent::PlayerDespawned { entity }
        | WorldEvent::PlayerMoved { entity, .. }
        | WorldEvent::ClassChanged { entity, .. }
        | WorldEvent::HealthRegenerated { entity, .. } => Some(entity.0),
        WorldEvent::PlayerHurt { victim, .. }
        | WorldEvent::PlayerDied { victim, .. }
        | WorldEvent::Knockout { victim, .. } => Some(victim.0),
        WorldEvent::Healed { target, .. } => Some(target.0),
        WorldEvent::RespawnAllowed { entity }
        | WorldEvent::RespawnHeld { entity }
        | WorldEvent::PlayerRespawned { entity, .. }
        | WorldEvent::PlayerTaken { entity, .. } => Some(entity.0),
        WorldEvent::LiquidChanged { player, .. }
        | WorldEvent::InventoryChanged { player, .. }
        | WorldEvent::EquipmentChanged { player, .. }
        | WorldEvent::StatsChanged { player, .. }
        | WorldEvent::InteractionStarted { player, .. }
        | WorldEvent::InteractionEnded { player }
        | WorldEvent::InteractionCancelled { player, .. }
        | WorldEvent::EnergySet { player, .. }
        | WorldEvent::CooldownStarted { player, .. }
        | WorldEvent::CooldownChanged { player, .. }
        | WorldEvent::CooldownCompleted { player, .. }
        | WorldEvent::EffectStatsChanged { player, .. } => Some(player.0),
        WorldEvent::FuelChanged { entity, .. } | WorldEvent::FuelDropped { entity, .. } => {
            Some(entity.0)
        }
        WorldEvent::BulletFired { owner, .. } => Some(owner.0),
        WorldEvent::EffectAdded { holder, .. }
        | WorldEvent::EffectRefreshed { holder, .. }
        | WorldEvent::EffectRemoved { holder, .. } => Some(holder.0),
        WorldEvent::LootCollected(cube) | WorldEvent::LootSpawned(cube) => Some(cube.owner.0),
        WorldEvent::LootPickedUp { collector, .. } => Some(collector.0),
        _ => None,
    }
}

/// libretrv-world's event names, for logs (events can hold display names; only kinds are logged).
fn event_kind(event: &WorldEvent) -> &'static str {
    match event {
        WorldEvent::Joined { .. } => "joined",
        WorldEvent::PlayerSpawned(_) => "player spawned",
        WorldEvent::PlayerDespawned { .. } => "player despawned",
        WorldEvent::PlayerMoved { .. } => "player moved",
        WorldEvent::ClassChanged { .. } => "class changed",
        WorldEvent::BlocksChanged(_) => "blocks changed",
        WorldEvent::PlantsChanged(_) => "plants changed",
        WorldEvent::PlantsWatered(_) => "plants watered",
        WorldEvent::PlantsHarvested(_) => "plants harvested",
        WorldEvent::CornerstonePlaced { .. } => "cornerstone placed",
        WorldEvent::CornerstoneRemoved { .. } => "cornerstone removed",
        WorldEvent::ObjectPlaced(_) => "object placed",
        WorldEvent::ObjectRemoved { .. } => "object removed",
        WorldEvent::ColumnsDue { .. } => "columns due",
        WorldEvent::PlayerDied { .. } => "player died",
        WorldEvent::RespawnAllowed { .. } => "respawn allowed",
        WorldEvent::RespawnHeld { .. } => "respawn held",
        WorldEvent::PlayerRespawned { .. } => "player respawned",
        WorldEvent::PlayerTaken { .. } => "player taken",
        WorldEvent::InventoryChanged { .. } => "inventory changed",
        WorldEvent::LootCollected(_) => "loot collected",
        WorldEvent::LootSpawned(_) => "loot spawned",
        WorldEvent::LootPickedUp { .. } => "loot picked up",
        WorldEvent::LootGone { .. } => "loot gone",
        WorldEvent::LootNoticed { .. } => "loot noticed",
        WorldEvent::EquipmentChanged { .. } => "equipment changed",
        WorldEvent::StatsChanged { .. } => "stats changed",
        WorldEvent::PowerRankChanged { .. } => "power rank changed",
        _ => "other",
    }
}

impl WorldHost {
    /// Sets the worlds up: the hub (created on first start, its protected centre defined once,
    /// both audited as the server), then every other world of the store, loaded now so that one
    /// whose saved edits cannot be read is found at startup (reported with no spawn, not served;
    /// the hub must load).
    ///
    /// Movement reaches the players within `interest_radius` blocks, or everyone with `None`, as
    /// the official server replicates players at any distance (s1-gameplay-messages section 3.5).
    /// With `map`, the hub's terrain is the entry's columns' (the `mapdata` module's docs); with
    /// `starter_class`, classes are owned ([`RegistryOptions::starter_class`]). Every entity id
    /// comes from `ids`, libretrv-world's one counter ([`Registry::new`]).
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)] // the host's parts, each a separate input
    pub(crate) fn start(
        store: &mut Store,
        world_content: Arc<WorldContent>,
        entry: Arc<HubEntry>,
        classes: ClassNumbering,
        interest_radius: Option<f32>,
        map: Option<MapStream>,
        adventure: AdventureGrounds,
        starter_class: Option<ClassId>,
        ids: EntityIds,
    ) -> Result<(Self, Vec<HostedWorld>), WorldError> {
        let mut host = Self::empty(
            world_content,
            entry,
            classes,
            interest_radius,
            map,
            adventure,
            starter_class,
            ids,
        )?;
        let worlds = host.load_all(store, true)?;
        Ok((host, worlds))
    }

    /// [`WorldHost::start`] without a world loaded: a world thread's host before its world
    /// ([`WorldHost::serve_world`] and the other `serve_` methods), and the store thread's, which
    /// serves no world (`crate::store_actor`).
    #[allow(clippy::too_many_arguments)] // the host's parts, each a separate input
    pub(crate) fn empty(
        world_content: Arc<WorldContent>,
        entry: Arc<HubEntry>,
        classes: ClassNumbering,
        interest_radius: Option<f32>,
        map: Option<MapStream>,
        adventure: AdventureGrounds,
        starter_class: Option<ClassId>,
        ids: EntityIds,
    ) -> Result<Self, WorldError> {
        classes
            .check(&world_content.classes)
            .map_err(|error| WorldError::InvalidConfig(error.to_string()))?;
        let calendar = Arc::clone(&adventure.calendar);
        let invasion_service = entry.service_holding(protocol::INVASION_COMPONENT);
        let mut flat = FlatWorlds::new(&world_content.blocks)?;
        flat.hub.config.interest_radius = interest_radius;
        flat.adventure.config.interest_radius = interest_radius;
        let tiered = flat.clone();
        let factory: Box<dyn WorldFactory> = match &map {
            None => Box::new(flat),
            Some(map) => {
                let terrain = adventure.pooled(map.terrain.clone());
                let settings = map.settings;
                if settings.is_some() {
                    let (min, max) = columns::HUB_STREAM_BOUNDS;
                    flat.hub.config.bounds = Aabb::from_corners(min, max);
                }
                let plots: Vec<_> = entry.plots().iter().map(|plot| plot.spec).collect();
                let objects = map.objects.clone();
                let walkers = entry_walkers(&entry, &world_content);
                Box::new(move |spec: &WorldSpec<'_>| {
                    let mut setup = flat.setup(spec)?;
                    // Every hub is the entry's, with its plots and the plaza blueprint's objects:
                    // libretrv-world keeps the columns its players hold, streams them and sends
                    // them again after a switch.
                    if spec.kind == WorldKind::Hub {
                        setup.generator = Box::new(terrain.clone());
                        setup.config.stream = settings;
                        setup.config.plots.clone_from(&plots);
                        setup.config.entry_walkers.clone_from(&walkers);
                        setup.initial_objects.clone_from(&objects);
                    }
                    Ok(setup)
                })
            }
        };
        // An adventure world of a tier is generated; a run's world
        // is its rooms on their pads, and the Shadow Tower's lobby the tower's lobby with its
        // objects, each streamed as an adventure world, every block protected; a club's world is
        // its template's ground, streamed alike ([`club_setup`]).
        let content = Arc::clone(&world_content);
        let geode = adventure.geode.clone();
        let caves = geode::travel::Doors {
            on: adventure.geode_caves,
            archive: adventure.cave_kits.is_some(),
        };
        let adventure2 = adventure.adventure2.clone();
        let factory: Box<dyn WorldFactory> = Box::new(move |spec: &WorldSpec<'_>| {
            if let Some(geode) = adventure
                .geode
                .as_ref()
                .filter(|_| spec.kind == WorldKind::GeodeHub)
            {
                return Ok(geode_setup(geode, &tiered.hub.config, &adventure));
            }
            let tower = adventure.tower.as_ref();
            let lobby = tower.filter(|_| spec.kind == WorldKind::TowerLobby);
            if let Some(pads) = spec.pads.or(lobby.map(|tower| tower.lobby())) {
                let column = pads.spawn_column();
                let entry = columns::adventure_entry(column);
                let set = ColumnSet::pads(Arc::clone(pads), entry, adventure.template.clone())?;
                let mut config = tiered.adventure.config.clone();
                config.bounds = pads.bounds();
                config.stream = Some(adventure.stream);
                return Ok(InstanceSetup {
                    config,
                    generator: Box::new(adventure.pooled(ColumnTerrain::from_set(
                        set,
                        &content.blocks,
                        column,
                    )?)),
                    initial_protection: vec![InitialArea {
                        bounds: pads.bounds(),
                        label: format!("a {} world", spec.kind),
                    }],
                    initial_objects: lobby
                        .map(|tower| tower.lobby_objects().to_vec())
                        .unwrap_or_default(),
                    geode: None,
                });
            }
            if spec.kind == WorldKind::Delve {
                return delves::setup(spec, &content, &adventure, &tiered.adventure.config);
            }
            if spec.kind == WorldKind::GeodeCave {
                return geode::world::setup(spec, &content, &adventure, &tiered.adventure.config);
            }
            if let Some(version) = spec.club_template.filter(|_| spec.kind.is_club()) {
                return club_setup(
                    &content,
                    &adventure,
                    &tiered.adventure.config,
                    spec,
                    version,
                );
            }
            let generated = matches!(
                spec.kind,
                WorldKind::Adventure | WorldKind::SkyRealm | WorldKind::Tutorial
            );
            let Some(world) = spec.tier.filter(|_| generated) else {
                return factory.setup(spec);
            };
            let terrain = adventure.terrain(world, spec.placed, &content)?;
            // The Sky Realm's arrival places its stations, an adventure world's spawn shrines
            // their NPCs and stations.
            let ground = (terrain.set()).and_then(ColumnSet::adventure_ground);
            let mut config = tiered.adventure.config.clone();
            let (min, max) = match world.realm {
                Realm::Adventure | Realm::Tutorial | Realm::Adventure2(_) => {
                    columns::ADVENTURE_STREAM_BOUNDS
                }
                Realm::Sky => columns::SKY_STREAM_BOUNDS,
            };
            config.bounds = Aabb::from_corners(min, max);
            // The Good Karma NPCs stand beside the shrines' (libretrv_world::npcs).
            let initial_objects = ground
                .map(|ground| match ground.sky() {
                    Some(sky) => sky.objects().to_vec(),
                    None => {
                        let karma = npcs::good_karma(ground, &config.bounds, &content.data);
                        [ground.shrine_objects(), &karma].concat()
                    }
                })
                .unwrap_or_default();
            config.column_views = true;
            config.stream = Some(adventure.stream);
            Ok(InstanceSetup {
                config,
                generator: Box::new(terrain),
                initial_protection: tiered.adventure.initial_protection.clone(),
                initial_objects,
                geode: None,
            })
        });
        let options = RegistryOptions {
            server: Actor::server(),
            starter_class,
            ..RegistryOptions::default()
        };
        let mut registry = Registry::new(world_content, factory, options, ids);
        // A fresh account starts as the official new account does (libretrv_world::new_start).
        registry.set_new_start(entry.new_start().cloned());
        // The wall clock, by which the crafting histories reset (libretrv_world::crafting) and the
        // store's books change (`deals`), keeps to the system clock.
        registry.set_system_clock(Instant::now(), crate::tower::now_ms());
        // The class inventory's blocks go by the client's class numbers, trvd's wire numbers.
        registry.set_class_blocks(
            classes
                .iter()
                .filter_map(|(wire, class)| Some((class, usize::try_from(wire).ok()?)))
                .collect(),
        );
        // A 0x210's class check names a class by its wire number.
        let unnumbered: Vec<&str> = (registry.content().prefabs.iter())
            .filter(|prefab| {
                let class = prefab.owner_check.and_then(|check| check.class);
                class.is_some_and(|wire| classes.class(wire).is_none())
            })
            .map(|prefab| prefab.path.as_str())
            .collect();
        if !unnumbered.is_empty() {
            warn!(
                ?unnumbered,
                "0x210 class checks name a class the class numbering lacks: their holders are \
                 refused at their birth"
            );
        }
        let boards = boards::Boards::new(&registry.content().leaderboards, &BTreeSet::new());
        let boards = Arc::new(boards);
        let badge_recipes = badges::badge_recipes(registry.content());
        let titles = Arc::new(Self::read_titles(&entry));
        let host = Self {
            registry,
            classes,
            members: HashMap::new(),
            by_entity: HashMap::new(),
            hidden: HashSet::new(),
            clocks: HashMap::new(),
            player_health: f64::from(entry.players().stats().max_health()),
            hub_columns: map.is_some(),
            block_entities: map.map(|map| map.block_entities).unwrap_or_default(),
            geode,
            caves,
            adventure2,
            upgrades: upgrades::Upgrades::default(),
            timed_loot: timed_loot::TimedLootHost::default(),
            no_block_entities: BlockEntities::default(),
            tool: BlockTool {
                power: build::BLOCK_TOOL_POWER,
                damage: build::hit_damage(entry.players().stats().0[build::MINING_STAT]),
                damage_type: build::BLOCK_TOOL_TYPE,
            },
            entry,
            mobs: None,
            stamps: HashMap::new(),
            admins: HashSet::new(),
            transform_period: TRANSFORM_PERIOD,
            stream_pacing: StreamPacing::OFFICIAL,
            relaying: Relaying::default(),
            pass: None,
            tower: None,
            gateways: delves::gateway::Gateways::default(),
            trips: None,
            club_news: None,
            shouts: None,
            fixture_period_end: None,
            terraforms: terraform::Terraforms::default(),
            catalog: None,
            flash: false,
            store_clock: merchants::StoreClock::default(),
            entry_gates: visibility::EntryGates::default(),
            hub_stores: std::sync::OnceLock::new(),
            store_changes: None,
            think_phases: ThinkPhases::default(),
            tallies_due: None,
            progress_due: BTreeMap::new(),
            held_seats: BTreeMap::new(),
            tallies_told: None,
            badge_recipes,
            traffic: HashMap::new(),
            boards,
            boards_end: None,
            shed_on_rest: false,
            snap_back: false,
            email_opt_in: false,
            switches: BTreeSet::new(),
            quests_due: BTreeMap::new(),
            rankings: HashMap::new(),
            prunes_boards: false,
            contests: None,
            contests_at: None,
            contest_rankings: HashMap::new(),
            schedule: Arc::new(Schedule::empty()),
            challenge_override: Arc::default(),
            challenge_runs: HashMap::new(),
            live_events: None,
            calendar,
            today: content::Today::default(),
            calendar_since: None,
            invasion_service,
            invasions_decided: HashSet::new(),
            chaos_forge_event: false,
            minigames: None,
            games: HashMap::new(),
            minigame_portal: None,
            matches: HashMap::new(),
            tethers: HashMap::new(),
            private_queues: HashMap::new(),
            delve_sign: None,
            pvp_open: Arc::default(),
            pvp_portal: None,
            events_shown: adventures::EventsShown::default(),
            givers_told: adventures::GiversTold::default(),
            caves_read: adventures::CavesRead::default(),
            telemetry: Arc::clone(crate::telemetry::Telemetry::off()),
            tally: None,
            clubs: None,
            club_posts: None,
            club_hq: club_hq::ClubHq::default(),
            last_think: Default::default(),
            columns_at_copy: 0,
            titles,
            quests_done: HashMap::new(),
        };
        Ok(host)
    }

    /// The worlds [`WorldHost::start`] loads: the hub, then every other world of the store but the
    /// clubs' (served on demand) and the runs' (deleted); with
    /// `warm`, the entries' columns of the adventure worlds encoded ([`WorldHost::warm_adventure`]),
    /// which a world thread does when it loads its own ([`WorldHost::serve_world`]).
    pub(crate) fn load_all(
        &mut self,
        store: &mut Store,
        warm: bool,
    ) -> Result<Vec<HostedWorld>, WorldError> {
        let registry = &mut self.registry;
        let hub = registry.ensure_hub(store)?;
        let mut worlds = Vec::new();
        let mut tier_worlds = Vec::new();
        for world in store.worlds().list()? {
            // A run or a coin game does not outlive trvd: what is left of one goes.
            if matches!(world.kind, WorldKind::Run | WorldKind::Minigame) {
                if let Err(error) = store.worlds().delete(Actor::server(), world.id) {
                    warn!(world = %world.id, %error, "a run's world left from before stays");
                }
                continue;
            }
            // A club's world is served on demand, on its first entry, so that
            // every club ever made does not cost a thread and a port at boot; the geode hub on
            // its first visit, when trvd serves it (`crate::travel`).
            if world.kind.is_club() || world.kind == WorldKind::GeodeHub {
                continue;
            }
            if libretrv_world::worlds::TierWorld::of_row(&world).is_some()
                || matches!(
                    world.kind,
                    WorldKind::TowerLobby | WorldKind::SkyRealm | WorldKind::Tutorial
                )
            {
                tier_worlds.push(world.id);
            }
            let spawn = match registry.load(store, world.id) {
                Ok(()) => registry
                    .instance(world.id)
                    .map(|instance| block_of(instance.spawn())),
                Err(error) if world.id == hub => return Err(error),
                Err(error) if world.kind == WorldKind::TowerLobby => {
                    error!(
                        world = %world.id,
                        %error,
                        "the Shadow Tower's lobby cannot be loaded and is not served: it stands \
                         on world.dungeons' lobby kit, so restart trvd once that reads (a \
                         `trvctl world reset` of it places its objects anew)"
                    );
                    None
                }
                Err(error) => {
                    error!(
                        world = %world.id,
                        name = %world.name,
                        %error,
                        "the world cannot be loaded and is not served; `trvctl world reset` it \
                         and restart trvd"
                    );
                    None
                }
            };
            let dungeon_map = dungeon_map_of(registry, world.id);
            worlds.push(HostedWorld {
                terraformed: terraform::terraformed_of(registry, world.id),
                world,
                spawn,
                dungeon_map,
                level: None,
                services: Vec::new(),
                map: None,
                pinnacle: None,
            });
        }
        for world in tier_worlds.into_iter().filter(|_| warm) {
            self.warm_adventure(world);
        }
        Ok(worlds)
    }

    /// The world map's dungeons of the loaded adventure world `world` as its entry lists them
    /// (`worldmapdungeon`, [`crate::world::content::dungeon_map_body`]): those its ground places,
    /// an admin's among them. `None` for any other world.
    pub(crate) fn entry_dungeon_map(&self, world: WorldId) -> Option<Vec<u8>> {
        dungeon_map_of(&self.registry, world)
    }

    /// Encodes the entry's columns of the adventure world `world` once, when it is loaded, so that
    /// its entry's map data is made at once ([`WorldHost::entry_map_data`], within the map-data
    /// connection's wait): a column of generated ground takes about a millisecond in a release
    /// build (docs/worldgen.md section 8), made on the ground pool's threads and this one
    /// together; the terrain's memo keeps what it encodes. Nothing for a world without map
    /// columns.
    pub(crate) fn warm_adventure(&self, world: WorldId) {
        let Some(terrain) = self
            .registry
            .instance(world)
            .and_then(libretrv_world::Instance::column_terrain)
        else {
            return;
        };
        let origins = terrain.set().map(|set| set.entry_origins().to_vec());
        let origins = origins.unwrap_or_default();
        // A delve's region 0 is dressed when first made (D1b, about 55 ms in a release build):
        // the pool makes its entry columns while its players are told and moved, not this thread.
        if terrain
            .set()
            .is_some_and(|set| set.beyond().delve().is_some())
        {
            terrain.warm(&origins);
            return;
        }
        terrain.make_now(&origins);
        let mut encoded = 0usize;
        for origin in origins {
            match terrain.encode_column(origin, false, &[]) {
                Ok(_) => encoded += 1,
                Err(error) => warn!(world = %world, %error, "an entry column does not encode"),
            }
        }
        debug!(world = %world, encoded, "the adventure world's entry columns encoded");
    }

    /// The block-entity updates the columns of `world` carry: the hub's captured ones in the hub
    /// with map columns, the geode hub's in it, none elsewhere.
    pub(crate) fn block_entities_of(&self, world: WorldId) -> &BlockEntities {
        if self.column_hub(world) {
            return &self.block_entities;
        }
        match self.geode.as_ref().filter(|_| self.is_geode(world)) {
            Some(geode) => &geode.map.block_entities,
            None => &self.no_block_entities,
        }
    }

    /// Whether `world` is the geode hub.
    fn is_geode(&self, world: WorldId) -> bool {
        (self.registry.instance(world))
            .is_some_and(|instance| instance.kind() == WorldKind::GeodeHub)
    }

    /// Whether trvd serves the geode hub (`world.geode_hub`).
    pub(crate) fn serves_geode(&self) -> bool {
        self.geode.is_some()
    }

    /// The spawn of the captured entity `id` that `session`'s player's world shows: the geode
    /// hub's entry's in the geode hub, the hub entry's in every other world whose entry holds
    /// it, all but a tier's and the Sky Realm's ground; `None` for any other id.
    fn entry_spawn(
        &self,
        session: SessionId,
        id: u64,
    ) -> Option<&protocol::messages::WorldSpawnEntity> {
        (self.shown_entry(session)?.spawn_burst()).find(|spawn| spawn.entity_id == Some(id))
    }

    /// The entry whose spawns `session`'s player's world shows ([`WorldHost::entry_spawn`]).
    fn shown_entry(&self, session: SessionId) -> Option<&HubEntry> {
        let instance = self.registry.instance(self.registry.world_of(session)?)?;
        if instance.adventure_ground().is_some() {
            return None;
        }
        Some(match &self.geode {
            Some(geode) if instance.kind() == WorldKind::GeodeHub => &geode.entry,
            _ => &self.entry,
        })
    }

    /// Gives players `max` health from their entry on, the maximum the hub entry's players have
    /// (module docs): each player's seed names it, and libretrv-world keeps the player's health from
    /// then on ([`Registry::player_health`]). Until then they have trvd's base stats' maximum
    /// ([`BaseStats::of`]). A value that is not finite and positive leaves the maximum as it
    /// is.
    pub(crate) fn set_player_health(&mut self, max: f64) {
        if max.is_finite() && max > 0.0 {
            self.player_health = max;
        }
    }

    /// Whether a hit that takes a player to 0 kills it or knocks it out (`world.player_death`;
    /// [`libretrv_world::Registry::set_player_death`]).
    pub(crate) fn set_player_death(&mut self, on: bool) {
        self.registry.set_player_death(on);
    }

    /// The accounts that may take any placed object away (`admin.chat_accounts`).
    pub(crate) fn set_admins(&mut self, admins: impl IntoIterator<Item = AccountId>) {
        self.admins = admins.into_iter().collect();
    }

    /// The registry, for reads.
    pub(crate) fn registry(&self) -> &Registry {
        &self.registry
    }

    /// The look of gear and its styles, for the gear grants.
    pub(crate) fn looks(&self) -> &crate::world::content::GearLooks {
        self.entry.players().looks()
    }

    /// The class numbering in force.
    pub(crate) fn classes(&self) -> &ClassNumbering {
        &self.classes
    }

    /// The session of `account`'s player, when it is in a world.
    pub(crate) fn session_of_account(&self, account: AccountId) -> Option<SessionId> {
        self.members
            .iter()
            .find(|(_, member)| member.account == account)
            .map(|(session, _)| *session)
    }

    /// Players in `world` (0 when it is not loaded).
    pub(crate) fn player_count(&self, world: WorldId) -> usize {
        self.registry
            .instance(world)
            .map_or(0, libretrv_world::Instance::player_count)
    }

    // players

    /// Puts a player into its world. Returns the messages for the newcomer (the players already
    /// there, with their classes, its worn items' effects ([`WorldHost::worn`]), its boosts
    /// with their time left (`lootbox::BOOSTS_KEY`) and the bait it held in its last world of
    /// this login (`lootbox::BAIT_KEY`), then the placed
    /// objects in the columns it holds and the world's spawned mobs), which its connection sends
    /// after `WORLD_LOCAL_PLAYER_LOADED`; the others are told through their outboxes.
    ///
    /// A previous session of the same account still in a world is taken out first: trvd's
    /// session registry keeps one session per account, so that one was replaced and its
    /// connection is closing.
    ///
    /// The players present are built here, on the world's thread; [`WorldHost::join_deferred`]
    /// leaves them to the caller. A cave explorer's follower comes first
    /// ([`WorldHost::join_deferred`]'s entry frame).
    pub(crate) fn join(
        &mut self,
        store: &mut Store,
        join: Join,
    ) -> Result<Vec<RawMessage>, WorldError> {
        let (before, direct) = self.join_deferred(store, join)?;
        let direct = direct.into_iter().filter_map(Direct::build);
        Ok(before.into_iter().chain(direct).collect())
    }

    /// [`WorldHost::join`], the players present left unbuilt ([`Direct::Arrival`]): building
    /// their entities took the world's thread about 3 ms a player (a benchmark: a join
    /// held a world of 64 for about 0.4 s), so the game connection builds them off it, before it
    /// sends anything of its outbox. First, apart, the frame its connection sends before the
    /// entry frame: a cave explorer's follower's spawn and first update
    /// (`libretrv_world::geode::companion::split_entry_spawn`; OBSERVED companions-eggs §3), none
    /// in any other world.
    pub(crate) fn join_deferred(
        &mut self,
        store: &mut Store,
        join: Join,
    ) -> Result<(Vec<RawMessage>, Vec<Direct>), WorldError> {
        if let Some(stale) = self.session_of_account(join.account) {
            info!(
                account = %join.account,
                "the account's replaced session was still in a world; it leaves first"
            );
            self.leave(store, stale);
        }
        // What the calendar has on: the cleanup at the registry's join, the bonuses at the seed.
        self.follow_calendar(Instant::now());
        // A fresh account goes on the new-account start first, so that everything the join
        // reads sees its marker (libretrv_world::new_start).
        self.registry.on_new_start(store, join.account)?;
        // A player with a map-data connection holds map columns, the entry's from its entry on
        // (libretrv-world's column view of it, the `mapdata` module's docs); a puppet holds every
        // column.
        let collected = self.stored_collected(store, join.account);
        let emblems = self.stored_emblems(store, join.account);
        let owning = PlayerProfile::new(String::new(), 0, [0.0; 3])
            .with_selected(self.stored_selections(store, join.account))
            .with_emblems(emblems.clone())
            .with_collected(collected.clone());
        let seed = PlayerSeed::new(join.account)
            .with_entity(join.entity)
            .with_base_stats(self.entry.players().stats().0)
            .with_max_health(self.player_health)
            .with_bonuses(collections::collection_bonuses(
                &self.entry,
                self.registry.content(),
                &owning,
            ))
            .with_chosen(collections::chosen_bonuses(
                &self.entry,
                self.registry.content(),
                &owning,
            ))
            .with_starter_items(self.entry.starter_items())
            .with_columns(join.map.is_some())
            // A client shows a loading screen first; no mob fights it until it has loaded
            // (`WorldHost::client_loaded`). A puppet loads nothing.
            .with_loading(join.map.is_some())
            .with_progress(self.stored_progress(store, join.account))
            .with_subclasses(self.stored_subclasses(store, join.account));
        let mastery = self.stored_mastery(store, join.account);
        self.pay_mastery(store, join.account, Track::Trv, mastery.level);
        let geode_mastery = self.stored_track(store, join.account, Track::Geode);
        self.pay_mastery(store, join.account, Track::Geode, geode_mastery.level);
        let battle_mastery = self.stored_track(store, join.account, Track::Pvp);
        self.pay_mastery(store, join.account, Track::Pvp, battle_mastery.level);
        // Not yet in the world, its Boosts not yet held: nothing is doubled, nothing ends.
        let (_, doubled, hidden) = self.pay_hidden(store, join.account);
        self.end_doubled(join.session, doubled);
        let patron = self.patron_at_join(store, join.account);
        let bonus_day = self.bonus_day();
        let login = join.started.map(lootbox::login_ms);
        let at = (join.account, join.world);
        let (rested, rested_stats) = self.rested_at_join(store, at, login, Instant::now());
        let club_buffs = self.club_buffs_for(join.account, join.world);
        let club_worn = self.club_worn_for(join.account, join.world);
        let privilege: i64 = self.stored_extra(store, join.account, progress::PRIVILEGE_KEY);
        self.join_expansions(store, join.account);
        let chaos_factor = self.stored_extra(store, join.account, chaos_factor::CHAOS_FACTOR_KEY);
        let seed = seed
            .with_mastery(mastery.level)
            .with_geode_mastery(geode_mastery.level)
            .with_pvp_mastery(battle_mastery.level)
            .with_privilege(privilege)
            .with_patron(self.patron_stats(patron.is_some()))
            .with_daily_bonus(self.daily_bonus_stats(bonus_day, patron.is_some()))
            .with_rested(rested_stats)
            .with_club_fixtures(club_buffs.clone())
            .with_crafting(self.stored_crafting(store, join.account));
        let selected = self.stored_selections(store, join.account);
        let favorites = self.stored_extra(store, join.account, collections::FAVORITES_KEY);
        let styles: Styles = self.stored_extra(store, join.account, STYLES_KEY);
        let ally_looks = self.stored_extra(store, join.account, collections::ALLY_LOOKS_KEY);
        let recent = self.stored_extra(store, join.account, collections::RECENT_KEY);
        let heads = self.stored_extra(store, join.account, barbershop::HEADS_KEY);
        let costumes = self.stored_extra(store, join.account, COSTUMES_KEY);
        let secondary = self.stored_extra(store, join.account, SECONDARY_SKINS_KEY);
        let loot_rarity = self.stored_extra(store, join.account, LOOT_RARITY_KEY);
        let class_sort = self.stored_extra(store, join.account, progress::CLASS_SORT_KEY);
        let flags = self.stored_extra(store, join.account, prefs::CLIENT_FLAGS_KEY);
        let recipes = self.stored_recipes(store, join.account);
        let karma = self.read_extra(store, join.account, lootbox::KARMA_KEY);
        if karma.is_none() {
            warn!("a player's lockbox karma did not read; its opens keep none");
        }
        let star_bar = self.star_bar_at_join(store, join.account);
        let tomes = self.tomes_at_join(store, join.account);
        let new_player = self.new_player_at_join(store, join.account, join.world);
        let mut boosts: BTreeMap<String, u64> =
            self.stored_extra(store, join.account, lootbox::BOOSTS_KEY);
        // The boosts whose time runs offline too, with what is left of it.
        let offline: BTreeMap<String, i64> =
            self.stored_extra(store, join.account, lootbox::OFFLINE_BOOSTS_KEY);
        let wall = self.registry.wall_ms(Instant::now());
        boosts.extend(offline.into_iter().filter_map(|(path, end)| {
            let left = u64::try_from(end.saturating_sub(wall)).ok()?;
            (left > 0).then_some((path, left))
        }));
        let progression = self.stored_progression(store, join.account);
        let npc_purchases = self.stored_extra(store, join.account, merchants::NPC_PURCHASES_KEY);
        let titles = self.titles_at_join(store, join.account);
        self.tell_titles(join.account, &titles);
        let events = self.registry.join(store, join.world, join.session, seed)?;
        let (follower, events) =
            libretrv_world::geode::companion::split_entry_spawn(events, join.session);
        let claims = self.listed_claims(store, join.account, join.started);
        let now = Instant::now();
        let at = (now, self.registry.wall_ms(now));
        let tally = tally::Tally::stored(store, join.account, at, &self.boards);
        let swaps = self.swap_ins(join.session);
        let picks = self.picks_now(join.session, BTreeMap::new());
        self.log_stats(join.session);
        if let Some(clock) = join.clock {
            self.clocks.entry(join.world).or_insert(clock);
        }
        let challenger = self.challenger_at_join(store, join.account, join.world, mastery.level);
        let welcome_due = self.welcome_seen(store, join.account);
        let now = Instant::now();
        self.by_entity.insert(join.entity, join.session);
        if join.seat == (Seat::Puppet { visible: false }) {
            self.hidden.insert(join.entity.0);
        }
        self.members.insert(
            join.session,
            Member {
                account: join.account,
                entity: join.entity,
                world: Lane::with(join.outbox, self.relaying.lanes),
                dropped: 0,
                relayed: 0,
                streamed: 0,
                held_back: 0,
                seat: join.seat,
                login,
                told_yaw: None,
                told_velocity: None,
                transform_at: None,
                carried: None,
                map: join.map.map(Lane::new),
                joined: Instant::now(),
                streamed_at: None,
                burst: None,
                trip: None,
                embedded: join.embedded,
                level_up_ids: None,
                swaps,
                picks,
                slot_swaps: Vec::new(),
                form: None,
                shape: None,
                leaving: false,
                fuel_picks: BTreeMap::new(),
                picked: None,
                shown_name: join.shown_name,
                swing: None,
                selected,
                favorites,
                emblems,
                styles,
                ally_looks,
                recent,
                companions: Vec::new(),
                heads: (heads, None),
                weapon_hidden: 0,
                asking: None,
                riding: None,
                mount: protocol::MountState::ON_FOOT,
                ride_pin: Vec::new(),
                launchers: Vec::new(),
                converters: Vec::new(),
                tenders: Vec::new(),
                ally_tenders: Vec::new(),
                hold: None,
                boat: EffectMappings::default(),
                costumes,
                secondary,
                look: None,
                mastery,
                geode_mastery,
                battle_mastery,
                loot_rarity,
                class_sort,
                collected,
                recipes,
                karma,
                open_chest: None,
                privilege,
                patron,
                chaos_factor,
                star_bar,
                bonus_day,
                rested,
                tomes,
                challenger,
                quests: None,
                welcome_due,
                walk: None,
                new_player,
                hidden,
                claims,
                claimed: None,
                claimed_all: None,
                redeemed: None,
                tally,
                asks: boards::Asks::default(),
                inbox: Inbox::default(),
                told: encode::Told::default(),
                progression,
                merchant: None,
                gated: BTreeMap::new(),
                npc_purchases,
                market: market::MarketView::default(),
                club_buffs,
                club_worn,
                titles,
                flags,
                moves: motion::MoveCheck::default(),
            },
        );
        // Its quest record, read and repaired at its standing now, which the entry shows.
        self.quests_at_join(store, join.session);
        self.keep_look(join.session);
        self.count_login_day(store, join.session, now);
        // The day's 24-hour adventure and its crystal, which the entry shows (`adventures`).
        let wall = self.registry.wall_ms(now);
        self.login_crystal(store, join.session, wall, false);
        let progress = self
            .registry
            .player_progress(join.session)
            .unwrap_or_default();
        let progress = (progress.into_iter())
            .filter_map(|(class, p)| Some((self.classes.wire(class)?, p)))
            .collect();
        self.count_paragon(join.session, &progress, true);
        let opted = self.email_opt_in;
        let email = libretrv_world::adventures::Event::EmailOptIn { opted };
        self.adventure_event(join.session, &email);
        // The boards of stored values start from them.
        self.score(join.session, boards::Source::Mastery, mastery.total as f64);
        let geode = geode_mastery.total as f64;
        self.score(join.session, boards::Source::GeodeMastery, geode);
        self.follow_class(join.session);
        // A delve's seat of its DelvePlayerData, before the next flush tells it (`delves::run`),
        // and its rides barred (`delves::rules`).
        self.delve_seat_record(store, join.session, join.world);
        self.delve_rules_joined(store, join.session, join.world);
        // The spawn, built after the join, shows them; the badges and contests are checked at the
        // next think, after the entry (`badges`, `contests`).
        let contests = self.contests.is_some();
        if let Some(tally) = self
            .members
            .get_mut(&join.session)
            .and_then(|m| m.tally.as_mut())
        {
            tally.told();
            (tally.due, tally.contests) = (true, contests);
        }
        // The entry's map data went out in the variant then in force: when a protection switch
        // came since (while the player was entering), libretrv-world queued its columns to go again.
        self.send_resent(join.session);
        // Its flask's charges, before the others are shown it (`flask`).
        self.seed_flask(store, join.session);
        let before = self.route(follower, Some(join.session));
        let before = before.into_iter().filter_map(Direct::build).collect();
        let mut direct = self.route(events, Some(join.session));
        self.hold_grants(join.session);
        let (worn, bar) = (self.worn(join.session), self.bar(join.session));
        let effects = self.registry.entry_wear(join.session, worn, bar, now);
        direct.extend(self.route(effects, Some(join.session)));
        let boosted = self.registry.resume_boosts(join.session, &boosts, now);
        direct.extend(self.route(boosted, Some(join.session)));
        direct.extend(self.show_rested_at_join(join.session, now));
        // The season's and the events' effects (`calendar`).
        direct.extend(self.calendar_effects(join.session, now));
        // Its zone's player effects (`libretrv_world::zone_effects`).
        let zoned = self.registry.put_on_zone(join.session, now);
        direct.extend(self.route(zoned, Some(join.session)));
        let counts = self.doublers_at_join(store, join.session, join.account);
        direct.extend(counts.into_iter().map(Direct::Message));
        // Its own Marketplace slots, which the own entity holds at the client's defaults.
        let listings = self.market_at_join(store, join.session, now);
        direct.extend(listings.into_iter().map(Direct::Message));
        // Its world history, this world added, and its liked worlds, on the own 0x114 (`likes`).
        let log = self.world_log_at_join(store, join.session, join.world);
        direct.extend(log.into_iter().map(Direct::Message));
        let baited = self.resume_bait(store, join.session, now);
        direct.extend(self.route(baited, Some(join.session)));
        let velocities = self.velocities_for(join.session, join.world);
        direct.extend(velocities.into_iter().map(Direct::Message));
        // The placed objects in the columns it holds, after the players present.
        match self.registry.show_objects(join.session) {
            Ok(shown) => direct.extend(self.route(shown, Some(join.session))),
            Err(error) => debug!(session = %join.session, %error, "no objects shown at the join"),
        }
        // The hub's trading posts in use, after the entry that spawned them (`trade`).
        let posts = self.posts_at_join(join.session);
        direct.extend(posts.into_iter().map(Direct::Message));
        // The tether groups' members as they are, after the players present (`tether`).
        let tethered = self.tethers_at_join(join.session);
        direct.extend(tethered.into_iter().map(Direct::Message));
        // The entry's map data holds none of the world's edits: they follow it.
        if self
            .members
            .get(&join.session)
            .is_some_and(|member| member.map.is_some())
        {
            self.send_stored_edits(join.session, join.world);
        }
        // The world's live mobs, as libretrv-world shows them to a player who comes after their
        // births: each birth, its activation, and where it is, its state and its health now.
        match self.registry.show_mobs(join.session, now) {
            Ok(shown) => direct.extend(self.route(shown, Some(join.session))),
            Err(error) => debug!(session = %join.session, %error, "no mobs shown at the join"),
        }
        // The others' allies as they are, then its own, which every player present is shown.
        match self.registry.show_allies(join.session, now) {
            Ok(shown) => direct.extend(self.route(shown, Some(join.session))),
            Err(error) => debug!(session = %join.session, %error, "no allies shown at the join"),
        }
        let own = self.ally_events(store, join.session);
        direct.extend(self.route(own, Some(join.session)));
        // A puppet loads no world (`client_loaded`): it is in a match here at once (`pvp`).
        if self.is_puppet(join.session) {
            self.pvp_joined(join.session);
        }
        Ok((before, direct))
    }

    /// The player of `session` as its own entity shows it, once [`WorldHost::join`] took it in:
    /// the name libretrv-world gave it (the account's display name, from the accounts table), its
    /// class (stored in `profile_meta`, or the starter) and position, the classes its account
    /// owns, as wire numbers, and what it owns of the store (their products and its buy-once
    /// keys), its classes' progress, the collectables it chose, the recipes it unlocked, what it
    /// holds (`Registry::inventory`), its swaps ([`WorldHost::swap_ins`]), its cornerstones
    /// ([`WorldHost::held_cornerstones`]) and its fuel pools, without what it does not own and with
    /// what it rides held (`collections`). `None` when it is in no world or its class has no wire number.
    pub(crate) fn player_profile(
        &self,
        store: &mut Store,
        session: SessionId,
    ) -> Option<PlayerProfile> {
        let profile = self.held_profile(store, session)?;
        let pin = (self.members.get(&session)).map_or(&[][..], |member| &member.ride_pin);
        Some(self.entry.players().owned_view(profile, pin))
    }

    /// [`WorldHost::player_profile`] as the store and the registry hold it, before what it does
    /// not own is masked ([`crate::world::content::PlayerBuilder::owned_view`]).
    fn held_profile(&self, store: &mut Store, session: SessionId) -> Option<PlayerProfile> {
        let world = self.registry.world_of(session)?;
        let view = self.registry.instance(world)?.player(session)?;
        let active = self.classes.wire(view.class)?;
        let catalog = &self.registry.content().classes;
        let keys = store
            .profile()
            .owned_classes(view.account)
            .unwrap_or_else(|error| {
                warn!(
                    account = %view.account,
                    %error,
                    "the owned classes could not be read; the own entity shows the active one only"
                );
                Vec::new()
            });
        let owned: Vec<i64> = keys
            .iter()
            .filter_map(|key| catalog.by_key(key))
            .filter_map(|class| self.classes.wire(class.id))
            .collect();
        let mut entitlements = store
            .wallets()
            .entitlements(view.account)
            .unwrap_or_else(|error| {
                warn!(account = %view.account, %error, "the store's entitlements could not be read");
                BTreeSet::new()
            });
        entitlements.extend(keys.iter().filter_map(|key| content::class_product(key)));
        let at = view.position;
        let member = self.members.get(&session);
        // Owning no class where classes are owned, it waits to pick its starter in the tutorial
        // (`libretrv_world::Registry::join`).
        let pending = keys.is_empty() && self.registry.classes_owned();
        let shown = PlayerProfile::new(view.name.unwrap_or_default(), active, [at.x, at.y, at.z]);
        let shown = if pending {
            shown.awaiting_starter()
        } else {
            shown
        };
        Some(
            shown
                .with_owned(owned)
                .on_trial(self.registry.on_trial(session))
                .with_class_sort(member.map_or(0, |member| member.class_sort))
                .with_flags(member.map(|member| member.flags).unwrap_or_default())
                .with_entitlements(entitlements)
                .with_progress(self.wire_progress(session))
                .with_subclasses(self.wire_subclasses(session))
                .with_selected(
                    member
                        .map(|member| member.selected.clone())
                        .unwrap_or_default(),
                )
                .with_favorites(
                    member
                        .map(|member| member.favorites.clone())
                        .unwrap_or_default(),
                )
                .with_emblems(
                    member
                        .map(|member| member.emblems.clone())
                        .unwrap_or_default(),
                )
                .with_collected(
                    member
                        .map(|member| member.collected.clone())
                        .unwrap_or_default(),
                )
                .with_recipes(
                    member
                        .map(|member| member.recipes.clone())
                        .unwrap_or_default(),
                )
                .with_inventory(
                    self.registry
                        .inventory(session)
                        .cloned()
                        .unwrap_or_default(),
                )
                .with_stats(self.registry.stats(session).cloned())
                .with_explorer(self.explorer_parts(session))
                .with_crafting(self.registry.crafting(session).cloned().unwrap_or_default())
                .with_unbound(
                    self.registry
                        .unbound_gear(session)
                        .cloned()
                        .unwrap_or_default(),
                )
                .with_styles(
                    member
                        .map(|member| member.styles.clone())
                        .unwrap_or_default(),
                )
                .with_ally_looks(
                    member
                        .map(|member| member.ally_looks.clone())
                        .unwrap_or_default(),
                )
                .with_recent(
                    member
                        .map(|member| member.recent.clone())
                        .unwrap_or_default(),
                )
                .with_heads(
                    member
                        .map(|member| member.heads.0.clone())
                        .unwrap_or_default(),
                )
                .with_weapon_hidden(member.map_or(0, |member| member.weapon_hidden))
                .with_costumes(
                    member
                        .map(|member| member.costumes.clone())
                        .unwrap_or_default(),
                    member
                        .map(|member| member.secondary.clone())
                        .unwrap_or_default(),
                )
                .with_mastery(member.and_then(|member| self.shown_mastery(member.mastery)))
                .with_geode_mastery(
                    member.and_then(|member| self.shown_track(Track::Geode, member.geode_mastery)),
                )
                .with_pvp_mastery(
                    member.and_then(|member| self.shown_track(Track::Pvp, member.battle_mastery)),
                )
                .with_loot_all_rarity(member.map_or(0, |member| member.loot_rarity))
                .with_privilege(member.map_or(0, |member| member.privilege))
                .with_patron(self.patron_level(session))
                .with_chaos_factor(self.chaos_factor_shown(session))
                .with_titles_shown(self.shown_titles(session))
                .with_flash(self.flash)
                .with_swaps(self.swap_ins(session))
                .with_tiers(self.engine_class(session))
                .with_picks(self.shown_picks(session))
                .with_cornerstones(self.held_cornerstones(store, view.account))
                .with_launchers(self.bar_launchers(session))
                .with_boat(member.map(|member| member.boat.clone()).unwrap_or_default())
                .with_form(self.registry.polymorph(session))
                .with_form_throw(self.form_throw(session))
                .with_club_badge(self.club_badge(view.account))
                .with_fuel(self.fuel_shown(session)),
        )
    }

    /// [`WorldHost::player_profile`] with its Shadow Tower floors ([`WorldHost::tower_shown`]),
    /// its Loot Collector records, its lockbox karma, its wallet, its claims and its Star Bar,
    /// which only its own entity's spawn carries.
    pub(crate) fn own_profile(
        &mut self,
        store: &mut Store,
        session: SessionId,
    ) -> Option<PlayerProfile> {
        let member = self.members.get(&session)?;
        let (account, karma) = (member.account, member.karma.clone().unwrap_or_default());
        let claims = member.claims.iter();
        let claims = claims
            .map(|claim| (claim.key, claim.element.clone()))
            .collect();
        let records = self
            .registry
            .deconstruct_log(account, deconstruct::unix_ms());
        let profile = self.player_profile(store, session)?;
        let profile = profile.with_tower(self.tower_shown(store, account));
        let profile = profile.with_delve_records(self.delve_records_shown(store, account));
        let profile = profile.with_karma(karma);
        let wallet = store.wallets().get(account).unwrap_or_else(|error| {
            warn!(%error, "a player's wallet did not read; its entry shows none");
            Wallet::default()
        });
        let profile = profile.with_wallet(wallet).with_claims(claims);
        let profile = profile.with_referrals(self.referrals_shown(store, account));
        let profile = profile.with_star_bar(self.star_bar_shown(session));
        let tomes = self
            .members
            .get(&session)
            .and_then(|member| member.tomes.clone());
        let profile = profile.with_tomes(tomes);
        let profile = profile.with_challenges(self.challenges_shown(session));
        let profile = profile.with_objectives(self.objectives_shown(session));
        let days = self
            .members
            .get(&session)
            .and_then(|member| member.new_player);
        let schedule = self.registry.content().new_player.as_ref();
        let profile = profile.with_login_rewards(days.zip(schedule.map(|schedule| schedule.id)));
        let tally = self
            .members
            .get_mut(&session)
            .and_then(|m| m.tally.as_mut());
        let (metrics, souls) = tally.map_or_else(Default::default, |tally| {
            tally.told();
            (Some(tally.values().to_vec()), tally.souls())
        });
        let profile = profile.with_metrics(metrics, souls);
        let favorites = self.stored_extra::<Option<_>>(store, account, boards::FAVORITES_KEY);
        let profile = profile.with_board_favorites(favorites);
        let profile = profile.with_progression(self.progression_shown(session));
        let purchases = self.members.get(&session).map(|m| m.npc_purchases.clone());
        let profile = profile.with_npc_purchases(purchases.unwrap_or_default());
        let expansions = self.registry.expansions_of(account).cloned();
        let profile = profile.with_item_expansions(expansions.unwrap_or_default());
        Some(profile.with_deconstructed(records))
    }

    /// `session`'s player began an interaction `counter` with the world entity `subject`
    /// (`BeginOrQueueInteraction` with an empty path, `crate::world::actions`), or the use of its
    /// key `subject`: a key a vault within reach takes stands ([`Registry::use_key`]), a personal
    /// or community chest's stands, its window the client's, as does a crafting
    /// station's ([`WorldHost::station_at`]), a refiller's fills its flask and health
    /// ([`Registry::refill`]), a progression bench's stands, its window the client's
    /// (`progression`), as does the store of a merchant data/merchants.yaml names (`merchants`), a
    /// plot's is a claim (the `plots` module), a ready
    /// garden plant's upkeep entity's in its own lot its harvest (`garden`), a Homeworld Heart's a
    /// like or unlike of its club's world (`likes`), a placed portal's
    /// leading to a world trvd serves a world change there (`crate::travel`), an Origin Portal
    /// Potion's portal the teleport to its world's starting point, and anything else
    /// trvd does not serve is cancelled, for the player and those shown it
    /// (`CancelInteractionRPC (counter)`).
    pub(crate) fn world_interaction(
        &mut self,
        store: &mut Store,
        session: SessionId,
        subject: i64,
        counter: i64,
    ) {
        let Some(entity) = self.members.get(&session).map(|member| member.entity) else {
            return;
        };
        // The objectives that name the entity's prefab move first, whatever answers the begin
        // (`golden_thread`).
        let prefab = self.subject_prefab(session, subject);
        if let Some(prefab) = &prefab {
            // A stand-in's talk is its step's own NPC's too (data/golden_thread.yaml `stand_ins`).
            let thread = libretrv_world::golden_thread::ThreadData::builtin();
            let member = self.members.get(&session);
            let holds =
                |step: &str| member.is_some_and(|member| golden_thread::holds(member, step));
            let of = thread.stand_in(prefab, holds).map(|row| row.of.clone());
            let event = libretrv_world::adventures::Event::Interacted { prefab };
            self.adventure_event(session, &event);
            if let Some(prefab) = &of {
                let event = libretrv_world::adventures::Event::Interacted { prefab };
                self.adventure_event(session, &event);
            }
        }
        // A delve device's begin is the delve's (`delves`).
        if self.delve_interaction(session, subject, counter) {
            return;
        }
        let named = u64::try_from(subject).ok().map(EntityId);
        let now = Instant::now();
        // A Delve Gateway's group, or its owner's Ready and Rush (`delves::gateway`).
        if named.is_some_and(|gateway| self.gateway_interaction(store, session, gateway, now)) {
            return;
        }
        let key = self.usable_prefab(session, subject);
        if named.is_some_and(|key| self.registry.use_key(session, key, counter, now)) {
            // A key's use at a vault moves the objectives that name the key (`adventures`).
            if let Some(prefab) = &key {
                let event = libretrv_world::adventures::Event::Interacted { prefab };
                self.adventure_event(session, &event);
            }
            return;
        }
        if named.is_some_and(|item| self.begin_hold(session, item, counter, now)) {
            return;
        }
        // An Origin Portal Potion's portal: the teleport where it leads, the world's starting
        // point or back to the way out, which answers the begin (libretrv_world::town_portal).
        if let Some(to) = self.registry.town_portal_to(session, subject) {
            let teleport = protocol::teleport_to(entity.0, to);
            self.deliver_frame(session, vec![teleport], Delivery::Reliable);
            self.send_burst(session, to);
            return;
        }
        // A linked portal: the teleport to the next of its colour (`linked_portals`).
        if let Some(to) = self.linked_portal(session, subject) {
            self.through_portal(session, to);
            return;
        }
        let registry = &mut self.registry;
        let harvest = named.and_then(|upkeep| registry.harvest(session, |_, e| e == upkeep, now));
        if let Some(events) = harvest {
            self.count_plants(session, &events);
            self.route(events, None);
            return;
        }
        // A wild plant's interactive harvests it (libretrv_world::adventure::harvest).
        let wild = named.and_then(|plant| self.registry.harvest_wild(session, plant, now));
        if let Some(events) = wild {
            self.route(events, None);
            return;
        }
        // A Hero Rally Point summons heroes (`club_heroes`).
        if self.use_rally_point(store, session, subject, counter) {
            return;
        }
        // A trading post lists the player, its window the client's (`trade`); a refused use is
        // cancelled.
        if let Some(post) = self.trading_post_at(session, subject) {
            if !self.use_post(store, session, post) {
                self.cancel_interaction(session, entity, counter);
            }
            return;
        }
        // A club fixture's object: the donation box stands, the Clubit Stand pays
        // (`club_fixtures`).
        match self.club_fixture_interaction(store, session, subject) {
            Some(Ok(())) => return,
            Some(Err(_)) => return self.cancel_interaction(session, entity, counter),
            None => {}
        }
        // A Homeworld Heart likes its club's world or unlikes it (`likes`).
        if self.heart_interaction(store, session, subject, counter) {
            return;
        }
        let content = self.registry.content();
        let chest = self
            .registry
            .world_of(session)
            .and_then(|world| self.registry.instance(world))
            .and_then(|instance| {
                instance
                    .objects()
                    .find(|object| {
                        object.entity.map(|e| i64::try_from(e.0).unwrap_or(-1)) == Some(subject)
                            && is_chest(content, &object.path)
                    })
                    .map(|object| (object.entity, object.path.clone()))
            })
            // A delve's storage chest (`delves`).
            .or_else(|| {
                let (path, _) = self.hosted_device(session, subject)?;
                let chest = u64::try_from(subject).ok().map(EntityId);
                is_chest(content, &path).then_some((chest, path))
            });
        if let Some((chest, path)) = chest {
            trace!(session = %session, "a chest's window opened");
            let storage = self.registry.content().chest_kind(&path).is_some();
            if let Some(chest) = chest.filter(|_| storage) {
                self.show_open_chest(store, session, chest);
            }
            return;
        }
        // A station's window is the client's too, where trvd serves it (`crafting`), a
        // progression bench's where the install defines its system (a bench of another, the
        // giantlands', is cancelled); a refiller fills (the Rejuvenation Station,
        // `libretrv_world::flask`).
        let station = self.station_at(session, subject);
        let systems = &self.registry.content().progression;
        let progression = (station.as_ref())
            .and_then(|(_, at)| at.progression.as_ref())
            .filter(|system| systems.get(system).is_some());
        if let Some(system) = progression {
            trace!(session = %session, system, "a progression bench's window opened");
            return;
        }
        if let Some(refiller) = station.as_ref().and_then(|(_, at)| at.refiller.as_ref()) {
            trace!(session = %session, "a refiller used");
            let filled = self.registry.refill(session, refiller, now);
            self.route(filled, None);
            return;
        }
        if station.is_some_and(|(_, station)| crafting::serves(&station, self.registry.content())) {
            trace!(session = %session, "a station's window opened");
            return;
        }
        // A merchant trvd serves: its store's window is the client's too (`merchants`).
        if let Some(merchant) = self.merchant_at(session, subject) {
            self.open_merchant(session, merchant);
            return;
        }
        // An adventure giver: its dialog is the client's, which asks with `RequestAdventure`
        // (`adventures`).
        if self.giver_at(session, subject).is_some() {
            trace!(session = %session, "an adventure giver's dialog opened");
            return;
        }
        // The Public Delve Queue's sign: in or out, its begin left standing (`delves::public`).
        if self.delve_sign_use(session, prefab.as_deref()) {
            return;
        }
        // A private PvP matchmaker queues its player (`duel`).
        if self.private_queue_use(session, subject) {
            return self.cancel_interaction(session, entity, counter);
        }
        // The hub's PvP portal: the open match's world (`pvp`), none for a player in a delve
        // queue (`delves::public`).
        let pvp = self.pvp_portal_use(session, subject);
        if pvp.is_some() && self.delve_queued_refuses_pvp(session) {
            return self.cancel_interaction(session, entity, counter);
        }
        if let Some(world) = pvp
            && self.take_trip(session, crate::travel::Destination::Pvp(world))
        {
            debug!(session = %session, "through the PvP match's portal");
            return;
        }
        // The hub's coin game portal: the game's world (`minigame`).
        if self.minigame_portal_use(session, subject)
            && self.take_trip(session, crate::travel::Destination::Minigame)
        {
            debug!(session = %session, "through the coin game's portal");
            return;
        }
        // A club portal of the hub: its club's world (`club_hq`).
        if let Some(to) = self.club_hq_portal(session, subject)
            && self.take_trip(session, to)
        {
            return;
        }
        // A cave portal of the geode hub (`geode::travel`): its trip, or cancelled.
        if let geode::Route::Handled(went) = geode::travel::portal_begin(self, session, subject) {
            if !went {
                self.cancel_interaction(session, entity, counter);
            }
            return;
        }
        // A placed portal trvd serves the world of: the world change, which ends the interaction
        // (`crate::travel`).
        if let Some(to) = self.placed_portal(session, subject)
            && self.take_trip(session, to)
        {
            debug!(session = %session, ?to, "through a placed portal");
            return;
        }
        if self.claim_on_wire(store, session, subject) {
            return;
        }
        // A Qubesly's, the Rally Blade's or a hub board's begin stands (`golden_thread`).
        if prefab.is_some_and(|prefab| self.leaves_unanswered(&prefab)) {
            trace!(session = %session, "a begin left unanswered, as the official server left it");
            return;
        }
        if let Some(events) = named.and_then(|_| self.registry.use_skulls(session, named, now)) {
            self.route(events, None);
        } else {
            match named.and_then(|named| self.registry.portal_trip(session, Some(named))) {
                Some(trip) => self.portal_trip(session, trip, now),
                None => self.tower_portal(session, named),
            }
        }
        self.cancel_interaction(session, entity, counter);
    }

    /// `CancelInteractionRPC (counter)` of `session`'s player `entity`, to it and the others.
    fn cancel_interaction(&mut self, session: SessionId, entity: EntityId, counter: i64) {
        let cancel = protocol::cancel_interaction(entity.0, counter);
        self.deliver_frame(session, vec![cancel.clone()], Delivery::Lossy);
        self.deliver_to_mates(session, &[cancel], Delivery::Lossy);
    }

    /// The id of the world's `gmworldinventory` service entity, whose `ServiceInventory` (0x822)
    /// the client's community chest window shows and its `GiveTo` and `TakeFrom` name (OBSERVED
    /// on the rig: `GiveTo (35, ..., 1041, ...)`, 35 that service's id in the hub's
    /// entry); `None` when the entry has no such service.
    fn chest_service(&self) -> Option<u64> {
        self.entry
            .services()
            .find(|service| service.name.as_deref() == Some(CHEST_SERVICE))
            .map(|service| service.id)
    }

    /// Remembers `chest` as the chest `session`'s player has open and shows it a community
    /// chest's slots in the chest service's `ServiceInventory` ([`WorldHost::chest_service`];
    /// ours: one service shows the chest each player opened, which the store keeps per placed
    /// chest). A club's, for a rank that opens it, is shown nothing: its service holds its slots
    /// since the entry (OBSERVED: no 0x1A6 at 2 of 2 uses, `WorldHost::club_entry_bodies`).
    fn show_open_chest(&mut self, store: &mut Store, session: SessionId, chest: EntityId) {
        let shown = self.registry.chest(store, session, chest);
        if let Err(error) = &shown {
            warn!(session = %session, %error, "a chest could not be read");
        }
        // Only a chest shown is open: one its rank does not open is shown nothing, now or later.
        let shown = shown.ok().flatten();
        if let Some(member) = self.members.get_mut(&session) {
            member.open_chest = shown.as_ref().map(|_| chest);
        }
        let Some((kind, held)) = shown else {
            return;
        };
        if kind != libretrv_world::chests::ChestKind::Community {
            return;
        }
        let Some(service) = self.chest_service() else {
            return;
        };
        match protocol::service_inventory(service, &held, &self.registry.content().items) {
            Ok(update) => self.deliver_frame(session, vec![update], Delivery::Reliable),
            Err(error) => error!(%error, "a community chest's slots could not be built"),
        }
    }

    /// `session`'s player moves items into or out of the community chest shown as `chest`
    /// (`GiveTo`, `TakeFrom`; `libretrv_world::chests`): libretrv-world applies it
    /// ([`Registry::chest_move`]) and the player is told its containers' change and every player
    /// shown the chest the chest's slots; a refusal changes nothing and tells nobody.
    ///
    /// # Errors
    ///
    /// The refusal ([`libretrv_world::chests::ChestError`]).
    pub(crate) fn chest_move(
        &mut self,
        store: &mut Store,
        session: SessionId,
        chest: EntityId,
        request: libretrv_world::chests::ChestMove,
        now: Instant,
    ) -> Result<(), libretrv_world::chests::ChestError> {
        // A move naming a chest service goes to the chest of its kind the player has open.
        let chest = match self.chest_service_kind(session, chest.0) {
            Some(kind) => (self.members.get(&session))
                .and_then(|member| member.open_chest)
                .filter(|open| self.registry.chest_kind(session, *open) == Some(kind))
                .ok_or(libretrv_world::InventoryRefusal::NoAccess)?,
            None => chest,
        };
        let logged = self.chest_log(store, session, chest, &request);
        // What goes into a chest or comes out of it is no play (`bag`).
        let events = self.moved_by(BagCause::Moved, |host| {
            (host.registry).chest_move(store, session, chest, request, now)
        })?;
        self.route(events, None);
        self.chest_logged(logged);
        Ok(())
    }

    /// `session`'s player loots at `now` (`Loot (cube)`, crate::world::game): the cube of that
    /// entity, or with 0 every cube in reach, gear from its loot-all rarity up, as libretrv-world
    /// decides it ([`Registry::loot`]); the cubes fly to it, every player present is told, and its
    /// inventory's change and notice follow as a drop's do. Nothing to loot answers nothing.
    /// Returns how many cubes it looted.
    pub(crate) fn loot(&mut self, session: SessionId, cube: i64, now: Instant) -> usize {
        let Some(member) = self.members.get(&session) else {
            return 0;
        };
        let pick = match u64::try_from(cube) {
            Ok(0) | Err(_) => libretrv_world::LootPick::All {
                min_rarity: member.loot_rarity,
            },
            Ok(entity) => libretrv_world::LootPick::One(EntityId(entity)),
        };
        match self.registry.loot(session, pick, now) {
            Ok(outcome) => {
                let looted = outcome.cubes.len();
                debug!(session = %session, looted, "loot");
                self.route(outcome.events, None);
                // The Loot key at a run's room's Cursed Skulls or a dungeon's exit portal, when it
                // looted nothing (libretrv_world::skulls, libretrv_world::dungeon_runs).
                let named = u64::try_from(cube).ok().filter(|&id| id != 0).map(EntityId);
                if looted == 0 {
                    if let Some(events) = self.registry.use_skulls(session, named, now) {
                        self.route(events, None);
                    } else {
                        match self.registry.portal_trip(session, named) {
                            Some(trip) => self.portal_trip(session, trip, now),
                            None => self.tower_portal(session, named),
                        }
                    }
                }
                looted
            }
            Err(error) => {
                debug!(session = %session, %error, "loot of a player in no world");
                0
            }
        }
    }

    /// `session`'s client ended its interaction `counter`, a key's use
    /// (`EndOrQueueInteraction`, `crate::world::actions`): the vault's opening it began ends with
    /// nothing, the key kept ([`Registry::end_key`]); the tick tells the lock. A watering can's or
    /// Insta-Grower's hold it names ends (`garden`).
    pub(crate) fn end_key(&mut self, store: &mut Store, session: SessionId, counter: i64) {
        self.end_hold(store, session, counter);
        if self.registry.end_key(session, counter, Instant::now()) {
            debug!(session = %session, "a vault's opening ended by its client");
        }
    }

    /// The store's catalogue, whose claims the players' mastery and dungeon chests pay.
    pub(crate) fn set_catalog(&mut self, catalog: Arc<Catalog>) {
        self.catalog = Some(catalog);
    }

    /// The content of the worlds made from now on, and of the registry's own reads; a running
    /// world keeps its own (`crate::reload`).
    pub(crate) fn set_content(&mut self, content: Arc<WorldContent>) {
        self.registry.set_content(content);
    }

    /// Counts into `telemetry`, with a tally of its own on the thread.
    pub(crate) fn set_telemetry(&mut self, telemetry: Arc<crate::telemetry::Telemetry>) {
        self.tally = telemetry.host_tally();
        self.telemetry = telemetry;
    }

    /// Shows the clubs of `clubs` in the players' 0x188 ([`WorldHost::club_badge`]), and names
    /// each club's world by them ([`libretrv_world::Registry::share_clubs`]).
    pub(crate) fn set_clubs(&mut self, clubs: libretrv_world::clubs::SharedClubs) {
        self.registry.share_clubs(Arc::clone(&clubs));
        self.clubs = Some(clubs);
    }

    /// What `account`'s 0x188 shows of its clubs now: nothing without a club book.
    pub(crate) fn club_badge(&self, account: AccountId) -> libretrv_world::clubs::Badge {
        let Some(clubs) = &self.clubs else {
            return libretrv_world::clubs::Badge::default();
        };
        let book = clubs
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        book.badge(account)
    }

    /// `account`'s 0x188 changed to `badge` (`crate::clubs`): its own client gets every field, the
    /// players who see it f0 and f1, and its `clubMembership` objectives move to its clubs' count.
    pub(crate) fn club_badge_changed(
        &mut self,
        account: AccountId,
        badge: &libretrv_world::clubs::Badge,
    ) {
        let Some(session) = self.session_of_account(account) else {
            return;
        };
        let Some(entity) = self.members.get(&session).map(|member| member.entity.0) else {
            return;
        };
        let deltas = protocol::clubs::badge_delta(badge, true)
            .and_then(|own| Ok((own, protocol::clubs::badge_delta(badge, false)?)));
        let (own, others) = match deltas {
            Ok(deltas) => deltas,
            Err(error) => return warn!(%error, "a club badge could not be built"),
        };
        let own = protocol::delta_update(entity, &own);
        self.deliver_frame(session, vec![own], Delivery::Reliable);
        let others = protocol::delta_update(entity, &others);
        self.deliver_to_mates(session, &[others], Delivery::Reliable);
        let count = i64::try_from(badge.order.len()).unwrap_or(i64::MAX);
        self.adventure_event(session, &libretrv_world::adventures::Event::Clubs { count });
    }

    /// Counts a refusal the host made, by its type and variant, for the telemetry. A new
    /// request the host refuses with no `Err` back to the dispatch calls it beside its log line.
    pub(crate) fn count_refused<T: std::fmt::Debug>(&mut self, refusal: &T) {
        if let Some(tally) = self.tally.as_mut() {
            tally.refused(refusal);
        }
    }

    /// Counts a desync of `kind` for the telemetry: something the client sent that the host set
    /// right.
    pub(crate) fn count_desync(&mut self, kind: &'static str) {
        if let Some(tally) = self.tally.as_mut() {
            tally.desync(kind);
        }
    }

    /// Gives what the host counted since the last call to the telemetry's book: once a second,
    /// at the metrics copy, so the tick itself never takes the book's lock.
    pub(crate) fn merge_telemetry(&mut self) {
        self.tally_usage();
        if let Some(tally) = self.tally.as_mut() {
            self.telemetry.merge_host(tally);
            self.columns_at_copy = self.columns_made();
        }
    }

    /// Counts a panic the store thread caught in `what` (`job:<label>`, `tick`, `flush` or
    /// `think`) for the telemetry; the panic hook counts its location.
    pub(crate) fn tally_panic(&mut self, what: impl Into<std::borrow::Cow<'static, str>>) {
        if let Some(tally) = self.tally.as_mut() {
            tally.panicked(what);
        }
    }

    /// A think took `took`, after the job `before`: one over `slow_think_ms` counts for the
    /// telemetry by its longest phase, with its phases, the players and awake mobs, the columns
    /// made since the last metrics copy and the engine events it routed.
    pub(crate) fn after_think(&mut self, took: std::time::Duration, before: &'static str) {
        let slow = std::time::Duration::from_millis(self.telemetry.thresholds().slow_think_ms);
        if self.tally.is_none() || took <= slow {
            return;
        }
        let ([inbox, worlds, route, flush], events) = self.last_think;
        let ms = |time: std::time::Duration| u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
        let phases = [
            ("inbox", inbox),
            ("worlds", worlds),
            ("route", route),
            ("flush", flush),
        ];
        let (longest, _) = phases
            .into_iter()
            .max_by_key(|(_, time)| *time)
            .unwrap_or(("inbox", inbox));
        let players = self.members.values().filter(|m| m.seat == Seat::Client);
        let awake: usize = self.registry.instances().map(|w| w.awake_count()).sum();
        let sample = serde_json::json!({
            "ms": ms(took),
            "phases_ms": {"inbox": ms(inbox), "worlds": ms(worlds), "route": ms(route), "flush": ms(flush)},
            "players": players.count(),
            "mobs_awake": awake,
            "columns_made": self.columns_made().saturating_sub(self.columns_at_copy),
            "events_routed": events,
            "after_job": before,
        });
        if let Some(tally) = self.tally.as_mut() {
            tally.slow_think(longest, ms(took), sample);
        }
    }

    /// The columns every loaded world has made so far.
    fn columns_made(&self) -> u64 {
        let made = self.registry.instances().filter_map(|world| {
            let terrain = world.column_terrain()?;
            Some(terrain.memo_counts().made)
        });
        made.sum()
    }

    /// Sends the uses of the Shadow Tower's stations to `asks` ([`crate::tower`]).
    pub(crate) fn set_tower(
        &mut self,
        tower: Arc<Tower>,
        asks: UnboundedSender<crate::tower::Ask>,
    ) {
        self.tower = Some((tower, asks));
    }

    /// Sends the clubs whose fixtures this host changes to `news`
    /// ([`crate::clubs::serve_fixture_news`]).
    pub(crate) fn set_club_news(&mut self, news: UnboundedSender<libretrv_store::ClubId>) {
        self.club_news = Some(news);
    }

    /// Sends the world changes placed portals ask for to `trips` ([`crate::travel::serve_trips`]).
    pub(crate) fn set_trips(&mut self, trips: UnboundedSender<crate::travel::Trip>) {
        self.trips = Some(trips);
    }

    /// Where the object shown as `subject` in `session`'s player's world leads, when it is a
    /// portal of the install's whose world trvd serves ([`crate::travel::portal_destination`]): a
    /// placed one, or a hub portal among its world's entry's spawns ([`WorldHost::entry_spawn`]:
    /// the geode hub's to the hub, the hub's to the geode hub). A captured spawn of another type
    /// stays unserved: a type-14 one may be another world's than the Radiant Ruins' (ours).
    fn placed_portal(
        &self,
        session: SessionId,
        subject: i64,
    ) -> Option<crate::travel::Destination> {
        // A bottle world's portal, which an item's impact opened (libretrv_world::town_portal).
        if let Some(portal) = self.registry.opened_portal(session, subject) {
            let served = &self.adventure2;
            return crate::travel::portal_destination(&portal, self.serves_geode(), served);
        }
        let subject = EntityId(u64::try_from(subject).ok()?);
        let instance = self.registry.instance(self.registry.world_of(session)?)?;
        let book = &self.registry.content().portals;
        let object = instance
            .objects()
            .find(|object| object.entity == Some(subject));
        let portal = match object {
            Some(object) => book.get(&object.path)?.clone(),
            None => {
                let spawn = self.entry_spawn(session, subject.0)?;
                spawn_portal(spawn, book).filter(|portal| portal.kind == HUB_PORTAL)?
            }
        };
        crate::travel::portal_destination(&portal, self.serves_geode(), &self.adventure2)
    }

    /// Asks for `session`'s player's world change to `to` ([`crate::travel::serve_trips`]);
    /// whether it went to be carried out.
    fn take_trip(&self, session: SessionId, to: crate::travel::Destination) -> bool {
        let account = self.members.get(&session).map(|member| member.account);
        let (Some(trips), Some(account)) = (&self.trips, account) else {
            return false;
        };
        trips.send(crate::travel::Trip { account, to }).is_ok()
    }

    /// Sends `ask` of `session`'s player to trvd's tower ([`crate::tower`]).
    fn ask_tower(&self, session: SessionId, ask: impl FnOnce(AccountId) -> crate::tower::Ask) {
        let account = self.members.get(&session).map(|member| member.account);
        if let (Some((_, asks)), Some(account)) = (&self.tower, account) {
            let _ = asks.send(ask(account));
        }
    }

    /// The Shadow Tower's open station at hand for `session`'s player, in the lobby or a run's
    /// Pinnacle, the placed object `named` or the nearest of the stations' open portals within the
    /// dungeons' interact reach: an entry there ([`crate::tower`]).
    fn tower_portal(&self, session: SessionId, named: Option<EntityId>) {
        let world = self.registry.world_of(session);
        let Some(world) = world.filter(|&world| self.registry.has_portals(world)) else {
            return;
        };
        let instance = self.registry.instance(world);
        let Some((instance, player)) = instance.and_then(|at| Some((at, at.player(session)?)))
        else {
            return;
        };
        let reach = self
            .registry
            .content()
            .data
            .tuning()
            .dungeons
            .interact_reach;
        let portals = instance
            .objects()
            .filter(|object| named.is_none_or(|e| object.entity == Some(e)));
        let open = |cell| {
            self.registry
                .portal(world, cell)
                .is_some_and(|at| at.run.is_some())
        };
        let nearest = portals
            .filter(|object| open(object.cell))
            .map(|object| (object.cell, away(object.cell, player.position)))
            .filter(|(_, away)| *away <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((cell, _)) = nearest {
            self.ask_tower(session, |account| crate::tower::Ask::Enter {
                account,
                cell,
            });
        }
    }

    /// `InteractWithBlock` of `session`'s player at `cell` (`crate::world::game`): an entry at an
    /// open station there, the client's tower window its own; at a liquid source the source
    /// turned off or on ([`Registry::press_source`]; INFERRED that the press is this message); at
    /// an LED, a Numbers, an Instrument or a Music Note block its press ([`Registry::press_block`],
    /// FACT 457 the client's handlers); else nothing.
    pub(crate) fn use_station(&mut self, session: SessionId, cell: BlockPos) {
        let world = self.registry.world_of(session);
        let portal = world.and_then(|world| self.registry.portal(world, cell));
        if portal.is_some_and(|portal| portal.run.is_some()) {
            self.ask_tower(session, |account| crate::tower::Ask::Enter {
                account,
                cell,
            });
        } else if let Some(sent) = self.registry.press_source(session, cell, Instant::now()) {
            self.route(sent, None);
        } else if let Some(sent) = self.registry.press_block(session, cell) {
            self.route(sent, None);
        }
    }

    /// The tower window's OPEN of `session`'s player at the station at `cell`, floor set `set`
    /// at `difficulty` as the client sent them (`crate::world::game`): to trvd's tower.
    pub(crate) fn open_station(
        &self,
        session: SessionId,
        cell: BlockPos,
        set: i64,
        difficulty: i64,
    ) {
        self.ask_tower(session, |account| crate::tower::Ask::Open {
            account,
            cell,
            set,
            difficulty,
        });
    }

    /// `session`'s player's trip through a dungeon's portal used at `now`, to `to` after `after`
    /// ([`Registry::portal_trip`]): at once with no delay, else at the first think past it
    /// ([`WorldHost::trips_due`]; OBSERVED, the sea dragon's lair: TeleportTo 118 ms after the
    /// top portal's use).
    fn portal_trip(
        &mut self,
        session: SessionId,
        (to, after): ([f32; 3], std::time::Duration),
        now: Instant,
    ) {
        match self.members.get_mut(&session) {
            Some(member) if !after.is_zero() => member.trip = Some((now + after, to)),
            _ => self.through_portal(session, to),
        }
    }

    /// The portal trips due by `now` go ([`WorldHost::portal_trip`]), but a dead player's.
    fn trips_due(&mut self, now: Instant) {
        let mut due: Vec<(SessionId, [f32; 3])> = Vec::new();
        for (&session, member) in &mut self.members {
            if let Some((_, to)) = member.trip.filter(|&(at, _)| at <= now) {
                member.trip = None;
                due.push((session, to));
            }
        }
        due.sort_unstable_by_key(|&(session, _)| session);
        for (session, to) in due {
            if !self.registry.is_dead(session) {
                self.through_portal(session, to);
            }
        }
    }

    /// `session`'s player goes through a dungeon's exit portal to `to`, the dungeon's start
    /// (`libretrv_world::dungeon_runs`), or through a linked portal to its partner
    /// (`linked_portals`): `TeleportTo`, as an admin's teleport within a world.
    fn through_portal(&mut self, session: SessionId, to: [f32; 3]) {
        let Some(entity) = self.members.get(&session).map(|member| member.entity.0) else {
            return;
        };
        debug!(session = %session, ?to, "through a portal within the world");
        self.deliver_frame(
            session,
            vec![protocol::teleport_to(entity, to)],
            Delivery::Reliable,
        );
        self.send_burst(session, to);
    }

    /// `session`'s player's loot-all rarity (`SetMinLootAllRarity`): kept for its `Loot (0)` and
    /// in the store ([`LOOT_RARITY_KEY`]), shown in its own entity at its next entry. The client
    /// keeps it itself, so nothing is sent.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the store refuses the write; the member keeps the rarity anyway.
    pub(crate) fn set_loot_all_rarity(
        &mut self,
        store: &mut Store,
        session: SessionId,
        rarity: i64,
    ) -> Result<(), StoreError> {
        let Some(member) = self.members.get_mut(&session) else {
            return Ok(());
        };
        member.loot_rarity = rarity;
        let account = member.account;
        self.store_extra(store, account, LOOT_RARITY_KEY, &rarity)
    }

    /// `session`'s player's inventory request (`crate::world::inventory`), as libretrv-world applies
    /// it ([`Registry::inventory_request`]) at `now`: the slots that changed go to the player, and
    /// those of the containers others are shown to the other players of its world, as the encode
    /// table sends `InventoryChanged`; the registry writes the change at its next flush. A refused
    /// request changes nothing and tells nobody (the client changed nothing of its own).
    ///
    /// # Errors
    ///
    /// [`InventoryError`], why nothing changed.
    pub(crate) fn inventory_request(
        &mut self,
        session: SessionId,
        request: InventoryRequest,
        now: Instant,
    ) -> Result<(), InventoryError> {
        let unix_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        // The inventory's own moves and trashes use nothing (`bag`).
        let events = self.moved_by(BagCause::Moved, |host| {
            (host.registry).inventory_request(session, request, now, unix_secs)
        })?;
        self.route(events, None);
        self.follow_food(session);
        Ok(())
    }

    /// After a change of `session`'s player's items: when what it wears of foods is not its
    /// equipped food, what it wears follows ([`Registry::food_changed`]).
    fn follow_food(&mut self, session: SessionId) {
        if self.registry.food_changed(session) {
            self.rewear(session);
        }
    }

    /// `session`'s player's equip request (`EquipItem`, `UnequipItem` or `UnequipAndRemove`;
    /// `crate::world::game`) for the item in global inventory slot `slot`, as libretrv-world applies
    /// it ([`Registry::equip`], [`Registry::unequip`], [`Registry::unequip_and_remove`]): the
    /// change goes to the player and the others as the encode table sends `EquipmentChanged`. A
    /// refused request changes nothing and tells nobody (the client changed nothing itself).
    ///
    /// # Errors
    ///
    /// [`libretrv_world::EquipRefusal`], why nothing changed.
    pub(crate) fn equip_request(
        &mut self,
        store: &mut Store,
        session: SessionId,
        slot: i64,
        request: EquipRequest,
    ) -> Result<(), libretrv_world::EquipRefusal> {
        let weapon = self.picked_weapon(session);
        let events = match request {
            EquipRequest::Equip => self.registry.equip(session, slot)?,
            EquipRequest::Unequip => self.registry.unequip(session, slot)?,
            EquipRequest::Remove => self.registry.unequip_and_remove(session, slot)?,
        };
        let Some(kept) = self.repick(session) else {
            self.route(events, None);
            self.follow_weapon(store, session, weapon);
            // A piece's effect list or its food goes on or comes off (`WorldHost::worn`).
            self.rewear(session);
            return Ok(());
        };
        // The bar's patches go in the equip's frame, after its update (the official update held
        // both, OBSERVED; nothing depends on their order, INFERRED).
        self.end_pass();
        self.pass = Some(BTreeMap::new());
        self.route(events, None);
        if let (Some(after), Some(entity)) = (
            self.player_profile(store, session),
            self.members.get(&session).map(|member| member.entity),
        ) {
            let kept = self.laid(session, kept, &self.held_swaps(session));
            let before = after.clone().with_picks(kept);
            self.send_changes(session, &before, &self.own_ids(entity), &after);
        }
        self.end_pass();
        self.follow_weapon(store, session, weapon);
        self.rewear(session);
        Ok(())
    }

    /// A request of `session`'s player's gem window (`libretrv_world::sockets`): the gem socketed or
    /// removed as libretrv-world decides it, and every player of its world told in place
    /// (`WorldEvent::EquipmentChanged`: the slots, 0x0E), then the bar the gems' swaps make
    /// ([`WorldHost::follow_gems`]). A refusal changes nothing and gets no answer, as the client
    /// changed nothing itself.
    ///
    /// # Errors
    ///
    /// [`libretrv_world::sockets::SocketRefusal`], why nothing changed.
    pub(crate) fn gem_request(
        &mut self,
        store: &mut Store,
        session: SessionId,
        request: GemRequest,
    ) -> Result<(), libretrv_world::sockets::SocketRefusal> {
        let before = self.before_gems(store, session);
        let events = match request {
            GemRequest::Socket {
                index,
                slot,
                container,
            } => {
                let events = self.registry.socket_gem(session, index, slot, container)?;
                self.adventure_event(session, &libretrv_world::adventures::Event::GemEquipped);
                events
            }
            GemRequest::Remove {
                index,
                gem,
                keep,
                target,
            } => self
                .registry
                .unsocket_gem(session, index, gem, keep, target)?,
        };
        self.route(events, None);
        if let Some(before) = before {
            self.follow_gems(store, session, before);
        }
        Ok(())
    }

    /// `session`'s player's profile and its own entity's ids, before a change of its gems
    /// ([`WorldHost::follow_gems`]).
    fn before_gems(
        &self,
        store: &mut Store,
        session: SessionId,
    ) -> Option<(PlayerProfile, OwnIds)> {
        let entity = self.members.get(&session)?.entity;
        Some((self.player_profile(store, session)?, self.own_ids(entity)))
    }

    /// After a level change of `session`'s player, which unlocks, locks or takes away items of
    /// its bar: a live ability whose item left the usable bar is cancelled as a gem's removal
    /// cancels it ([`WorldHost::follow_gems`]), what it wears follows the bar
    /// ([`Registry::wear`]), its swaps in turn ([`WorldHost::follow_swaps`]); the Dino Tamer's
    /// level-3 passive and the Boomeranger's bomb.
    pub(super) fn follow_level(&mut self, store: &mut Store, session: SessionId) {
        let now = Instant::now();
        if let Some(bar) = self.usable_bar(session) {
            let kept: Vec<u64> = bar.into_iter().map(|(_, id)| id).collect();
            let cancelled = self.registry.cancel_gone(session, &kept, now);
            self.route(cancelled, None);
        }
        let (worn, bar) = (self.worn(session), self.bar(session));
        let effects = self.registry.wear(session, worn, bar, now);
        self.route(effects, None);
        self.follow_swaps(store, session);
        self.subclass_badges_due(session);
        self.level_reached(session);
    }

    /// After a change of `session`'s player's gems from `before`: each item a swap, or its
    /// removal, puts on the bar gets a fresh id
    /// ([`HubEntry::renewed_roles`]), a live ability whose item left the bar is cancelled, sending
    /// nothing, as the clients cancel theirs at the removal ([`Registry::cancel_gone`]), the bar
    /// and its bindings change in place for the player and the others
    /// ([`WorldHost::send_changes`]), and the worn items' effects follow ([`Registry::wear`]).
    fn follow_gems(
        &mut self,
        store: &mut Store,
        session: SessionId,
        (before, before_ids): (PlayerProfile, OwnIds),
    ) {
        if let Some(after) = self.player_profile(store, session) {
            self.follow_bar(store, session, (&before, &before_ids), &after);
        }
    }

    /// After the engine added or ended an effect on `session`'s player: its slot swaps follow
    /// ([`WorldHost::follow_slot_swaps`]); when that changed its swaps ([`Member::swaps`]; a held
    /// 0x282, Empowered Growth's), its bar changes as a gem's change does
    /// ([`WorldHost::follow_gems`]).
    fn follow_swaps(&mut self, store: &mut Store, session: SessionId) {
        self.follow_slot_swaps(store, session);
        self.follow_form(store, session);
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (entity, kept) = (member.entity, member.swaps.clone());
        if self.swap_ins(session) == kept {
            return;
        }
        let Some(after) = self.player_profile(store, session) else {
            return;
        };
        let before = after.clone().with_swaps(kept);
        self.follow_bar(store, session, (&before, &self.own_ids(entity)), &after);
    }

    /// `session`'s player's bar changed from `before`'s, whose own entity had `before_ids`, to
    /// `after`'s: told as [`WorldHost::follow_gems`] says, `after`'s swaps kept as built
    /// ([`Member::swaps`]). What the worn items' change did to the swaps then follows in turn (a
    /// removed gem's held 0x282 ends with its wear; [`WorldHost::follow_swaps`]).
    fn follow_bar(
        &mut self,
        store: &mut Store,
        session: SessionId,
        (before, before_ids): (&PlayerProfile, &OwnIds),
        after: &PlayerProfile,
    ) {
        self.renew(session, self.entry.renewed_roles(before, after));
        let now = Instant::now();
        if let Some(bar) = self.usable_bar(session) {
            let kept: Vec<u64> = bar.into_iter().map(|(_, id)| id).collect();
            let cancelled = self.registry.cancel_gone(session, &kept, now);
            self.route(cancelled, None);
        }
        self.send_changes(session, before, before_ids, after);
        self.keep_swaps(session, after.swaps.clone());
        let (worn, bar) = (self.worn(session), self.bar(session));
        let effects = self.registry.wear(session, worn, bar, now);
        self.route(effects, None);
        self.follow_swaps(store, session);
    }

    /// After the engine added or ended an effect on `session`'s player, or a begin gave a picker
    /// back: when that changed the slot swaps it holds ([`Member::slot_swaps`]), its pickers play
    /// anew, the owner told by the bar's patch, the others by its touch. The picked use of what a
    /// new swap's picker played before it then ends (FACT `FUN_1407a1880`, its start's end of the
    /// f10 item's use), and so does that of what a swap that went played (FACT `FUN_1407a0e10`:
    /// the picker back, then that interaction ended), both by trvd's cancel, which tells
    /// nothing of a use a begin already interrupted, such as the cast that
    /// applied the swap. A charged shooter's use runs on instead: the client's local end of it
    /// sends its shot, which fires it as a release (FACT `FUN_140764390`). A swap with f2
    /// cancels nothing at its end: a begin of what it plays gave the picker
    /// back, and the exe ends it only after that item's cancel.
    fn follow_slot_swaps(&mut self, store: &mut Store, session: SessionId) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (entity, kept) = (member.entity, member.slot_swaps.clone());
        let picks = member.picks.clone();
        let held = self.held_swaps(session);
        if held == kept {
            return;
        }
        let gone = |was: &&HeldSwap| {
            !was.ends_at_begin && !held.iter().any(|now| now.effect == was.effect)
        };
        let new = held.iter().filter(|now| {
            self.lays(session, now) && !kept.iter().any(|was| was.effect == now.effect)
        });
        let took_over = new.filter_map(|swap| self.unswapped(session, swap.picker));
        let cancels: Vec<i64> = kept
            .iter()
            .filter(gone)
            .map(|was| was.plays)
            .chain(took_over)
            .collect();
        if let Some(after) = self.player_profile(store, session) {
            let before = after.clone().with_picks(self.laid(session, picks, &kept));
            self.send_changes(session, &before, &self.own_ids(entity), &after);
        }
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        member.slot_swaps = held;
        // As `WorldHost::cancel_picked` does, inside the pass under way.
        let ends = |use_: &mut PickedUse| !use_.charged && cancels.contains(&use_.slot);
        if let Some(use_) = member.picked.take_if(ends) {
            if use_.melee {
                member.inbox.stop_swings(use_.counter);
            }
            let cancel = AbilityInput::Cancel {
                counter: use_.counter,
            };
            let events = self.registry.ability_input(session, cancel, Instant::now());
            self.route(events, None);
        }
    }

    /// After the engine added or ended an effect on `session`'s player: when that changed the
    /// polymorph it wears ([`Member::form`]), its look changes in place
    /// for the player and the others ([`HubEntry::changes`]: 0x52, 0x50, whole on another
    /// skeleton, 0xB8, and 0x178 whole when the body it is dressed with changes; its hides go
    /// with the effect, `libretrv_world`'s `SlotHidden`), and the end of the one it wore ends its use
    /// in progress, as trvd's cancel (FACT `FUN_14072b450`), but a charged shooter's, whose
    /// client's own end sends its shot ([`WorldHost::follow_slot_swaps`]).
    fn follow_form(&mut self, store: &mut Store, session: SessionId) {
        // A conveyance form whose effects a death took ends first, telling the look itself.
        if self.form_lost(store, session) {
            return;
        }
        let form = self.registry.polymorph(session);
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        if member.form == form {
            return;
        }
        let (entity, kept) = (member.entity, std::mem::replace(&mut member.form, form));
        if let Some(after) = self.player_profile(store, session) {
            let before = after.clone().with_form(kept.clone());
            self.send_changes(session, &before, &self.own_ids(entity), &after);
        }
        self.keep_look(session);
        let live = kept.and(self.registry.cut_counter(session));
        let Some((counter, member)) = live.zip(self.members.get_mut(&session)) else {
            return;
        };
        if let Some(use_) = member.picked.take_if(|use_| use_.counter == counter)
            && use_.melee
        {
            member.inbox.stop_swings(counter);
        }
        let cancel = AbilityInput::Cancel { counter };
        let events = self.registry.ability_input(session, cancel, Instant::now());
        self.route(events, None);
    }

    /// The slot swaps `session`'s player holds ([`Registry::slot_swaps`]), for a class in
    /// [`actions::ENGINE_CLASSES`] alone.
    fn held_swaps(&self, session: SessionId) -> Vec<HeldSwap> {
        if !self.engine_class(session) {
            return Vec::new();
        }
        self.registry.slot_swaps(session)
    }

    /// What `session`'s player's pickers show: its picks with its held slot swaps laid over them
    /// ([`WorldHost::laid`]).
    fn shown_picks(&self, session: SessionId) -> BTreeMap<String, Pick> {
        let member = self.members.get(&session);
        let picks = member
            .map(|member| member.picks.clone())
            .unwrap_or_default();
        self.laid(session, picks, &self.held_swaps(session))
    }

    /// `picks` with the slot swaps `held` laid over them: the picker of
    /// each swap's slot type plays what the newest swap names, unless a begin gave it back, while
    /// `session`'s player's bar holds an item of that slot type (FACT `FUN_1407a1300` needs it).
    fn laid(
        &self,
        session: SessionId,
        mut picks: BTreeMap<String, Pick>,
        held: &[HeldSwap],
    ) -> BTreeMap<String, Pick> {
        let abilities = &self.registry.content().abilities;
        let slot_of = |path: &str| abilities.get(path).and_then(|ability| ability.slot_type);
        for swap in held.iter().filter(|swap| self.lays(session, swap)) {
            for (path, pick) in &mut picks {
                if slot_of(path) == Some(swap.picker) {
                    pick.slot = swap.plays;
                }
            }
        }
        picks
    }

    /// Whether the slot swap `swap` lays its slot over `session`'s player's picker
    /// ([`WorldHost::laid`]): no begin gave it back, and the bar holds an item of the slot type it
    /// plays.
    fn lays(&self, session: SessionId, swap: &HeldSwap) -> bool {
        let abilities = &self.registry.content().abilities;
        let plays = |path: &str| {
            abilities.get(path).and_then(|ability| ability.slot_type) == Some(swap.plays)
        };
        let bar = self.usable_bar(session).unwrap_or_default();
        !swap.given_back && bar.iter().any(|(path, _)| plays(path))
    }

    /// What the picker a slot swap `prefab` on `holder` takes over played before it, the swap's
    /// s1.f10 ([`WorldHost::unswapped`]).
    fn swapped_from(&self, holder: EntityId, prefab: &str) -> Option<i64> {
        let swap = self.registry.content().prefabs.get(prefab)?.slot_swap()?;
        self.unswapped(self.session_of_entity(holder)?, swap.picker)
    }

    /// What `session`'s player's picker of slot type `picker` plays with no slot swap laid over,
    /// which a swap saves as its f10 (FACT `FUN_1407a1300` saves the picker's f0); `None`
    /// for no such picker, or for a class not in [`actions::ENGINE_CLASSES`], whose pickers no
    /// swap moves.
    fn unswapped(&self, session: SessionId, picker: i64) -> Option<i64> {
        if !self.engine_class(session) {
            return None;
        }
        let content = self.registry.content();
        let picks = &self.members.get(&session)?.picks;
        let bar = self.usable_bar(session)?;
        bar.iter().find_map(|(path, _)| {
            let picks_it = content.abilities.get(path)?.slot_type == Some(picker);
            picks.get(path).filter(|_| picks_it).map(|pick| pick.slot)
        })
    }

    /// Keeps `swaps` as those `session`'s player's bar was built with ([`Member::swaps`]).
    fn keep_swaps(&mut self, session: SessionId, swaps: BTreeMap<String, Equippable>) {
        if let Some(member) = self.members.get_mut(&session) {
            member.swaps = swaps;
        }
    }

    /// A puppet's equip of the first piece of `prefab` it holds outside its class inventory
    /// ([`WorldHost::equip_request`]): a note of what it did, or why it did nothing.
    pub(crate) fn equip_prefab(
        &mut self,
        store: &mut Store,
        session: SessionId,
        prefab: &str,
    ) -> Result<String, String> {
        let global = self
            .registry
            .inventory(session)
            .ok_or_else(|| "the puppet is not in a world".to_owned())?
            .items()
            .filter(|(kind, _, held)| {
                *kind != ContainerKind::Class && held.item.prefab.eq_ignore_ascii_case(prefab)
            })
            .find_map(|(kind, at, _)| libretrv_world::inventory::global_slot(kind, at))
            .ok_or_else(|| {
                "the puppet holds no such piece outside its class inventory".to_owned()
            })?;
        self.equip_request(store, session, global, EquipRequest::Equip)
            .map(|()| "equipped".to_owned())
            .map_err(|refusal| format!("the equip was refused: {refusal}"))
    }

    /// `session`'s player chose the block at global inventory slot `slot` of its build bag, or put
    /// it away (`None`): the block its mount lays ([`libretrv_world::Registry::choose_block`]).
    pub(crate) fn choose_block(&mut self, session: SessionId, slot: Option<i64>) {
        let at = slot.and_then(resolve_global);
        let at = at.and_then(|(kind, at)| (kind == ContainerKind::Build).then_some(at));
        self.registry.choose_block(session, at);
    }

    /// Whether global inventory slot `slot` of `session`'s player holds an item of its build bag:
    /// a block it can choose to place (`EquipItem`, `crate::world::game`).
    pub(crate) fn holds_block(&self, session: SessionId, slot: i64) -> bool {
        let Some((ContainerKind::Build, at)) = resolve_global(slot) else {
            return false;
        };
        self.registry
            .inventory(session)
            .and_then(|inventory| inventory.container(ContainerKind::Build)?.get(at))
            .is_some()
    }

    /// The equipment component's body (0x84) of `session`'s player whose chosen block is at
    /// global inventory slot `placeable` ([`HubEntry::equipment`]): its bar's bindings and its
    /// active class's gear. `None` when it is in no world or the builder fails, logged.
    pub(crate) fn equipment(
        &self,
        store: &mut Store,
        session: SessionId,
        placeable: Option<i64>,
    ) -> Option<Vec<u8>> {
        let profile = self.player_profile(store, session)?;
        self.entry.equipment(&profile, placeable)
    }

    /// Where `session`'s player stands in its world, feet in blocks.
    pub(crate) fn position_of(&self, session: SessionId) -> Option<[f32; 3]> {
        let world = self.registry.world_of(session)?;
        let player = self.registry.instance(world)?.player(session)?;
        Some(player.position.to_array())
    }

    /// The frame `session`'s world connection sends right after its `WORLD_TRANSFER`: in a delve's
    /// world everything its client holds told gone ([`Registry::depart`], gap-2-9 rule 8); empty
    /// in another world and for one not here. Its leave follows when the connection ends.
    pub(crate) fn depart(&mut self, session: SessionId) -> Vec<RawMessage> {
        if !self.members.contains_key(&session) {
            return Vec::new();
        }
        // The geode hub's entry spawns, a cave's Pell (`geode::travel`).
        let burst = geode::travel::drop_burst(self, session);
        let Ok(events) = self.registry.depart(session, Instant::now()) else {
            return Vec::new();
        };
        let frame = self.route(events, Some(session));
        let mut gone: Vec<RawMessage> = frame.into_iter().filter_map(Direct::build).collect();
        gone.extend(burst);
        gone
    }

    /// What goes before a world change's `WORLD_TRANSFER` to the kind `to` (its f4) in its frame,
    /// out of an adventure2 world (OBSERVED, notes/water/travel-entry.md sections 3 and 4): to
    /// another adventure world the own `Confirm` of the world's `time`, to the hub
    /// `SetLightingEnabled (on)` on each plot the player holds there; nothing elsewhere.
    pub(crate) fn depart_lead(
        &self,
        session: SessionId,
        to: Option<u32>,
        time: f64,
    ) -> Vec<RawMessage> {
        let world = self.registry.world_of(session);
        let Some(instance) = world.and_then(|world| self.registry.instance(world)) else {
            return Vec::new();
        };
        let adventure2 = (instance.adventure_ground()).is_some_and(|ground| {
            matches!(
                ground.recipe().realm,
                libretrv_world::worlds::Realm::Adventure2(_)
            )
        });
        let Some(player) = instance.player(session).filter(|_| adventure2) else {
            return Vec::new();
        };
        let kind = protocol::world_kind_number;
        if to.is_some() && to == kind(WorldKind::Adventure) {
            return vec![protocol::confirm_event(player.entity.0, time)];
        }
        if to.is_none() || to != kind(WorldKind::Hub) {
            return Vec::new();
        }
        (instance.plots())
            .filter(|plot| plot.owner == Some(player.account))
            .map(|plot| protocol::lighting_enabled(plot.id.0, true))
            .collect()
    }

    /// Takes a player out of its world (its connection ended). Saves happen as libretrv-world does
    /// them on leave; a failed write stays pending for the next flush.
    pub(crate) fn leave(&mut self, store: &mut Store, session: SessionId) {
        // Its trade ends first, on the partner's client before the leaver's entity and Escrow go,
        // and its offer is back in its bag before its rows are written (`trade`).
        let ended = self.registry.leave_posts(session, Instant::now());
        self.route(ended, None);
        self.keep_boosts(store, session, Instant::now());
        self.keep_bait(store, session, Instant::now());
        self.keep_rested(store, session, Instant::now());
        self.keep_flask(store, session);
        self.minigame_left(session);
        self.pvp_left(session);
        self.tether_gone(session);
        self.private_queue_left(session);
        self.delve_queue_left(session);
        let Some(mut member) = self.members.remove(&session) else {
            // One libretrv-world took in before its join stopped half-way (a panic) goes too.
            if let Ok(departure) = self.registry.leave(store, session) {
                self.route_joined(departure.events);
            }
            return;
        };
        self.by_entity.remove(&member.entity);
        self.hidden.remove(&member.entity.0);
        if let Some(world) = self.registry.world_of(session) {
            member.count_into(self.traffic.entry(world).or_default());
        }
        let was_hidden = member.seat == (Seat::Puppet { visible: false });
        let left = member.tally.as_mut().map(|tally| (member.account, tally));
        let now = Instant::now();
        let at = (now, self.registry.wall_ms(now));
        tally::write(store, left.into_iter().collect(), at);
        self.write_progress(store, Some(member.account));
        self.quests_at_leave(store, member.account, member.quests.take());
        self.keep_crafting_at_leave(store, session, member.account);
        match self.registry.leave(store, session) {
            Ok(departure) => {
                if let Err(error) = &departure.saved {
                    warn!(
                        account = %member.account,
                        %error,
                        "saving on leave failed; the next flush retries"
                    );
                }
                let events = departure
                    .events
                    .into_iter()
                    .filter(|outgoing| !was_hidden || self.is_puppet(outgoing.to))
                    .collect();
                // Its cornerstone's pick-up takes its upkeep entities away together.
                self.route_joined(events);
            }
            Err(error) => debug!(session = %session, %error, "leave of a player not in a world"),
        }
        if member.dropped > 0 {
            info!(
                account = %member.account,
                dropped = member.dropped,
                "movement updates or action relays for this player were dropped because its \
                 client stopped reading"
            );
        }
    }

    /// A movement tick (module docs).
    pub(crate) fn tick(&mut self, tick: Tick) {
        let Tick {
            session,
            position,
            velocity,
            time,
            excused,
            arrived,
            _slot,
        } = tick;
        let Some(mover) = self.members.get(&session).map(|member| member.entity) else {
            return;
        };
        let to = [position.x, position.y, position.z];
        if !self.check_move(session, to, time, arrived, excused) {
            return;
        }
        if velocity.is_none() {
            self.count_desync("velocity_implausible");
        }
        // MovementUpdate carries no facing (s1-gameplay-messages section 3.1): the one
        // `SetInput` gave ([`WorldHost::face`]).
        let rotation = self.current_rotation(session).unwrap_or_default();
        // A rider's block converters wear what it passes on the way from where it was
        // (`libretrv_world::attack`). The client predicts none of it (FACT, the exe has no
        // `Destroyer`), so trvd sends every damage and change.
        let moving = velocity.is_some_and(|velocity| velocity != [0.0; 3]);
        let riding = self
            .members
            .get(&session)
            .map(|member| member.converters.clone())
            .filter(|converters| moving && !converters.is_empty());
        let from = riding.as_ref().and_then(|_| {
            let world = self.registry.world_of(session)?;
            let player = self.registry.instance(world)?.player(session)?;
            Some((player.position, player.moved_at))
        });
        let events = match self.registry.move_player_at(
            session,
            position,
            rotation,
            velocity.unwrap_or_default(),
            arrived,
        ) {
            Ok(events) => events,
            Err(error) => {
                debug!(session = %session, %error, "movement refused by the world");
                self.count_desync("move_refused");
                return;
            }
        };
        let now = Instant::now();
        if let Some((converters, (from, moved_at))) = riding.zip(from) {
            let since = moved_at.map(|at| arrived.saturating_duration_since(at));
            let seconds = since.unwrap_or_default().as_secs_f32();
            let yaw = rotation.yaw;
            let tool = converter_tool(self.registry.content().data.tuning().wear.trample_power);
            for converter in converters {
                let reach = AttackReach::Converter {
                    converter,
                    from,
                    seconds,
                    yaw,
                };
                self.hit_by(session, reach, tool, now);
            }
        }
        self.tend_by_riding(session, position, rotation.yaw, arrived);
        self.minigame_moved(session, [position.x, position.y, position.z]);
        self.walked(session, [position.x, position.y, position.z]);
        let period = self.transform_period;
        let actual = [position.x, position.y, position.z];
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        // Where the others' clients have the player: its last transform carried along the
        // velocity they were told since.
        let told = member
            .told_velocity
            .map_or([0.0; 3], |bits| bits.map(f32::from_bits));
        let carried = member.carried.map(|(from, at)| {
            let dt = now.saturating_duration_since(at).as_secs_f32();
            [
                from[0] + told[0] * dt,
                from[1] + told[1] * dt,
                from[2] + told[2] * dt,
            ]
        });
        // A new velocity goes out as `SetVelocity`, as the official server's relay did, once it
        // is past the deadband: the others' clients move and animate the player by it (module
        // docs).
        let deadband = self.relaying.velocity_deadband;
        let sped = velocity.filter(|velocity| {
            let due = velocity_due(member.told_velocity, *velocity, deadband);
            if due {
                member.told_velocity = Some(velocity.map(f32::to_bits));
            }
            due
        });
        // The transform goes at the first update, at a stop and then every TRANSFORM_PERIOD, as
        // the official relay sent it, or at once when the player stands more than MAX_DRIFT from
        // where the others' clients have it; in between, they carry it along its velocity.
        let stopped = sped == Some([0.0; 3]);
        let moving = velocity.filter(|velocity| *velocity != [0.0; 3]);
        let drifted = carried.is_some_and(|carried| {
            let [dx, dy, dz] = [0, 1, 2].map(|i| actual[i] - carried[i]);
            (dx * dx + dy * dy + dz * dz).sqrt() > MAX_DRIFT
        });
        let due = stopped
            || drifted
            || member
                .transform_at
                .is_none_or(|at| now.saturating_duration_since(at) >= period);
        if due {
            member.transform_at = Some(now);
            member.carried = Some((actual, now));
        } else if let Some(carried) = carried {
            member.carried = Some((carried, now));
        }
        if drifted {
            self.count_desync("drift_snap");
        }
        // A turn, the newest yaw kept, goes out with the next transform, as S1's rotation-carrying
        // updates did (the others see the turn itself as `SetRotationLocal`).
        let turned = due
            && self.members.get_mut(&session).is_some_and(|member| {
                member.told_yaw.replace(rotation.yaw.to_bits()) != Some(rotation.yaw.to_bits())
            });
        // A moving player's velocity goes with every update without a deadband, as trvd relayed
        // it before; a stop goes once.
        let told = sped.or(deadband.is_none().then_some(moving).flatten());
        // A stop must not be missed: the others would see the player run on the spot.
        let delivery = if stopped {
            Delivery::Reliable
        } else {
            Delivery::Lossy
        };
        // The mover's own relay, built at its first update for every player in range.
        let mut relay: Option<Vec<RawMessage>> = None;
        // The movement relays this tick sent, counted on the mover ([`WorldHost::metrics`]).
        let mut relayed = 0;
        for outgoing in events {
            let WorldEvent::PlayerMoved {
                entity,
                position,
                rotation,
            } = outgoing.event
            else {
                // What else the move brought (what the mover sees of its adventure world,
                // `libretrv_world::explored`) goes as the encode table sends it.
                self.route(vec![outgoing], None);
                continue;
            };
            if entity != mover {
                // `outgoing.to` just came into range of `entity`: the encode table's row, and the
                // velocity the others were last told of it, while it moves.
                let to = outgoing.to;
                self.route(vec![outgoing], None);
                let moving = (self.by_entity.get(&entity))
                    .and_then(|session| self.members.get(session))
                    .and_then(|member| member.told_velocity)
                    .map(|bits| bits.map(f32::from_bits))
                    .filter(|velocity| *velocity != [0.0; 3]);
                if let Some(velocity) = moving
                    && self.shown_to(entity.0, to)
                {
                    let frame = vec![protocol::set_velocity(entity.0, velocity)];
                    self.deliver_frame(to, frame, Delivery::Lossy);
                    relayed += 1;
                }
                continue;
            }
            // The mover's own update relays its movement: the velocity told and, when due, its
            // transform with a turn, which libretrv-world does not keep.
            let relay = relay.get_or_insert_with(|| {
                let at = [position.x, position.y, position.z];
                let velocity_told = told.map(|told| protocol::set_velocity(mover.0, told));
                let transform = due.then(|| {
                    let yaw = turned.then_some(rotation.yaw);
                    protocol::transform_update(mover.0, at, velocity, yaw)
                });
                velocity_told.into_iter().chain(transform).collect()
            });
            if relay.is_empty() || !self.shown_to(mover.0, outgoing.to) {
                continue;
            }
            self.deliver_frame(outgoing.to, relay.clone(), delivery);
            relayed += 1;
        }
        if let Some(member) = self.members.get_mut(&session) {
            member.relayed += relayed;
        }
        // A protection switch's columns first, then streaming (the `mapdata` module's docs).
        self.send_resent(session);
        self.send_streamed(session);
    }

    /// `SetVelocity` of every other player of `world` shown to `session` that moves, as the
    /// others were last told: for a newcomer, after their arrivals (module docs).
    fn velocities_for(&self, session: SessionId, world: WorldId) -> Vec<RawMessage> {
        let Some(instance) = self.registry.instance(world) else {
            return Vec::new();
        };
        instance
            .players()
            .filter(|(other, _)| *other != session)
            .filter_map(|(other, _)| self.members.get(&other))
            .filter(|member| self.shown_to(member.entity.0, session))
            .filter_map(|member| {
                let velocity = member.told_velocity?.map(f32::from_bits);
                (velocity != [0.0; 3]).then(|| protocol::set_velocity(member.entity.0, velocity))
            })
            .collect()
    }

    /// Sets how map streaming paces the columns past a player's entry ([`StreamPacing`]).
    pub(crate) fn set_stream_pacing(&mut self, pacing: StreamPacing) {
        self.stream_pacing = pacing;
    }

    /// Sets how movement is relayed and the players' world events handed out ([`Relaying`]);
    /// players who join later get its lanes.
    pub(crate) fn set_relaying(&mut self, relaying: Relaying) {
        self.relaying = relaying;
    }

    /// Sets how often a moving player's transform goes to the others ([`TRANSFORM_PERIOD`]).
    #[cfg(test)]
    pub(crate) fn set_transform_period(&mut self, period: std::time::Duration) {
        self.transform_period = period;
    }

    /// The client of `session` has loaded its world (its first `MovementUpdate`,
    /// `crate::sessions::Session::set_loaded`): mobs may fight its player from now on
    /// (`libretrv_world::Registry::client_loaded`), and its objectives of the world's kind move
    /// (`golden_thread`).
    pub(crate) fn client_loaded(&mut self, store: &mut Store, session: SessionId) {
        match self.registry.client_loaded(session) {
            Ok(true) => {
                debug!(session = %session, "the player is in play: its client has loaded");
                self.minigame_joined(session);
                self.pvp_joined(session);
                self.quests_done_at_load(session);
                self.garden_records_told(session);
                self.welcome_loaded(store, session);
            }
            Ok(false) => {}
            Err(error) => trace!(session = %session, %error, "loaded, but in no world"),
        }
        self.world_entered(session);
        self.tell_stores(session);
        self.tell_givers(session);
        self.gate_entry(session);
        self.club_hq_entered(session);
    }

    /// A player's facing from its `SetInput` ([`super::actions`]), each new one at once: kept by
    /// libretrv-world, so its hits, its next movement update and its arrival elsewhere carry it. The
    /// others see the turn as `SetRotationLocal`, at most every quarter second, so the events of
    /// the turn itself are not sent.
    pub(crate) fn face(&mut self, session: SessionId, yaw: f32) {
        if !yaw.is_finite() {
            return;
        }
        let pitch = self
            .current_rotation(session)
            .map_or(0.0, |rotation| rotation.pitch);
        if let Err(error) = self.registry.set_facing(session, Rotation::new(yaw, pitch)) {
            trace!(session = %session, %error, "facing not kept");
        }
    }

    /// Moves `walker` on by `seconds` over the blocks of `session`'s world, as the client moves a
    /// player there ([`crate::world::walker`]): through the cells the world shows its players, in
    /// the variant its protection switch puts in force ([`libretrv_world::Instance::blocks`]). `None`
    /// when the session is in no world.
    pub(crate) fn walk(&self, session: SessionId, walker: Walker, seconds: f32) -> Option<Walker> {
        let world = self.registry.world_of(session)?;
        let instance = self.registry.instance(world)?;
        let mut walker = walker;
        walker.advance(seconds, &instance.blocks());
        Some(walker)
    }

    /// Where `session`'s player stands once the world has moved it from `feet`, as a blink, a
    /// grapple's pull or a leap's flight recorded it: a puppet's own move after its Blink, and its
    /// ride of the pull or the flight. `None` when the world kept it at `feet`, as a refused blink
    /// does, or it is in no world.
    pub(crate) fn moved_to(&self, session: SessionId, feet: [f32; 3]) -> Option<[f32; 3]> {
        let world = self.registry.world_of(session)?;
        let at = self.registry.instance(world)?.player(session)?.position;
        let at = [at.x, at.y, at.z];
        (at != feet).then_some(at)
    }

    /// The ability bar of `session`'s player as the others' entity of it names it, the locked
    /// items too but no gem swaps ([`HubEntry::ability_bar`]): trvd's tests.
    #[cfg(test)]
    pub(crate) fn ability_bar(&self, session: SessionId) -> Option<Vec<(String, u64)>> {
        let world = self.registry.world_of(session)?;
        let view = self.registry.instance(world)?.player(session)?;
        let class = self.classes.wire(view.class)?;
        let level = self.level(session);
        Some(
            self.entry
                .ability_bar_at(class, level, &self.own_ids(view.entity)),
        )
    }

    /// The items of `session`'s player's bar its level has unlocked, the collectables it chose
    /// among them, each ability's prefab path and the entity id it has
    /// ([`HubEntry::usable_bar_at`]): what it may begin and wear, and what a puppet uses and shows
    /// to the others as a client's are relayed (`BeginInteraction` with that id,
    /// [`crate::world::actions`]); a cave explorer's without the items at the slot types its 0x14
    /// f7 locks ([`WorldHost::stripped`]). `None` when it is in no world or its class has no wire
    /// number.
    pub(crate) fn usable_bar(&self, session: SessionId) -> Option<Vec<(String, u64)>> {
        let world = self.registry.world_of(session)?;
        let view = self.registry.instance(world)?.player(session)?;
        let class = self.classes.wire(view.class)?;
        let level = self.level(session);
        let (swaps, tiers) = (self.swap_ins(session), self.engine_class(session));
        let choices = self.members.get(&session).map(|member| {
            PlayerProfile::new(String::new(), class, [0.0; 3])
                .with_selected(member.selected.clone())
                .with_emblems(member.emblems.clone())
                .with_collected(member.collected.clone())
                .with_subclasses(self.wire_subclasses(session))
        });
        let ids = self.own_ids(view.entity);
        let players = self.entry.players();
        let bar = players.usable_bar_typed(class, level, choices.as_ref(), &swaps, tiers, &ids);
        // A cave explorer's locked slot types are off (`WorldHost::stripped`).
        let shut = self.stripped(session).map_or(&[][..], |(locked, _)| locked);
        let open = |slot_type: Option<usize>| {
            let slot_type = slot_type.and_then(|t| i64::try_from(t).ok());
            !slot_type.is_some_and(|t| shut.contains(&t))
        };
        let bar = bar.into_iter().filter(|(_, _, slot_type)| open(*slot_type));
        Some(bar.map(|(path, id, _)| (path, id)).collect())
    }

    /// The slot type at which `session`'s player's usable bar binds `path`
    /// ([`crate::world::content::PlayerBuilder::usable_slot_type`]): an Other's
    /// ([`AbilityInput::Other`]), `None` off the bar or at 0 or below (FACT `FUN_140654f20`).
    pub(crate) fn bar_slot_type(&self, session: SessionId, path: &str) -> Option<i64> {
        let world = self.registry.world_of(session)?;
        let view = self.registry.instance(world)?.player(session)?;
        let class = self.classes.wire(view.class)?;
        let (swaps, tiers) = (self.swap_ins(session), self.engine_class(session));
        let level = self.level(session);
        let players = self.entry.players();
        let slot = players.usable_slot_type(class, level, &swaps, tiers, path)?;
        (slot > 0).then_some(slot)
    }

    /// Whether `session`'s player's active class is one the engine runs
    /// ([`actions::ENGINE_CLASSES`]): false with no world, no player view or an unknown class.
    fn engine_class(&self, session: SessionId) -> bool {
        self.engine_class_key(session).is_some()
    }

    /// The file stem of `session`'s player's active class when the engine runs it
    /// ([`WorldHost::engine_class`]).
    fn engine_class_key(&self, session: SessionId) -> Option<String> {
        self.registry
            .world_of(session)
            .and_then(|world| self.registry.instance(world)?.player(session))
            .and_then(|view| self.registry.content().classes.get(view.class))
            .filter(|class| actions::ENGINE_CLASSES.contains(&class.key.as_str()))
            .map(|class| class.key.clone())
    }

    /// What `session`'s player's pickers play with `kept` their last, as the worn 0x224s write it
    /// on the authority (FACT `FUN_1406cc050`), for a class the engine runs alone: each picker of
    /// its active class plays the variant its bound weapon lists; with no weapon or no match it
    /// plays what it played, at first its prefab's, as a bare picker of the class's list does.
    /// Another class's stay for its return.
    fn picks_now(
        &self,
        session: SessionId,
        kept: BTreeMap<String, Pick>,
    ) -> BTreeMap<String, Pick> {
        let mut picks = kept;
        let content = self.registry.content();
        let class = self
            .registry
            .world_of(session)
            .and_then(|world| self.registry.instance(world)?.player(session))
            .map(|view| view.class);
        let active = class.and_then(|class| self.classes.wire(class));
        let stem = class.and_then(|class| content.classes.get(class));
        let (Some(active), Some(stem), true) = (active, stem, self.engine_class(session)) else {
            return picks;
        };
        let listed: BTreeSet<&str> = content.abilities.class_abilities(&stem.key).collect();
        for (path, picker) in content.abilities.pickers() {
            let rule = match &picker.rule {
                Some(rule) if rule.class == active => Some(rule),
                None if listed.contains(path) => None,
                _ => continue,
            };
            let default = picker.default;
            let pick = picks.entry(path.to_owned()).or_insert(Pick {
                slot: default,
                default,
            });
            let Some(rule) = rule else {
                continue;
            };
            let bound = self.registry.bound_item_type(session, rule.weapon_slot);
            if let Some(variant) = bound.and_then(|item_type| rule.variant(item_type)) {
                pick.slot = variant;
            }
        }
        picks
    }

    /// Keeps what `session`'s player's pickers play now ([`WorldHost::picks_now`]); when that
    /// changed, what they played.
    fn repick(&mut self, session: SessionId) -> Option<BTreeMap<String, Pick>> {
        let kept = self.members.get(&session)?.picks.clone();
        let picks = self.picks_now(session, kept.clone());
        let same = picks == kept;
        self.members.get_mut(&session)?.picks = picks;
        (!same).then_some(kept)
    }

    /// The weapon that chose `session`'s player's picked use: its slot and the entity there.
    fn picked_weapon(&self, session: SessionId) -> Option<(i64, EntityId)> {
        let slot = self.members.get(&session)?.picked?.weapon_slot?;
        Some((slot, self.registry.bound_item_id(session, slot)?))
    }

    /// After an equip: when `weapon`, what chose the picked use before it, came off, the use is
    /// cancelled, even for a swap of the same type (FACT `FUN_1406cc330` takes the removed
    /// weapon's variant; an equip on a filled slot unequips first, INFERRED).
    fn follow_weapon(
        &mut self,
        store: &mut Store,
        session: SessionId,
        weapon: Option<(i64, EntityId)>,
    ) {
        let held = |(slot, held)| self.registry.bound_item_id(session, slot) == Some(held);
        if weapon.is_some_and(|weapon| !held(weapon)) {
            self.cancel_picked(store, session, Instant::now());
        }
    }

    /// The item on `session`'s player's bar that the picker `path` plays, by its slot type, so
    /// that a swap fits, or, a fuel picker there or begun itself, its tier
    /// ([`WorldHost::fuel_reached`]): its path, id and the slot type played.
    pub(crate) fn picked_item(&self, session: SessionId, path: &str) -> Option<(String, u64, i64)> {
        let abilities = &self.registry.content().abilities;
        let slot_of = |path: &str| abilities.get(path).and_then(|use_| use_.slot_type);
        let picks = self.shown_picks(session);
        let shown = picks.get(&prefab_key(path)).map(|pick| pick.slot);
        let slot = shown.or_else(|| slot_of(path).filter(|_| self.fuel_pick(path).is_some()))?;
        let bar = self.usable_bar(session)?;
        let (held, id) = bar.iter().find(|(held, _)| slot_of(held) == Some(slot))?;
        if self.fuel_pick(held).is_none() {
            return Some((held.clone(), *id, slot));
        }
        let tier = self.fuel_reached(session, held).pop()?;
        let (_, id) = bar.into_iter().find(|(item, _)| *item == tier)?;
        Some((tier, id, slot))
    }

    /// The fuel picker at `path`, when it is one.
    fn fuel_pick(&self, path: &str) -> Option<&libretrv_content::tables::FuelPick> {
        self.registry.content().abilities.get(path)?.fuel_pick()
    }

    /// The tiers of the fuel picker `path` that `session`'s player's stored pool reaches, the last
    /// its pick ([`libretrv_content::tables::FuelPick::reached`]).
    fn fuel_reached(&self, session: SessionId, path: &str) -> Vec<String> {
        let Some(pick) = self.fuel_pick(path) else {
            return Vec::new();
        };
        let pools = self.registry.fuel(session);
        let pool = pools.iter().find(|(kind, _)| *kind == pick.kind);
        let amount = pool.map_or(0.0, |(_, pool)| pool.amount);
        pick.reached(amount).map(str::to_owned).collect()
    }

    /// The fuel picker of slot type `slot` on `session`'s player's bar.
    fn fuel_picker_at(&self, session: SessionId, slot: i64) -> Option<String> {
        let abilities = &self.registry.content().abilities;
        let at = |held: &String| abilities.get(held).and_then(|use_| use_.slot_type) == Some(slot);
        let bar = self.usable_bar(session)?.into_iter().map(|(held, _)| held);
        bar.filter(at).find(|held| self.fuel_pick(held).is_some())
    }

    /// Whether the begin of `item`, the picker `path`, plays an item the game connection swings:
    /// a melee one the engine calls ready, whether while held ([`actions::picked_held`]), and how
    /// its swings fall ([`WorldHost::swing_plan`]). `None` for anything else, which the inbox's
    /// begin settles ([`WorldHost::picked_begin`]).
    pub(crate) fn picked_swings(
        &mut self,
        session: SessionId,
        item: i64,
        path: &[u8],
        now: Instant,
    ) -> Option<PickedSwings> {
        let path = std::str::from_utf8(path).ok()?;
        // The id's eight bytes as they are.
        if !self.on_bar(session, item as u64, path) {
            return None;
        }
        let (picked, ..) = self.picked_item(session, path)?;
        let content = Arc::clone(self.registry.content());
        let played = content.abilities.get(&picked)?;
        let melee = matches!(played.kind, UseKind::Melee(_));
        let held = actions::picked_held(content.abilities.get(path)?, played);
        (melee && content.abilities.engine_ready(&picked)).then(|| PickedSwings {
            plan: self.swing_plan(session, picked.as_bytes(), now),
            path: picked.into_bytes().into(),
            held,
        })
    }

    /// The input the begin of `item`, the picker `path`, makes: the item it plays, under that
    /// item's id and path ([`AbilityInput::Picked`]), a melee one's swings run by the game
    /// connection ([`WorldHost::picked_swings`]). `None`, which cancels it, when the picker is not
    /// on the bar, it plays an item the engine cannot run, or a shooter, a charged shooter or a
    /// channel with no weapon (FACT `FUN_14078d4f0`, `FUN_1406420b0`, `FUN_1406d82b0`, for a picked
    /// one alone: the client refuses first; a bomb or a swing runs on the last pick, INFERRED), a
    /// bare picker's in 0x84 slot 0.
    fn picked_begin(
        &mut self,
        session: SessionId,
        item: u64,
        counter: i64,
        path: &str,
    ) -> Option<AbilityInput> {
        if !self.on_bar(session, item, path) {
            return None;
        }
        let content = Arc::clone(self.registry.content());
        let picker = content.abilities.picker(path);
        let (picked, id, slot) = self.picked_item(session, path)?;
        let ability = content.abilities.get(&picked)?;
        let weapon = picker.map_or(Picker::BARE_WEAPON_SLOT, Picker::weapon_slot);
        let armed = self.registry.bound_item_type(session, weapon).is_some();
        let fuel = self.fuel_picker_at(session, slot);
        let melee = matches!(ability.kind, UseKind::Melee(_));
        if !content.abilities.engine_ready(&picked)
            || !engine_begins(ability)
            || (matches!(
                ability.kind,
                UseKind::Shooter(_)
                    | UseKind::Fan(_)
                    | UseKind::Multishot(_)
                    | UseKind::Charged(_)
                    | UseKind::Channel(_)
            ) && !armed)
        {
            return None;
        }
        let member = self.members.get_mut(&session)?;
        member.picked = Some(PickedUse {
            counter,
            item: id,
            slot,
            weapon_slot: picker.and_then(|picker| Some(picker.rule.as_ref()?.weapon_slot)),
            melee,
            charged: matches!(ability.kind, UseKind::Charged(_)),
        });
        Some(AbilityInput::Picked {
            item: id,
            counter,
            path: picked,
            hit: ShotHit::Full,
            picker: PickedBy {
                item,
                path: prefab_key(path),
                fuel,
            },
        })
    }

    /// Takes back `session`'s player's picked use, if it still runs: the engine cancels it (FACT
    /// `FUN_1408cd4a0`: cancel, and `CancelInteractionRPC` to all), and any swings stop.
    fn cancel_picked(&mut self, store: &mut Store, session: SessionId, at: Instant) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let Some(PickedUse { counter, melee, .. }) = member.picked.take() else {
            return;
        };
        if melee {
            member.inbox.stop_swings(counter);
        }
        let events = self
            .registry
            .ability_input(session, AbilityInput::Cancel { counter }, at);
        self.route_engine(store, events, at);
    }

    /// `session`'s player's swings and strike of the use `counter`, which the engine cancelled,
    /// stop, a pick's or a bare melee's.
    fn stop_cancelled_swings(&mut self, session: SessionId, player: EntityId, counter: i64) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        if member.entity == player {
            member
                .picked
                .take_if(|picked| picked.melee && picked.counter == counter);
            member.inbox.stop_swings(counter);
        }
    }

    /// The class abilities that `session`'s player's socketed gems and held effects swap
    /// ([`Registry::swaps`]), each by its prefab key to the item that takes its bar slot, with that
    /// item's slot type ([`PlayerProfile::swaps`]): for a class in [`actions::ENGINE_CLASSES`]
    /// alone, every other keeping its bar, and none whose item the
    /// engine cannot run, which stays off the bar until it can.
    fn swap_ins(&self, session: SessionId) -> BTreeMap<String, Equippable> {
        // A cave explorer's gems are off (FACT `FUN_140670a60`; OBSERVED entry.md §7.6: slot 0
        // basic_attack, not the gem's basic_attack_fast).
        if !self.engine_class(session) || self.stripped(session).is_some() {
            return BTreeMap::new();
        }
        let abilities = &self.registry.content().abilities;
        let swaps = self.registry.swaps(session).into_iter();
        let swaps = swaps
            .filter(|swap| abilities.engine_ready(&swap.to))
            .filter_map(|swap| {
                let ability = abilities.get(&swap.to)?;
                let to = Equippable {
                    slot_type: ability.slot_type.and_then(|t| usize::try_from(t).ok()),
                    path: swap.to,
                };
                Some((swap.from, to))
            });
        swaps.collect()
    }

    /// The items `session`'s player wears ([`Registry::wear`]): those of its bar
    /// ([`WorldHost::usable_bar`]), then its socketed class gems ([`Registry::class_gems`]),
    /// whose use is a 0x12A, or a 0x6C or a drinkable flask's 0x10E with one beside it, or a 0x9A
    /// the engine can run (a vial, an emblem or the chosen ally by each ready effect of its list,
    /// `libretrv_world::flask::in_flask`, [`libretrv_content::tables::AbilityUses::ally`]) and the
    /// equipment whose list its wearer wears ([`Registry::gear_worn`]), each by its id and path,
    /// then the class's own f30
    /// ([`CLASS_WORN`]), then its held progression upgrades
    /// (`progression`), then its primary club's fixture effects (`club_fixtures`), for a class in
    /// [`actions::ENGINE_CLASSES`], with its equipped food's 0x12A ([`Registry::class_food`]);
    /// none otherwise. A cave explorer goes without its bar's locked items, its gems, its
    /// equipment and its class's own ([`WorldHost::stripped`]).
    fn worn(&self, session: SessionId) -> Vec<(u64, String)> {
        let Some(class) = self.engine_class_key(session) else {
            return Vec::new();
        };
        let abilities = &self.registry.content().abilities;
        // A flask by its use alone, a flask, an emblem or an ally by each effect of its list
        // (`libretrv_world::flask`, `libretrv_world::allies`).
        let wears = |path: &str| {
            (abilities.engine_ready(path)
                || abilities.drinkable(path)
                || libretrv_world::flask::in_flask(abilities, path)
                || abilities.ally(path)
                || abilities.gear(path))
                && abilities.get(path).is_some_and(|ability| {
                    ability.worn_effects().is_some() || ability.familiar.is_some()
                })
        };
        // A cave explorer goes without its stripped sources (`WorldHost::stripped`; OBSERVED
        // entry.md §7.5: no class, subclass, equipment or gem effect in a cave's 0x102).
        let strip = self.stripped(session).map_or(&[][..], |(_, strip)| strip);
        let kept = |source| !strip.contains(&source);
        let bar = self.usable_bar(session).unwrap_or_default().into_iter();
        let gems = kept(Stripped::Gems).then(|| self.registry.class_gems(session));
        let gems = gems.into_iter().flatten();
        let gear = kept(Stripped::Equipment).then(|| self.registry.gear_worn(session));
        let gear = gear.into_iter().flatten();
        let class = kept(Stripped::Class).then_some((CLASS_WORN, class));
        let eats = |path: &str| {
            abilities
                .get(path)
                .is_some_and(|a| a.worn_effects().is_some())
        };
        let food = self.registry.class_food(session);
        bar.map(|(path, id)| (id, path))
            .chain(gems)
            .chain(gear)
            .filter(|(_, path)| wears(path))
            .chain(food.filter(|(_, path)| eats(path)))
            .chain(class)
            .chain(self.progression_worn(session))
            .chain(self.fixture_worn(session))
            .collect()
    }

    /// The paths of the items on `session`'s player's bar, for a class in
    /// [`actions::ENGINE_CLASSES`]; none otherwise ([`Registry::wear`]).
    fn bar(&self, session: SessionId) -> Vec<String> {
        if !self.engine_class(session) {
            return Vec::new();
        }
        let bar = self.usable_bar(session).unwrap_or_default().into_iter();
        bar.map(|(path, _)| path).collect()
    }

    /// The world clock's seconds at `at` in `session`'s player's world, as its clients' clocks
    /// read them ([`Join::clock`]): an effect's start, a bullet's spawn; 0 for a world no client
    /// joined, which no client is shown anything of.
    pub(crate) fn world_time_at(&self, session: SessionId, at: Instant) -> f64 {
        self.registry
            .world_of(session)
            .and_then(|world| self.clocks.get(&world))
            .map_or(0.0, |clock| clock.at(at))
    }

    /// `session`'s player's progress in its classes, by wire number (libretrv_world::progress);
    /// empty when it is in no world.
    pub(crate) fn wire_progress(&self, session: SessionId) -> BTreeMap<i64, Progress> {
        self.registry
            .player_progress(session)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(class, progress)| Some((self.classes.wire(class)?, progress)))
            .collect()
    }

    /// The level of `session`'s player's active class, as the builder lays out its abilities; the
    /// start level when it is in no world.
    pub(crate) fn level(&self, session: SessionId) -> u64 {
        let class = self
            .registry
            .world_of(session)
            .and_then(|world| self.registry.instance(world)?.player(session))
            .map(|view| view.class);
        let progress = class
            .and_then(|class| self.registry.player_progress(session)?.get(&class).copied())
            .unwrap_or_default();
        u64::from(progress.level)
    }

    /// The progress the store holds of `account`'s classes ([`libretrv_store::Character`], whose
    /// class ids are wire numbers), as libretrv-world's classes; a class the numbering lacks is left
    /// out, and a store that cannot be read gives none, logged. The progress waiting for the store
    /// is written first, and what still waits goes over what was read.
    fn stored_progress(
        &mut self,
        store: &mut Store,
        account: AccountId,
    ) -> BTreeMap<ClassId, Progress> {
        self.write_progress(store, Some(account));
        let mut progress = self.read_progress(store, account);
        let waiting: Vec<u32> = self.pending_classes(account).collect();
        for wire in waiting {
            if let Some(class) = self.classes.class(i64::from(wire)) {
                progress.insert(class, self.progress_due[&(account, wire)]);
            }
        }
        progress
    }

    /// The progress the store holds of `account`'s classes ([`WorldHost::stored_progress`]).
    fn read_progress(&self, store: &mut Store, account: AccountId) -> BTreeMap<ClassId, Progress> {
        match store.profile().load(account) {
            Ok(profile) => profile
                .characters
                .iter()
                .filter_map(|row| {
                    let class = self.classes.class(i64::from(row.value.class_id))?;
                    Some((
                        class,
                        Progress::stored(
                            i64::from(row.value.level),
                            row.value.xp,
                            i64::from(row.value.prestige),
                        ),
                    ))
                })
                .collect(),
            Err(error) => {
                warn!(
                    account = %account,
                    %error,
                    "the class levels could not be read; every class starts at level 1"
                );
                BTreeMap::new()
            }
        }
    }

    /// Keeps `progress` of the class of wire number `wire` for `account` in the store, its Paragon
    /// levels as the row's prestige and its gear as it was; a failed write is logged.
    fn store_progress(
        &mut self,
        store: &mut Store,
        account: AccountId,
        wire: i64,
        progress: Progress,
    ) {
        self.progress_later(account, wire, progress);
        self.write_progress(store, Some(account));
    }

    /// [`WorldHost::store_progress`] at the next [`WorldHost::write_progress`]: a member's
    /// progress, which libretrv-world holds meanwhile.
    fn progress_later(&mut self, account: AccountId, wire: i64, progress: Progress) {
        if let Ok(class_id) = u32::try_from(wire) {
            self.progress_due.insert((account, class_id), progress);
        }
    }

    /// Writes the progress waiting for the store, of every account or of `account`'s alone, in
    /// one transaction; a failed write is logged and the progress waits for the next.
    pub(crate) fn write_progress(&mut self, store: &mut Store, account: Option<AccountId>) {
        let due: Vec<(AccountId, u32, u32, i64, u32)> = (self.progress_due.iter())
            .filter(|((owner, _), _)| account.is_none_or(|only| *owner == only))
            .map(|(&(owner, class), p)| (owner, class, p.level, i64::from(p.xp), p.paragon))
            .collect();
        if due.is_empty() {
            return;
        }
        match store.profile().upsert_progress_local(&due) {
            Ok(()) => {
                for (owner, class, ..) in due {
                    self.progress_due.remove(&(owner, class));
                }
            }
            Err(error) => {
                warn!(%error, "the classes' progress could not be stored; it is tried again")
            }
        }
    }

    /// Who hears `session`'s player speak ([`Listeners`]): the name the others know it by and
    /// the accounts of the game clients of its world that are shown it, itself left out (none for
    /// a hidden puppet). `None` when it is in no world.
    pub(crate) fn listeners(&self, session: SessionId) -> Option<Listeners> {
        let world = self.registry.world_of(session)?;
        let instance = self.registry.instance(world)?;
        let view = instance.player(session)?;
        let name = self
            .members
            .get(&session)
            .and_then(|member| member.shown_name.clone())
            .or(view.name)
            .unwrap_or_default();
        let accounts = instance
            .players()
            .map(|(other, _)| other)
            .filter(|other| *other != session && self.shown_to(view.entity.0, *other))
            .filter_map(|other| self.members.get(&other))
            .filter(|member| member.seat == Seat::Client)
            .map(|member| member.account)
            .collect();
        Some(Listeners { name, accounts })
    }

    /// The entity of the player of `session`'s world, itself left out, that is shown under `name`
    /// (a puppet's `puppet.add` name, else its display name), matched without regard to case; a
    /// refusal, which does not repeat the name, when none or more than one is.
    pub(crate) fn player_named(&self, session: SessionId, name: &str) -> Result<u64, String> {
        let world = self
            .registry
            .world_of(session)
            .ok_or_else(|| "the puppet is not in a world".to_owned())?;
        let instance = self
            .registry
            .instance(world)
            .ok_or_else(|| "the puppet is not in a world".to_owned())?;
        let wanted = name.to_lowercase();
        let named: Vec<u64> = instance
            .players()
            .filter(|(other, _)| *other != session)
            .filter(|(other, view)| {
                self.members
                    .get(other)
                    .and_then(|member| member.shown_name.clone())
                    .or_else(|| view.name.clone())
                    .is_some_and(|shown| shown.to_lowercase() == wanted)
            })
            .map(|(_, view)| view.entity.0)
            .collect();
        match named[..] {
            [entity] => Ok(entity),
            [] => Err("no player of its world has that name".to_owned()),
            _ => Err(format!(
                "{} players of its world have that name; name one by its entity id",
                named.len()
            )),
        }
    }

    /// Switches the player's class to the one wire number `wire` names (through
    /// [`ClassNumbering`]): libretrv-world stores it and the others are told as of every class change
    /// ([`WorldHost::class_change`]). The switch reports the ids the player's own entity has from
    /// now on ([`ClassSwitch::ids`]), for the switcher's own update (`crate::world::game`).
    pub(crate) fn switch_class(
        &mut self,
        store: &mut Store,
        session: SessionId,
        wire: i64,
    ) -> Result<ClassSwitch, ClassRefusal> {
        if !self.members.contains_key(&session) {
            return Err(ClassRefusal::NotInWorld);
        }
        let class = self
            .classes
            .class(wire)
            .ok_or(ClassRefusal::UnknownNumber(wire))?;
        self.switch_to(store, session, class, wire, &InventoryUpdate::default())
    }

    /// A `SetClass` (`crate::world::game`): the switch ([`WorldHost::switch_class`]), then its
    /// reply ([`protocol::class_switch_reply`]) with the switcher's own update
    /// ([`ClassSwitch::own_update`]) in its world outbox, behind what the switch sent before them:
    /// a conveyance form's end, the fuel resets. Sent on the connection at once, they overtook
    /// those, and the client met the form's end, the old class's look and item, after the switch,
    /// and crashed (the owner's Dreadnought Mk IV, 2026-12-06; INFERRED the use of a freed item,
    /// docs/research/client-crashes.md sections 2 and 6).
    pub(crate) fn set_class(
        &mut self,
        store: &mut Store,
        session: SessionId,
        wire: i64,
    ) -> Result<ClassSwitch, ClassRefusal> {
        let switch = self.switch_class(store, session, wire)?;
        let mut reply = protocol::class_switch_reply(switch.ids.entity, wire, switch.subclass);
        reply.extend(switch.own_update());
        self.send_own(session, vec![reply]);
        Ok(switch)
    }

    /// Hands `frames`, an answer to `session`'s player, to its world outbox behind what is queued
    /// there ([`WorldHost::set_class`]).
    pub(crate) fn send_own(&mut self, session: SessionId, frames: Vec<Vec<RawMessage>>) {
        for frame in frames {
            self.deliver_frame(session, frame, Delivery::Reliable);
        }
    }

    /// A class given free, as a puppet's switch to a class it lacks gives it (the store's
    /// purchase takes its price, [`WorldHost::buy_class`]): the class of file stem `key` is granted
    /// to the player of `session` with its starter weapon in its empty weapon slot
    /// ([`Registry::grant_class`]) and made active, the others told and the ids reported as for a
    /// switch ([`WorldHost::switch_class`]), the weapon's slot in the switch's own update. `None`
    /// when the player owned the class already: nothing changes.
    pub(crate) fn purchase_class(
        &mut self,
        store: &mut Store,
        session: SessionId,
        key: &str,
    ) -> Result<Option<ClassSwitch>, ClassRefusal> {
        if !self.members.contains_key(&session) {
            return Err(ClassRefusal::NotInWorld);
        }
        let class = self
            .registry
            .content()
            .classes
            .by_key(key)
            .map(|entry| entry.id)
            .ok_or(ClassRefusal::UnknownKey)?;
        let wire = self.classes.wire(class).ok_or(ClassRefusal::UnknownKey)?;
        let weapon = self.starter_weapon(class);
        let granted = self
            .registry
            .grant_class(store, session, class, weapon.as_slice())?;
        let Some(granted) = granted else {
            return Ok(None);
        };
        // The weapon goes in the switch's update, not in an update of its own.
        self.switch_to(store, session, class, wire, &granted.update)
            .map(Some)
    }

    /// The starter weapon of `class` at its class inventory slot
    /// ([`crate::world::content::PlayerBuilder::starter_weapon`]), which comes with the class's
    /// grant ([`Registry::grant_class`]).
    fn starter_weapon(&self, class: ClassId) -> Option<(ContainerKind, usize, ItemStack)> {
        let wire = self.classes.wire(class)?;
        self.entry.players().starter_weapon(wire)
    }

    /// Makes `class` (wire number `wire`) the class of `session`'s player in libretrv-world and tells
    /// the others. When the class changes, it changes the player in place, as a level up does
    /// ([`HubEntry::changes`]): the items the new class replaces on the bar, its class abilities,
    /// get fresh ids from the counter ([`HubEntry::renewed_roles`]), and every item that stays
    /// (the generic abilities, the collectables) keeps its slot and its id, as the official
    /// switch kept the generic abilities (OBSERVED, every switch of the goldens). A client
    /// destroys the item a new one replaces, and the real client crashed on a freed listener
    /// after a switch that renewed every item (docs/research/client-crashes.md section 6). The
    /// others get the same changes as their view of them, the switcher its own in
    /// [`ClassSwitch::own`]. When the class changed, the owner also gets the switch's cooldowns
    /// ([`Registry::switch_cooldowns`]), and every player the change of its worn items' effects
    /// ([`Registry::wear`]) with the new bar's ids. An attached familiar goes and comes in the
    /// frame of the fuel resets, before the update ([`Registry::switch_familiar`]). The slots of
    /// `granted`, a new class's starter items, go in the update of a switch that changed the
    /// class, as the game's `SetClass` grants them before it loads the equipment (components.md
    /// 0x14, FACT `FUN_1406469c0`).
    fn switch_to(
        &mut self,
        store: &mut Store,
        session: SessionId,
        class: ClassId,
        wire: i64,
        granted: &InventoryUpdate,
    ) -> Result<ClassSwitch, ClassRefusal> {
        let entity = self
            .members
            .get(&session)
            .map(|member| member.entity)
            .ok_or(ClassRefusal::NotInWorld)?;
        // libretrv-world tells nobody of a switch when the player is alone, so the class it had
        // tells whether this one is new.
        let had = self
            .registry
            .world_of(session)
            .and_then(|world| self.registry.instance(world)?.player(session))
            .map(|view| view.class);
        // A conveyance form ends with the class it was on (`forms`).
        if had != Some(class) {
            self.end_form(store, session);
        }
        let before = self.player_profile(store, session);
        let before_ids = self.own_ids(entity);
        // A trial's first play brings the class's starter weapon, as a grant does.
        let starter = self.starter_weapon(class);
        let (events, started) =
            (self.registry).switch_class_starting(store, session, class, starter.as_slice())?;
        let mut granted = granted.clone();
        granted.merge(started);
        self.keep_trial(session, class, wire);
        // Its fuel resets go before its update, as in the official switch frame, where both share
        // one frame (OBSERVED); the separate frame is ours. An attached
        // familiar goes or comes after them in that frame (OBSERVED).
        let (fuel, events) = events.into_iter().partition(|out| {
            matches!(
                out.event,
                WorldEvent::FuelChanged { .. } | WorldEvent::FuelDropped { .. }
            )
        });
        self.end_pass();
        self.pass = Some(BTreeMap::new());
        self.route(fuel, None);
        let worn = self.worn(session);
        let familiar = self
            .registry
            .switch_familiar(session, &worn, Instant::now());
        self.route(familiar, None);
        self.end_pass();
        let changed = had != Some(class);
        // A class switch takes the player out of the Public Delve Queue (`delves::public`).
        if changed {
            self.delve_class_changed(session);
        }
        let mut own = Vec::new();
        self.repick(session);
        // Its interaction goes with the class; swings the connection runs go too.
        if let Some(member) = self.members.get_mut(&session)
            && let Some(PickedUse {
                counter,
                melee: true,
                ..
            }) = member.picked.take()
        {
            member.inbox.stop_swings(counter);
        }
        let after = self.player_profile(store, session);
        let swaps = after.as_ref().map(|after| after.swaps.clone());
        let subclass = after.as_ref().map_or(-1, |after| after.subclass_of(wire));
        // The switch's update tells its pickers whole; the swaps it ended cancel nothing more.
        let (held, form) = (self.held_swaps(session), self.registry.polymorph(session));
        if let Some(member) = self.members.get_mut(&session) {
            (member.slot_swaps, member.form) = (held, form);
        }
        let mut others = Vec::new();
        match (changed, before, after) {
            (true, Some(before), Some(after)) => {
                let renewed = self.entry.renewed_roles(&before, &after);
                self.renew(session, renewed);
                let changes = self
                    .entry
                    .changes(&before, &before_ids, &after, &self.own_ids(entity))
                    .unwrap_or_default();
                (own, others) = (changes.own, changes.others);
            }
            // From a class without a wire number, which no profile shows: the class's items
            // rebuilt whole, every one with a fresh id.
            (true, None, Some(after)) => {
                self.renew(session, 0..self.entry.embedded_entities());
                let ids = self.own_ids(entity);
                own = self.entry.class_switch(&after, &ids).unwrap_or_default();
                others = self
                    .entry
                    .class_change_components(&after, &ids)
                    .unwrap_or_default();
            }
            (true, _, None) => {
                warn!("a class switch without the player's profile; nobody gets its update");
            }
            (false, ..) => {}
        }
        if changed {
            let items = &self.registry.content().items;
            let deltas = |update: &InventoryUpdate| {
                let built = update.changes.iter().filter_map(|change| {
                    let delta = protocol::container_delta(change, items);
                    let delta = delta.inspect_err(|error| error!(%error, "a granted slot unbuilt"));
                    delta.ok().flatten()
                });
                built
                    .map(|delta| (delta.wire(), delta.encode()))
                    .collect::<Vec<_>>()
            };
            own.extend(deltas(&granted));
            others.extend(deltas(&granted.for_others()));
        }
        // libretrv-world names who sees the switch (`ClassChanged`, which the encode table sends
        // nothing for); they get its changes as their view, before its stats.
        if !others.is_empty() {
            let update = class_switch_update(entity.0, others);
            let seen_by: Vec<SessionId> = events
                .iter()
                .filter(|out| matches!(out.event, WorldEvent::ClassChanged { .. }))
                .map(|out| out.to)
                .filter(|to| self.shown_to(entity.0, *to))
                .collect();
            for to in seen_by {
                self.deliver_frame(to, vec![update.clone()], Delivery::Reliable);
            }
        }
        self.keep_look(session);
        self.keep_swaps(session, swaps.unwrap_or_default());
        // A switch that changed the class tells its own stats and effects in its own update
        // (`WorldHost::end_fold`), as the official switch did (OBSERVED aw, 1 switch).
        if changed {
            self.begin_fold();
        }
        self.route(events, None);
        self.follow_class(session);
        let key = self
            .registry
            .content()
            .classes
            .get(class)
            .map(|entry| entry.key.clone())
            .unwrap_or_default();
        // What was pending completes at every switch that changed
        // the class, an engine class's slots start (`actions::ENGINE_CLASSES`; the subclass's
        // slot 34 too in the exe, FACT `FUN_140647c70`, but trvd leaves its lone passive out,
        // ours), and the worn items' effects follow the new bar.
        if changed {
            let slots = if actions::ENGINE_CLASSES.contains(&key.as_str()) {
                let (level, swaps) = (self.level(session), self.swap_ins(session));
                // Tiers: the engine runs this class (`WorldHost::engine_class`).
                self.entry.switch_slots(wire, level, &swaps, true)
            } else {
                Vec::new()
            };
            let cooldowns = self.registry.switch_cooldowns(session, &slots);
            self.route(cooldowns, None);
            let (worn, bar) = (self.worn(session), self.bar(session));
            let effects = self
                .registry
                .switch_wear(session, worn, bar, Instant::now());
            self.route(effects, None);
            // The flask's and its emblems' lists go on again after the switch's cooldowns, their
            // 0x322 starting the flask's 5 s (FACT `FUN_14064e6f0`, `libretrv_world::flask`).
            let refit = self.registry.refit_flask(session, Instant::now());
            self.route(refit, None);
            own.extend(self.end_fold(session, entity.0));
        }
        // Its ally takes the new class's look (`collections`).
        if changed {
            self.sync_ally(store, session);
        }
        self.follow_swaps(store, session);
        Ok(ClassSwitch {
            class,
            wire,
            key,
            changed,
            subclass,
            ids: self.own_ids(entity),
            own,
        })
    }

    /// Fresh ids from the counter for the `roles` of what `session`'s player's own entity embeds
    /// ([`HubEntry::renewed_roles`]); a member that got fewer roles gets the missing ones too.
    fn renew(&mut self, session: SessionId, roles: impl IntoIterator<Item = usize>) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        for role in roles {
            while member.embedded.len() <= role {
                member.embedded.push(self.registry.next_entity_id().0);
            }
            member.embedded[role] = self.registry.next_entity_id().0;
        }
    }

    // mobs alive, and combat

    /// The store thread's timer ([`libretrv_world::mobs::TICK`]): first the wall clock keeps to the
    /// system's ([`Registry::follow_system_clock`]), the boards whose period ended start the next
    /// before anything counts ([`WorldHost::roll_boards`]), and every player's ability inbox is
    /// drained, in session order ([`WorldHost::drain_inbox`]), then libretrv-world's tick
    /// ([`Registry::tick`]) moves the mobs, lands their swings, takes the dead away, heals hurt
    /// players, runs the abilities, effects and bullets of the engine, which never become
    /// [`Strike`]s, and regrows worn blocks; the run's rooms it cleared open their next portals
    /// ([`Registry::open_next_portals`]), the Patrons that ended end
    /// ([`WorldHost::expire_patrons`]), the rested pools drain ([`WorldHost::follow_rested`]), the
    /// Marketplace slots of a listing that ended are told
    /// again ([`WorldHost::follow_listings`]), the Star Bars whose day ended start anew
    /// ([`WorldHost::new_star_days`]) and the Daily Bonuses theirs
    /// ([`WorldHost::new_bonus_days`]), the hourly challenge's start or end is told
    /// ([`WorldHost::follow_challenges`]), the items that decayed go ([`Registry::decay`]), and a
    /// flash deal's start or end and a change of the store's books are told
    /// ([`WorldHost::tell_flash`], [`WorldHost::tell_store`]), a teleport's columns the ground
    /// pool made since go at once ([`WorldHost::send_bursts`]), and the players whose map columns
    /// still wait are streamed them ([`WorldHost::stream_waiting`]). Its events go out as the encode
    /// table says ([`WorldHost::encode`]): a mob's moves, states and swings must not be missed (a
    /// lost stop would leave it walking on in that client), the positions on the way may be. A
    /// block a bullet or a blast wore out goes after them ([`WorldHost::route_engine`]). Last,
    /// what waits for each player's outboxes goes as they drain ([`Lane::flush`]). Each phase is
    /// timed ([`WorldHost::think_phases`]).
    pub(crate) fn think(&mut self, store: &mut Store, now: Instant) {
        let began = Instant::now();
        // A pass a panic left open goes out now, late rather than lost (`WorldHost::end_pass`).
        self.end_pass();
        // At the real instant, not `now`: the two clocks are compared as they run.
        let system = crate::tower::now_ms();
        self.registry.follow_system_clock(Instant::now(), system);
        self.roll_boards(store, now);
        let mut sessions: Vec<SessionId> = self.members.keys().copied().collect();
        sessions.sort_unstable();
        for session in sessions {
            self.drain_inbox(store, session);
        }
        self.finish_holds(store, now);
        let drained = Instant::now();
        let mut events = self.registry.tick(now);
        events.extend(self.registry.open_next_portals(store));
        events.extend(self.registry.place_standing_objects(store));
        let ticked = Instant::now();
        let routed_events = events.len();
        self.route_engine(store, events, now);
        self.tend_gateways(store, now);
        self.count_acts(store);
        self.collect_companions(store);
        // What reached or left the bags in the tick (a drop credited, a craft's results) moves
        // the objectives before they are followed (`bag`).
        self.bag_moved(store, BagCause::Play);
        self.follow_adventures(store);
        self.follow_givers();
        self.heroes_leave(store, now);
        self.new_login_days(store, now);
        self.pay_badges(store);
        self.pay_contests(store, now);
        self.expire_patrons(store, now);
        self.follow_rested(store, now);
        self.follow_listings(store, now);
        self.follow_calendar(now);
        self.invade(now);
        self.new_star_days(now);
        self.new_bonus_days(now);
        self.follow_fixture_periods(now);
        self.follow_challenges(now);
        self.follow_minigames(store, now);
        self.follow_matches(store, now);
        self.follow_club_hq(store, now);
        upgrades::follow(self, store, now);
        timed_loot::follow(self, store, now);
        // An item its clock took is no use of it (`bag`).
        let decayed = self.moved_by(BagCause::Moved, |host| host.registry.decay(now));
        // A food used up by its clock is worn no more.
        let changed: BTreeSet<SessionId> = decayed.iter().map(|out| out.to).collect();
        self.route(decayed, None);
        for session in changed {
            self.follow_food(session);
        }
        self.tell_flash(now);
        self.tell_store(now);
        self.follow_store_clock(now);
        self.follow_gates(now);
        self.tell_tallies(now);
        self.trips_due(now);
        self.send_bursts();
        self.send_terraform_areas(now);
        self.follow_club_gardens();
        self.stream_waiting();
        let routed = Instant::now();
        for member in self.members.values_mut() {
            let pushed = member.world.flush();
            member.note(WORLD, pushed);
            if let Some(map) = &mut member.map {
                let pushed = map.flush();
                member.note(MAP_DATA, pushed);
            }
        }
        let times = [
            drained - began,
            ticked - drained,
            routed - ticked,
            routed.elapsed(),
        ];
        let phases = &mut self.think_phases;
        phases.inbox.record_duration(times[0]);
        phases.worlds.record_duration(times[1]);
        phases.route.record_duration(times[2]);
        phases.flush.record_duration(times[3]);
        self.last_think = (times, routed_events);
    }

    /// When the host must think next ([`Rest`]): at every tick while a member is here, a pass is
    /// open or a coin game runs; else as its worlds say (`Registry::rest`), and at the latest at
    /// the boards' period end ([`WorldHost::roll_boards`]). What the thinks between would only
    /// have told members catches up at the next think, which the store thread runs before it
    /// hands the host anything (`crate::store_actor`).
    pub(crate) fn rest(&self, now: Instant) -> Rest {
        if !self.members.is_empty()
            || self.pass.is_some()
            || self.games_running()
            || self.matches_running()
        {
            return Rest::Busy;
        }
        let wall = self.registry.wall_ms(now);
        let boards = self.boards_end.map_or(now, |end| {
            let ms = u64::try_from(end.saturating_sub(wall)).unwrap_or(0);
            now + std::time::Duration::from_millis(ms)
        });
        self.registry.rest(now).until(Some(boards))
    }

    /// The host fell asleep (`crate::store_actor`): with `world.shed_on_rest`, its worlds let go
    /// of their ground's caches (`Registry::shed`).
    pub(crate) fn fell_asleep(&mut self) {
        if self.shed_on_rest {
            self.registry.shed();
        }
    }

    /// Whether anything waits for [`WorldHost::flush_due`].
    pub(crate) fn unsaved(&self) -> bool {
        !self.members.is_empty()
            || self.registry.unsaved()
            || !self.progress_due.is_empty()
            || !self.quests_due.is_empty()
    }

    /// The times of the thinks' phases so far.
    pub(crate) fn think_phases(&self) -> &ThinkPhases {
        &self.think_phases
    }

    /// Each loaded world's numbers, for `server.metrics`: what it holds now, and what its players
    /// were sent, the members' counts since the last call added in. Once a second on the store
    /// thread (`crate::store_actor`).
    pub(crate) fn metrics(&mut self) -> Vec<WorldMetrics> {
        for (session, member) in &mut self.members {
            if let Some(world) = self.registry.world_of(*session) {
                member.count_into(self.traffic.entry(world).or_default());
            }
        }
        let registry = &self.registry;
        self.traffic
            .retain(|world, _| registry.instance(*world).is_some());
        let row = |instance: &libretrv_world::Instance| {
            let world = instance.world();
            let memo = instance.column_terrain().map(ColumnTerrain::memo_counts);
            let memo = memo.unwrap_or_default();
            let (ticks, tick_time) = instance.tick_time();
            let outboxes = instance
                .players()
                .filter_map(|(session, _)| self.members.get(&session));
            Some(WorldMetrics {
                name: world.name.clone(),
                kind: crate::admin::admin_kind(world.kind)?,
                tier: world.tier,
                players: instance.player_count() as u64,
                mobs: instance.mob_count() as u64,
                mobs_awake: instance.awake_count() as u64,
                ticks,
                tick_ns: nanos(tick_time),
                columns_kept: memo.kept,
                columns_made: memo.made,
                made_ns: nanos(memo.made_time),
                columns_warmed: memo.warmed,
                traffic: self.traffic.get(&world.id).cloned().unwrap_or_default(),
                outboxes: outboxes.map(Member::outboxes).collect(),
            })
        };
        registry.instances().filter_map(row).collect()
    }

    /// The ability inputs waiting in `session`'s player's inbox, handed to libretrv-world in their
    /// order ([`Registry::ability_input`], `crate::world::inbox`), each at its arrival: a begin
    /// only when its item is that ability, unlocked, on its bar, a thrower of that prefab the
    /// player holds, or what the conveyance it rides attaches ([`WorldHost::rides`]), else
    /// `CancelInteractionRPC (counter)` to the player alone, trvd's own refusal
    /// ("trvd never refuses what the client allows on its own");
    /// a throw after its take ([`WorldHost::take_thrown`]), made only when the engine awaits it
    /// ([`Registry::awaits_throw`]); a picker's begin as what it plays
    /// ([`WorldHost::picked_begin`]), a `VerifySlot` of another slot cancelling it
    /// ([`WorldHost::cancel_picked`]), a fan's shot under its item's path on the bar, whose
    /// data says its draws, and a pole's begin only for the bar's slot-27 pole, with the poles
    /// its account owns ([`WorldHost::pole_begin`]), else `CancelInteractionRPC (counter)` and
    /// `CancelFishing` to the player alone. Their events go out as the tick's
    /// ([`WorldHost::route_engine`]).
    pub(crate) fn drain_inbox(&mut self, store: &mut Store, session: SessionId) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let entity = member.entity;
        for (input, at) in member.inbox.take() {
            let mut input = match input {
                AbilityInput::Verify { counter, slot } => {
                    let picked = self.members.get(&session).and_then(|member| member.picked);
                    if picked.is_some_and(|use_| use_.counter == counter && use_.slot != slot) {
                        trace!(session = %session, "a VerifySlot against the pick; cancelled");
                        self.count_desync("wrong_slot");
                        self.cancel_picked(store, session, at);
                    }
                    continue;
                }
                AbilityInput::Begin {
                    item,
                    counter,
                    ref path,
                    ..
                } if self.registry.content().abilities.picker(path).is_some()
                    || self.fuel_pick(path).is_some() =>
                {
                    let Some(picked) = self.picked_begin(session, item, counter, path) else {
                        trace!(session = %session, "a picker's begin with nothing to play; cancelled");
                        let cancel = protocol::cancel_interaction(entity.0, counter);
                        self.deliver_frame(session, vec![cancel], Delivery::Reliable);
                        continue;
                    };
                    picked
                }
                AbilityInput::End { counter, .. } => {
                    self.end_picked_swings(session, counter);
                    input
                }
                AbilityInput::Fish(FishInput::Begin {
                    item,
                    counter,
                    pole,
                    ..
                }) => {
                    let Some(owned) = self.pole_begin(session, item, &pole) else {
                        trace!(session = %session, "a pole's begin off the bar's slot 27; cancelled");
                        let cancel = protocol::cancel_interaction(entity.0, counter);
                        let reset = protocol::cancel_fishing(entity.0);
                        self.deliver_frame(session, vec![cancel, reset], Delivery::Reliable);
                        continue;
                    };
                    let begin = FishInput::Begin {
                        item,
                        counter,
                        pole,
                        owned,
                        bite: self.bite_factor(session),
                    };
                    AbilityInput::Fish(begin)
                }
                AbilityInput::Retier { counter, item, .. } => {
                    let Some(path) = self.retiered(session, counter, item) else {
                        continue;
                    };
                    AbilityInput::Retier {
                        counter,
                        item,
                        path,
                    }
                }
                input => input,
            };
            // A conveyance's begin its delve's world bars (`delves::rules`).
            if self.delve_ride_refused(session, &input) {
                continue;
            }
            if let AbilityInput::Begin {
                item,
                counter,
                path,
                ..
            } = &input
                && !self.on_bar(session, *item, path)
                && !self.holds(session, *item, path)
                && !self.rides(store, session, path)
                && !self.form_throws(session, path)
                && !self.module_tool(session, *item, path)
            {
                trace!(session = %session, "a begin of an item neither unlocked on the bar, a held thrower, the ridden conveyance's nor the form's; cancelled");
                let cancel = protocol::cancel_interaction(entity.0, *counter);
                self.deliver_frame(session, vec![cancel], Delivery::Reliable);
                // An engine-run melee's swings and strike stop with it.
                if let Some(member) = self.members.get(&session) {
                    member.inbox.stop_swings(*counter);
                }
                continue;
            }
            if let AbilityInput::FanShot { item, path, .. }
            | AbilityInput::Breath { item, path, .. } = &mut input
            {
                *path = self.bar_path(session, *item).unwrap_or_default();
            }
            if let AbilityInput::Other {
                path, slot_type, ..
            } = &mut input
            {
                *slot_type = self.bar_slot_type(session, path);
            }
            // A failed take fires nothing, nor does a picked use's throw of another item; a throw
            // the engine does not await (its begin refused: a creature the world does not bear,
            // a cooldown) takes nothing. Counter 0 keeps the draw the client made.
            if let AbilityInput::Throw {
                item,
                counter,
                container,
                ..
            } = &mut input
                && *counter != 0
                && (self.not_the_picked_item(session, *item, *counter)
                    || !self.registry.awaits_throw(session, *counter)
                    || self.net_refused(session, *item, at)
                    || !(self.registry.throws_unpredicted(session, *item)
                        || self.take_thrown(store, session, *item, *container)))
            {
                *counter = 0;
            }
            match input {
                AbilityInput::Jumped => {
                    self.adventure_event(session, &libretrv_world::adventures::Event::Jumped);
                }
                AbilityInput::Mode(_) => {
                    let event = libretrv_world::adventures::Event::QuickSlotMode;
                    self.adventure_event(session, &event);
                }
                _ => {}
            }
            let events = self.registry.ability_input(session, input, at);
            self.route_engine(store, events, at);
        }
    }

    /// The poles `session`'s player's account owns, when `item` of `pole` is its bar's slot-27
    /// pole: their liquids are what its casts fish (FACT
    /// `FUN_1406d3800`); `None` for another item.
    fn pole_begin(&self, session: SessionId, item: u64, pole: &str) -> Option<Vec<String>> {
        let slot = self.bar_slot_type(session, pole);
        if !self.on_bar(session, item, pole) || slot != Some(fishing::POLE_SLOT) {
            return None;
        }
        let collected = &self.members.get(&session)?.collected;
        let players = self.entry.players();
        let poles = self.registry.content().fishing.poles.keys();
        let owned =
            poles.filter(|key| players.owns_of(collected, collection_type::FISHING_POLE, key));
        Some(owned.cloned().collect())
    }

    /// The tier the item RPC of `session`'s player's picked use `counter` names, `item`, when the
    /// client plays another than trvd picked: a tier of the same fuel picker whose threshold its
    /// stored pool reaches, which the use then plays from its first shot, its begin queued or not
    /// ("trvd never refuses what the client allows on its own"); `None`
    /// for any other, which keeps trvd's pick. It comes with the use's counter alone
    /// (`crate::world::actions`).
    fn retiered(&self, session: SessionId, counter: i64, item: u64) -> Option<String> {
        let picked = self.members.get(&session)?.picked;
        let picked = picked.filter(|use_| use_.counter == counter && use_.item != item)?;
        let fuel = self.fuel_picker_at(session, picked.slot)?;
        let bar = self.usable_bar(session)?;
        let (named, _) = bar.into_iter().find(|(_, id)| *id == item)?;
        let reached = self.fuel_reached(session, &fuel);
        reached.contains(&named).then_some(named)
    }

    /// The end of `session`'s player's interaction `counter`: of the swings of a picked use, the
    /// use is over and they play out.
    fn end_picked_swings(&mut self, session: SessionId, counter: i64) {
        if let Some(member) = self.members.get_mut(&session) {
            member
                .picked
                .take_if(|use_| use_.melee && use_.counter == counter);
        }
    }

    /// The text key `key` a swing of `session`'s player reached at `now` ([`Registry::text_key`]).
    pub(crate) fn text_key(
        &mut self,
        store: &mut Store,
        session: SessionId,
        key: &str,
        now: Instant,
    ) {
        let events = self.registry.text_key(session, key, now);
        self.route_engine(store, events, now);
    }

    /// Whether `session`'s player's picked use is the interaction `counter`, of an item but `item`.
    fn not_the_picked_item(&self, session: SessionId, item: u64, counter: i64) -> bool {
        let picked = self.members.get(&session).and_then(|member| member.picked);
        picked.is_some_and(|use_| use_.counter == counter && use_.item != item)
    }

    /// Whether `session`'s player holds `item`, a thrower of the prefab `path`, in its inventory: a
    /// thrown item's begin (docs/research/strikes.md section 6).
    fn holds(&self, session: SessionId, item: u64, path: &str) -> bool {
        let content = self.registry.content();
        let thrower = content.abilities.get(path).map(|use_| &use_.kind);
        let held = self.registry.inventory(session);
        matches!(thrower, Some(UseKind::Thrower(_)))
            && held
                .and_then(|held| held.find(EntityId(item)))
                .is_some_and(|(.., slot)| prefab_key(&slot.item.prefab) == prefab_key(path))
    }

    /// Whether `path` is what the conveyance `session`'s player rides attaches (0xA0 f4;
    /// [`WorldHost::ridden`]).
    fn rides(&self, store: &mut Store, session: SessionId, path: &str) -> bool {
        let path = prefab_key(path);
        let ridden = self.ridden(store, session);
        let mut parts = ridden.iter().flat_map(|conveyance| &conveyance.accessories);
        parts.any(|part| prefab_key(&part.prefab) == path)
    }

    /// The conveyance `session`'s player rides ([`WorldHost::ride`]): the one it chose of that
    /// slot type.
    fn ridden(&self, store: &mut Store, session: SessionId) -> Option<ItemDef> {
        let slot = self.members.get(&session)?.riding?;
        let profile = self.player_profile(store, session)?;
        let players = self.entry.players();
        let mut chosen = players.chosen_on_bar(&profile).into_iter();
        let (key, _) = chosen.find(|(_, slot_type)| i64::try_from(*slot_type) == Ok(slot))?;
        self.registry.content().items.get(key).cloned()
    }

    /// Whether a throw of `item` at `now` is a fishing net's that its checks refuse
    /// ([`Registry::net_throw`]): the player told why, `$FishNetFail_FullInventory` with the count
    /// of its fish, and the refusal counted. False for any other item.
    fn net_refused(&mut self, session: SessionId, item: u64, now: Instant) -> bool {
        let held = self.registry.inventory(session);
        let held = held.and_then(|held| held.usable(EntityId(item)));
        let Some((.., slot)) = held else {
            return false;
        };
        let prefab = slot.item.prefab.clone();
        let Some(Err(refusal)) = self.registry.net_throw(session, &prefab, now) else {
            return false;
        };
        debug!(%session, ?refusal, "a net's throw refused");
        self.count_refused(&refusal);
        let fish = self.registry.content().data.fishing().net_fish();
        let args = match refusal {
            NetRefusal::NoRoom => vec![fish.to_string()],
            NetRefusal::NoBait => Vec::new(),
        };
        let notice = protocol::clubs::club_notice(refusal.key(), &args);
        self.deliver_frame(session, vec![notice], Delivery::Reliable);
        true
    }

    /// The take a throw of `item` makes first: whether it may fire, the item a thrower held in
    /// `container`, the RPC's, and one of its stack taken when it consumes (f9) through
    /// [`Registry::take_items`], which tells the slot's change (FACT `FUN_1407a9b70`: a failed
    /// consume stops the throw). A class's throw on the bar holds no stack: it fires unless it
    /// consumes.
    fn take_thrown(
        &mut self,
        store: &mut Store,
        session: SessionId,
        item: u64,
        container: u32,
    ) -> bool {
        let content = Arc::clone(self.registry.content());
        let thrower = |path: &str| match content.abilities.get(path).map(|use_| &use_.kind) {
            Some(UseKind::Thrower(throw)) => Some(throw),
            _ => None,
        };
        let held = self
            .registry
            .inventory(session)
            .and_then(|held| held.usable(EntityId(item)));
        let Some((kind, at, slot)) = held.filter(|(kind, ..)| kind.index() == container) else {
            let bar = self.usable_bar(session).unwrap_or_default();
            let on_bar = bar.iter().find(|(_, id)| *id == item);
            return on_bar
                .and_then(|(path, _)| thrower(path))
                .is_some_and(|throw| !throw.consumes);
        };
        let Some(throw) = thrower(&slot.item.prefab) else {
            return false;
        };
        if !throw.consumes {
            return true;
        }
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return false;
        };
        let starter = self.entry.starter_items();
        let Ok(change) = self
            .registry
            .take_items(store, account, kind, at, 1, &starter)
        else {
            return false;
        };
        self.route(change.events, None);
        true
    }

    /// Routes the engine's `events` ([`WorldHost::route_with_progress`]), then takes away each
    /// block its bullets and blasts wore out ([`WorldEvent::BlockWornOut`]) as an attack's
    /// ([`WorldHost::take_worn`]): once per block of a world, for a hitter still in one, each
    /// hitter's blocks together. Each player's world events of the pass go in one world frame,
    /// and its map messages in one map-data frame ([`WorldHost::end_pass`]).
    fn route_engine(&mut self, store: &mut Store, events: Vec<Outgoing>, now: Instant) {
        // Passes never nest: one still open is one a panic left, which goes out now.
        self.end_pass();
        self.pass = Some(BTreeMap::new());
        let (worn, events): (Vec<Outgoing>, Vec<Outgoing>) = events
            .into_iter()
            .partition(|outgoing| matches!(outgoing.event, WorldEvent::BlockWornOut { .. }));
        let (vaults, events): (Vec<Outgoing>, Vec<Outgoing>) = events
            .into_iter()
            .partition(|outgoing| matches!(outgoing.event, WorldEvent::VaultOpened { .. }));
        let (claims, events): (Vec<Outgoing>, Vec<Outgoing>) = events
            .into_iter()
            .partition(|outgoing| matches!(outgoing.event, WorldEvent::Gather(_)));
        // Its client cancels a swing the engine cancelled, so no end need come.
        for outgoing in &events {
            if let WorldEvent::InteractionCancelled {
                player, counter, ..
            } = outgoing.event
            {
                self.stop_cancelled_swings(outgoing.to, player, counter);
            }
        }
        // The players told of a change of their own effects, whose swaps may have changed, and
        // those holding slot swaps, which a begin may give back (`WorldHost::follow_swaps`).
        let swapping = self
            .members
            .iter()
            .filter(|(_, own)| !own.slot_swaps.is_empty());
        let holders: BTreeSet<SessionId> = events
            .iter()
            .filter(|outgoing| match outgoing.event {
                WorldEvent::EffectAdded { holder, .. }
                | WorldEvent::EffectRemoved { holder, .. } => self
                    .members
                    .get(&outgoing.to)
                    .is_some_and(|member| member.entity == holder),
                _ => false,
            })
            .map(|outgoing| outgoing.to)
            .chain(swapping.map(|(session, _)| *session))
            .collect();
        self.route_with_progress(store, events);
        for session in holders {
            self.follow_swaps(store, session);
        }
        let mut taken = HashSet::new();
        let mut by_hitter: BTreeMap<(WorldId, SessionId), Vec<_>> = BTreeMap::new();
        for Outgoing { to, event } in worn {
            let WorldEvent::BlockWornOut { pos, tool } = event else {
                continue;
            };
            let Some(world) = self.registry.world_of(to) else {
                continue;
            };
            // A second take of the air would only send the hitter its cell again.
            if taken.insert((world, pos)) {
                by_hitter.entry((world, to)).or_default().push((pos, tool));
            }
        }
        for ((world, session), worn) in by_hitter {
            self.take_worn(world, session, &worn, now);
        }
        self.give_souls(store, vaults, now);
        geode::gather::claimed(self, store, claims);
        self.end_pass();
    }

    /// Closes the engine pass under way ([`WorldHost::route_engine`]): each player's world events
    /// go out in order, and its map messages with the hits and regrowth first, then the block
    /// changes, reliable when it holds a change, as the official server sent a blast's (OBSERVED:
    /// docs/research/strikes.md section 4), each joined in frames by its lane ([`Lane::send`]);
    /// nothing outside a pass. The store's actor catches a panic inside one, so a pass may be left
    /// open until the next pass or tick closes it.
    fn end_pass(&mut self) {
        for (session, pass) in self.pass.take().unwrap_or_default() {
            if !pass.world.is_empty() {
                self.deliver(session, pass.world);
            }
            if !pass.damage.is_empty() || !pass.changes.is_empty() {
                let damage = pass.damage.into_iter().map(|m| (m, Delivery::Lossy));
                let changes = pass.changes.into_iter().map(|m| (m, Delivery::Reliable));
                self.push_map(session, damage.chain(changes).collect());
            }
        }
    }

    /// Routes `events` ([`WorldHost::route`]) as one pass ([`WorldHost::end_pass`]): each player's
    /// world events joined in frames, then its map messages, so that a lot's garden plants' upkeep
    /// entities, up to tuning.yaml's `gardening.max_plants_per_lot` at a claim, a pick-up or an
    /// Insta-Grower's use, take few of its outbox's frames (docs/research/client-crashes.md; the
    /// official server sent them in their block change's frame).
    fn route_joined(&mut self, events: Vec<Outgoing>) {
        self.end_pass();
        self.pass = Some(BTreeMap::new());
        self.route(events, None);
        self.end_pass();
    }

    /// Whether `item` is the ability `path`, unlocked, on `session`'s player's bar
    /// ([`WorldHost::usable_bar`]), at a slot type its coin game leaves free
    /// ([`WorldHost::slot_locked`]).
    fn on_bar(&self, session: SessionId, item: u64, path: &str) -> bool {
        let key = prefab_key(path);
        let held = self.usable_bar(session).is_some_and(|bar| {
            bar.iter()
                .any(|(held, id)| *id == item && prefab_key(held) == key)
        });
        held && !self.slot_locked(session, path)
    }

    /// The path of the item `item` on `session`'s player's bar ([`WorldHost::usable_bar`]).
    fn bar_path(&self, session: SessionId, item: u64) -> Option<String> {
        let bar = self.usable_bar(session)?;
        let held = bar.into_iter().find(|(_, id)| *id == item)?;
        Some(prefab_key(&held.0))
    }

    /// `session`'s player's ability inbox, which its game connection fills (`crate::world::inbox`).
    pub(crate) fn inbox(&self, session: SessionId) -> Option<Inbox> {
        self.members
            .get(&session)
            .map(|member| member.inbox.clone())
    }

    /// A player's attack (module docs), as libretrv-world works it out ([`Registry::strike`]): the
    /// mobs of its world it hits lose health, chase the attacker or die, and in a PvP world the
    /// other players it sees are hurt too; a hidden puppet is no target of a client's
    /// ([`WorldHost::shown_to`]). What each hit takes is the client's formula with the ability's
    /// damage (`ability`, the prefab path of the class ability, whose `DamageInfo` the install's
    /// attacks give, [`crate::world::content::PlayerBuilder::attacks`]; one trvd knows no
    /// damage of, or none, hits as `libretrv_world::combat::unknown_attack`; one that hurts nothing
    /// itself or through what it spawns, a heal or a shield, strikes nothing) and the stats of the
    /// striker and its targets; its fuel, a melee's f16 and f20 and its hit override, only for an
    /// engine-ready item of a class the engine runs ([`WorldHost::engine_class`]). A kill's
    /// experience is kept in the store, and the striker's own client gets its class's progress
    /// after the kill ([`WorldHost::progress_made`]). Returns how many mobs and players it hit.
    pub(crate) fn strike(
        &mut self,
        store: &mut Store,
        session: SessionId,
        strike: Strike,
        ability: Option<&[u8]>,
        now: Instant,
    ) -> usize {
        if !self.members.contains_key(&session) {
            return 0;
        }
        let unseen: Vec<EntityId> = self
            .members
            .values()
            .map(|member| member.entity)
            .filter(|entity| !self.shown_to(entity.0, session))
            .collect();
        let sees = |entity: EntityId| !unseen.contains(&entity);
        let path = ability.and_then(|path| std::str::from_utf8(path).ok());
        // An ability that hurts nothing, itself or through what it spawns (a heal, a shield),
        // strikes nothing.
        if path.is_some_and(|path| self.entry.players().attacks().is_harmless(path)) {
            return 0;
        }
        let engine = path.is_some_and(|path| {
            self.engine_class(session) && self.registry.content().abilities.engine_ready(path)
        });
        let damage = path
            .and_then(|path| self.entry.players().attacks().damage(path))
            .filter(libretrv_content::tables::DamageInfo::deals_damage)
            .map(|damage| libretrv_content::tables::DamageInfo {
                fuel_type: if engine { damage.fuel_type } else { 0 },
                ..damage
            });
        // An engine-run melee's own hit puts on its f16 and f20, and a hit
        // override held for its slot type swaps it; its hits carry its item's tags.
        let content = Arc::clone(self.registry.content());
        let ability = path
            .filter(|_| engine)
            .and_then(|path| content.abilities.get(path));
        let melee = ability.and_then(|ability| {
            let (hit, tags) = (ability.melee_hit()?, &ability.tags[..]);
            let slot_type = ability.slot_type;
            Some(libretrv_world::EngineMelee {
                hit,
                slot_type,
                tags,
            })
        });
        let damage = (damage.as_ref(), melee);
        let outcome = match self
            .registry
            .strike_with(session, strike.clone(), damage, now, &sees)
        {
            Ok(outcome) => outcome,
            Err(error) => {
                trace!(session = %session, %error, "strike of a player not in a world");
                return 0;
            }
        };
        let known = damage.0.is_some();
        trace!(session = %session, ?strike, hits = outcome.hits, known, "strike");
        self.route_with_progress(store, outcome.events);
        outcome.hits
    }

    /// Whether an attack of `ability` in `session`'s player's interaction `counter` is an engine-run
    /// 0x6C's, of a class the engine runs, that the engine does not run as swings: its begin
    /// refused or cancelled before the game connection's swings heard, it strikes nothing.
    pub(crate) fn unrun_melee(
        &self,
        session: SessionId,
        ability: Option<&[u8]>,
        counter: Option<i64>,
    ) -> bool {
        let abilities = &self.registry.content().abilities;
        let path = ability.and_then(|path| std::str::from_utf8(path).ok());
        let melee =
            path.and_then(|path| abilities.get(path).filter(|_| abilities.engine_ready(path)));
        let melee = melee.is_some_and(|ability| matches!(ability.kind, UseKind::Melee(_)));
        let swings = counter.is_some_and(|counter| self.registry.swings(session, counter));
        melee && self.engine_class(session) && !swings
    }

    /// Routes `events` of a hit's, a strike's, an ability input's or the tick's, with each kill's
    /// experience told after the kill's frames to its killer's own client and kept
    /// ([`WorldHost::progress_made`]), and, after a level up, the restat after those: the unlocked
    /// abilities renewed first ([`WorldHost::renew_unlocked`]). The skills of a craft that ended
    /// or passed a profession tier are kept first (`crafting`), then the floors cleared
    /// ([`WorldHost::keep_clears`]); a tier's mastery is paid once the events are routed, and the
    /// dungeon chests broken are counted last ([`WorldHost::chest_rewards`]), the world quests
    /// that ended paid ([`WorldHost::world_quests_done`]), then the chests' hourly challenge's
    /// points ([`WorldHost::challenge_chests`]), the delves' records
    /// ([`WorldHost::keep_delve_records`]) and their bosses' quests
    /// ([`WorldHost::delve_quests_done`]), then their lairs' QuestRewardsGranted.
    fn route_with_progress(&mut self, store: &mut Store, events: Vec<Outgoing>) {
        let broke = events.iter().filter_map(|out| match out.event {
            WorldEvent::ChestBroken { role, at, biome } => Some((out.to, role, at, biome)),
            _ => None,
        });
        let broke: Vec<_> = broke.collect();
        let done = events
            .iter()
            .filter(|out| matches!(out.event, WorldEvent::DungeonCompleted { .. }));
        let done: Vec<Outgoing> = done.cloned().collect();
        let records = delves::records::facts(&events);
        let ended = adventures::quests_ended(&events);
        let quests = adventures::delve_quests(&events);
        // A lair's QuestRewardsGranted goes after the kill's experience and what its quest
        // completes (OBSERVED delves conn 18: GrantExperience, the adventure's GrantExperience,
        // OnCompletedObjective, QuestRewardsGranted; without a completion GrantExperience then
        // QuestRewardsGranted).
        let (granted, events): (Vec<Outgoing>, Vec<Outgoing>) =
            events.into_iter().partition(adventures::is_lair_rewards);
        self.route_gains(store, events);
        self.chaos_factor_rewards(store, &done);
        self.chest_rewards(&broke);
        self.world_quests_done(store, &ended);
        self.challenge_chests(store, &broke);
        self.keep_delve_records(store, records);
        self.delve_quests_done(store, &quests);
        if !granted.is_empty() {
            self.route(granted, None);
        }
    }

    /// [`WorldHost::route_with_progress`] but the chests' rewards. A quest's end tells its
    /// experience before its chest (OBSERVED DW: `$Quest_Complete`, GrantExperience, the chest,
    /// `QuestRewardsGranted`; water/gap-1-2 §9.3): the events up to its last grant go first,
    /// with their progress.
    fn route_gains(&mut self, store: &mut Store, mut events: Vec<Outgoing>) {
        if let Some(cut) = quest_grants_end(&events)
            && cut < events.len()
        {
            let rest = events.split_off(cut);
            self.route_gains(store, events);
            self.route_gains(store, rest);
            return;
        }
        let tiers = self.keep_crafts(store, &events);
        self.keep_clears(store, &events);
        let mut gains: BTreeMap<SessionId, Vec<Gain>> = BTreeMap::new();
        for outgoing in &events {
            if let WorldEvent::ExperienceGained {
                player,
                amount,
                progress,
                levels,
                ..
            } = outgoing.event
                && self
                    .members
                    .get(&outgoing.to)
                    .is_some_and(|member| member.entity == player)
            {
                let gain = Gain {
                    amount,
                    progress,
                    levels,
                };
                gains.entry(outgoing.to).or_default().push(gain);
            }
        }
        if gains.is_empty() {
            self.route(events, None);
            self.earn_tier_mastery(store, &tiers);
            return;
        }
        // A level up's new stats go after the frames that show the level ([`progress_made`]).
        let (restat, events): (Vec<Outgoing>, Vec<Outgoing>) =
            events.into_iter().partition(|outgoing| {
                matches!(
                    outgoing.event,
                    WorldEvent::StatsChanged { .. } | WorldEvent::PowerRankChanged { .. }
                )
            });
        for (&killer, mine) in &gains {
            let levels: u32 = mine.iter().map(|gain| gain.levels).sum();
            if let Some(last) = mine.last()
                && levels > 0
            {
                self.renew_unlocked(store, killer, last.progress, levels);
            }
        }
        self.route(events, None);
        self.earn_tier_mastery(store, &tiers);
        for (killer, mine) in gains {
            // A frame's grants go each with its GrantExperience, its class progression once, after
            // the last (OBSERVED delves run 2: 18 + 16 + 18 in one 0x14 of +52).
            let last = mine.len().saturating_sub(1);
            for (at, gain) in mine.into_iter().enumerate() {
                let told = at == last;
                self.progress_made(store, killer, gain, told);
            }
            if let Some(member) = self.members.get_mut(&killer) {
                member.level_up_ids = None;
            }
        }
        self.route(restat, None);
    }

    /// Before a level up of `levels` to `progress` is told: the abilities it unlocks get fresh
    /// ids ([`HubEntry::renewed_roles`]), the ids its own entity had kept for the telling
    /// ([`Member::level_up_ids`]). An unlocked ability is a new entity to the client: its bar
    /// draws a slot's lock only when the slot's item changes (FACT, `FUN_14033d4d0`, which keeps
    /// each slot's item id), and the locked one it replaces cannot be in use (OBSERVED on the
    /// rig: the key of a locked ability does nothing). Every other item keeps its id.
    fn renew_unlocked(
        &mut self,
        store: &mut Store,
        session: SessionId,
        progress: Progress,
        levels: u32,
    ) {
        let Some(entity) = self.members.get(&session).map(|member| member.entity) else {
            return;
        };
        let Some(after) = self.player_profile(store, session) else {
            return;
        };
        let before = before_level_up(&after, progress, levels);
        let before_ids = self.own_ids(entity);
        let renewed = self.entry.renewed_roles(&before, &after);
        self.renew(session, renewed);
        if let Some(member) = self.members.get_mut(&session) {
            member.level_up_ids = Some(before_ids);
        }
    }

    /// `session`'s player's active class gained `amount` experience and is at `progress` now,
    /// `levels` higher (libretrv_world::progress): the store keeps it (a level up at once, before
    /// the mastery it pays; else at the next flush), and its own client gets
    /// `GrantExperience`, its class progression and, after a level up, `ApplyLevelUpEffects` and
    /// what the new level changes in place ([`HubEntry::changes`]): the class progression, the
    /// abilities it unlocks as new items at their slots ([`WorldHost::renew_unlocked`]) and the
    /// skin of the level, every other item it held kept with its id, then what it wears follows
    /// ([`WorldHost::follow_level`]) and the levels pay their mastery
    /// ([`WorldHost::class_mastery`]); Paragon levels pay their claims ([`WorldHost::pay_paragon`]).
    /// The others are told of the level up as the encode table says. Without `told` a gain with
    /// no level up leaves its class progression to a later one of its frame's.
    fn progress_made(&mut self, store: &mut Store, session: SessionId, gain: Gain, told: bool) {
        let Gain {
            amount,
            progress,
            levels,
        } = gain;
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, entity) = (member.account, member.entity);
        let Some(profile) = self.player_profile(store, session) else {
            return;
        };
        let mut frame = vec![protocol::grant_experience(entity.0, amount)];
        if levels > 0 {
            frame.push(protocol::apply_level_up_effects(entity.0, progress.level));
            let ids = self.own_ids(entity);
            let before_ids = member.level_up_ids.clone().unwrap_or_else(|| ids.clone());
            let before = before_level_up(&profile, progress, levels);
            if let Some(changes) = self.entry.changes(&before, &before_ids, &profile, &ids)
                && !changes.own.is_empty()
            {
                frame.push(class_switch_update(entity.0, changes.own));
            }
            info!(
                account = %account,
                level = progress.level,
                "a player's class went up a level"
            );
        } else if told && let Some(body) = self.entry.class_progress(&profile) {
            frame.push(class_switch_update(
                entity.0,
                vec![(protocol::CLASS_COMPONENT, body)],
            ));
        }
        self.deliver_frame(session, frame, Delivery::Reliable);
        if levels > 0 {
            // Stored before the mastery the levels pay, which is stored at once: a crash between
            // the two may lose that mastery but never pays it twice.
            self.store_progress(store, account, profile.active_class, progress);
        } else {
            self.progress_later(account, profile.active_class, progress);
        }
        self.score(session, boards::Source::Xp, f64::from(amount));
        self.count_paragon(session, &profile.progress, false);
        if let Some(class) = self.active_class(session) {
            let before = paragon::paragon_before(progress, amount);
            self.pay_paragon(store, session, class, (before, progress));
            self.broadcast_levels(
                session,
                class,
                (progress.level.saturating_sub(levels), before),
                progress,
            );
        }
        if levels > 0 {
            self.keep_look(session);
            self.follow_level(store, session);
            let grants = self.class_mastery(&profile, progress, levels);
            self.earn_mastery(store, session, &grants);
            let told = self.class_geode_told(progress, levels);
            self.earn_track(store, session, Track::Geode, &told);
        }
    }

    /// `session`'s player chose the collectable `key` of kind `kind` (a `KCollectionType`) in its
    /// collections window (`Equip`, `crate::world::game`): the store keeps the choice
    /// (`profile_meta`'s `extra`, [`COLLECTIONS_KEY`]), the collectable takes a fresh id in the
    /// kind's bar slot, and one `WORLD_ENTITY_UPDATE` goes to the player's own client (0x1BC, the
    /// slot and its binding) and one to the others of its world (the slot and its binding), every
    /// other item kept with its id ([`HubEntry::changes`]), as the official server answered
    /// `Equip` (OBSERVED, s7-net-events section 8). The key it holds already changes nothing. A
    /// collectable the player does not own is refused (`collections`), and so is an emblem, as the
    /// client refuses it here: it goes into the flask by 0x22E's `Equip`
    /// ([`WorldHost::place_emblem`]).
    pub(crate) fn equip(
        &mut self,
        store: &mut Store,
        session: SessionId,
        kind: i64,
        key: &str,
    ) -> Result<(), EquipRefusal> {
        let member = self.members.get(&session).ok_or(EquipRefusal::NotInWorld)?;
        // The emblems are not chosen this way (FACT, `FUN_14064e1e0` refuses their kind on both
        // sides), and an account chooses only what it owns.
        if kind == crate::world::content::EMBLEM_KIND
            || !self.entry.is_collectable(kind, key)
            || !self.entry.players().owns_of(&member.collected, kind, key)
        {
            return Err(EquipRefusal::Unknown);
        }
        if member.selected.get(&kind).map(String::as_str) == Some(key) {
            return Ok(());
        }
        self.choose(store, session, kind, key)?;
        // The `equipped` objectives of the collection type (`golden_thread`), and of the bar slot
        // it binds (ours: the fishing tutorial's step 01 names slot 27, the pole's).
        self.adventure_event(session, &libretrv_world::adventures::Event::Chose { kind });
        let bar = crate::world::content::COLLECTION_KINDS.iter();
        if let Some(of) = bar.into_iter().find(|of| of.kind == kind) {
            let slot = i64::try_from(of.slot_type).unwrap_or(-1);
            self.slots_bound(session, &[(slot, 0)]);
        }
        Ok(())
    }

    /// `session`'s player took the collectable `key` of kind `kind` off in its collections window
    /// (`Unequip`, `crate::world::game`): when it stands on the bar, the kind's choice is cleared
    /// and stored, its bar slot empties in place for the player and the others, every id kept,
    /// and its stats and ally follow ([`WorldHost::equip`]'s way). Anything else changes nothing,
    /// an emblem too: 0x22E's `Unequip` takes it out ([`WorldHost::place_emblem`]).
    pub(crate) fn unequip_collectable(
        &mut self,
        store: &mut Store,
        session: SessionId,
        kind: i64,
        key: &str,
    ) -> Result<(), EquipRefusal> {
        let profile = self
            .player_profile(store, session)
            .ok_or(EquipRefusal::NotInWorld)?;
        let on_bar = self
            .entry
            .players()
            .chosen_on_bar(&profile)
            .iter()
            .any(|(path, _)| *path == key);
        if kind == crate::world::content::EMBLEM_KIND || !on_bar {
            return Ok(());
        }
        self.choose(store, session, kind, "")
    }

    /// `session`'s player's choice of kind `kind` becomes `key` (empty: none), as [`WorldHost::equip`]
    /// and [`WorldHost::unequip_collectable`] decided it: stored, a new one on its Recently
    /// Equipped list (`collections`), the bar's slot in place (a fresh id for a new collectable),
    /// the stats ([`WorldHost::regrant`]) and the ally ([`WorldHost::sync_ally`]).
    fn choose(
        &mut self,
        store: &mut Store,
        session: SessionId,
        kind: i64,
        key: &str,
    ) -> Result<(), EquipRefusal> {
        let member = self.members.get(&session).ok_or(EquipRefusal::NotInWorld)?;
        let (account, entity) = (member.account, member.entity);
        let mut chosen: BTreeMap<String, String> =
            self.stored_extra(store, account, COLLECTIONS_KEY);
        chosen.insert(kind.to_string(), key.to_owned());
        self.store_extra(store, account, COLLECTIONS_KEY, &chosen)?;
        let before = self
            .player_profile(store, session)
            .ok_or(EquipRefusal::NotInWorld)?;
        let before_ids = self.own_ids(entity);
        if let Some(member) = self.members.get_mut(&session) {
            member.selected.insert(kind, key.to_owned());
        }
        if !key.is_empty() {
            self.recently_equipped(store, session, (kind, key));
        }
        // A change of the bar's pole ends a cast (FACT 0x202 slot 34, `FUN_1406d4c90`).
        if kind == collection_type::FISHING_POLE {
            let stopped = self.registry.stop_fishing(session);
            self.route(stopped, None);
        }
        if !key.is_empty() {
            // A fresh id for the collectable.
            let entry = content::COLLECTION_KINDS.iter().find(|k| k.kind == kind);
            let role = entry.and_then(|k| self.entry.collectable_role(k.slot_type));
            self.renew(session, role);
        }
        let after = self
            .player_profile(store, session)
            .ok_or(EquipRefusal::NotInWorld)?;
        self.send_changes(session, &before, &before_ids, &after);
        self.regrant(store, session);
        self.rewear(session);
        self.sync_ally(store, session);
        // A conveyance chosen in a delve's world: its own ride bar (`delves::rules`).
        let slot = content::COLLECTION_KINDS.iter().find(|k| k.kind == kind);
        let slot = slot.and_then(|k| i64::try_from(k.slot_type).ok());
        if slot.and_then(protocol::conveyance_kind).is_some() {
            self.delve_rides_rechosen(store, session);
        }
        debug!(account = %account, kind, "a collectable chosen");
        Ok(())
    }

    /// What `session`'s player wears follows its bar, which the engine holds first, after a choice
    /// and its stats: a new vial's or emblem's 0x322 starts the vial's own 5 s (OBSERVED, the new
    /// vial got the entry; `libretrv_world::flask`).
    fn rewear(&mut self, session: SessionId) {
        self.hold_grants(session);
        let (worn, bar) = (self.worn(session), self.bar(session));
        let effects = self.registry.wear(session, worn, bar, Instant::now());
        self.route(effects, None);
    }

    /// The world learns what `session`'s player's held upgrades grant
    /// (`progression::held_grants`).
    fn hold_grants(&mut self, session: SessionId) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let held = progression::held_grants(self.registry.content(), member);
        self.registry.hold(session, held);
    }

    /// What changed of `session`'s player's entity from the player of `before`, whose own entity
    /// had `before_ids`, to that of `after` with the ids it has now ([`HubEntry::changes`]): one
    /// update to its own client and one to each of the others of its world, in the order of a
    /// class switch's ([`class_switch_update`]).
    fn send_changes(
        &mut self,
        session: SessionId,
        before: &PlayerProfile,
        before_ids: &OwnIds,
        after: &PlayerProfile,
    ) {
        let Some(entity) = self.members.get(&session).map(|member| member.entity) else {
            return;
        };
        let Some(changes) = self
            .entry
            .changes(before, before_ids, after, &self.own_ids(entity))
        else {
            return;
        };
        if !changes.own.is_empty() {
            let update = class_switch_update(entity.0, changes.own);
            self.deliver_frame(session, vec![update], Delivery::Reliable);
        }
        if !changes.others.is_empty() {
            let update = class_switch_update(entity.0, changes.others);
            self.deliver_to_mates(session, &[update], Delivery::Reliable);
        }
    }

    /// The other players of `session`'s player's world who are shown it ([`WorldHost::shown_to`]),
    /// the players who hold its entity.
    fn world_mates(&self, session: SessionId) -> Vec<SessionId> {
        let Some(entity) = self.members.get(&session).map(|member| member.entity.0) else {
            return Vec::new();
        };
        let Some(instance) = self
            .registry
            .world_of(session)
            .and_then(|world| self.registry.instance(world))
        else {
            return Vec::new();
        };
        instance
            .players()
            .map(|(other, _)| other)
            .filter(|other| *other != session && self.shown_to(entity, *other))
            .collect()
    }

    /// Queues `frame` for each of `session`'s player's world mates ([`WorldHost::world_mates`]).
    fn deliver_to_mates(&mut self, session: SessionId, frame: &[RawMessage], delivery: Delivery) {
        for mate in self.world_mates(session) {
            self.deliver_frame(mate, frame.to_vec(), delivery);
        }
    }

    // the look of gear (crate::world::content's look)

    /// The look of `session`'s player as the others see it now (the builder's look of its gear).
    fn look_of(&self, session: SessionId) -> Option<Look> {
        let world = self.registry.world_of(session)?;
        let view = self.registry.instance(world)?.player(session)?;
        let class = self.classes.wire(view.class)?;
        self.entry.players().look(&self.shown_profile(&view, class))
    }

    /// Keeps `session`'s player's look as it is now as the one its clients were told
    /// ([`Member::look`]), after a change that told it whole or in [`HubEntry::changes`].
    fn keep_look(&mut self, session: SessionId) {
        let look = self.look_of(session);
        if let Some(member) = self.members.get_mut(&session) {
            member.look = look;
        }
    }

    /// What an equip changed of the look of `entity`'s player, against the look its clients
    /// were told ([`Member::look`]), which it then becomes: the overrides its styled class
    /// inventory pieces take and the deltas of its rig, face hide and head (empty for a player
    /// the host does not hold).
    fn look_change(&mut self, entity: EntityId) -> (protocol::SlotOverrides, protocol::LookDelta) {
        let Some(session) = self.session_of_entity(entity) else {
            return Default::default();
        };
        let Some(world) = self.registry.world_of(session) else {
            return Default::default();
        };
        let Some(view) = self
            .registry
            .instance(world)
            .and_then(|i| i.player(session))
        else {
            return Default::default();
        };
        let Some(class) = self.classes.wire(view.class) else {
            return Default::default();
        };
        let profile = self.shown_profile(&view, class);
        let players = self.entry.players();
        let extra = players.restyled(&profile);
        let Some(after) = players.look(&profile) else {
            return (extra, protocol::LookDelta::default());
        };
        let before = self
            .members
            .get_mut(&session)
            .and_then(|member| member.look.replace(after.clone()));
        let delta = match before {
            Some(before) => after.delta(&before),
            None => after.delta(&Look::default()),
        };
        let delta = delta.unwrap_or_else(|error| {
            // The deltas are checked by the look's tests; this is a bug.
            error!(%error, "an equip's look could not be built");
            protocol::LookDelta::default()
        });
        (extra, delta)
    }

    /// `session`'s player rides as its client told it (`crate::world::actions`): the conveyance's
    /// slot is kept for its launcher's begins ([`WorldHost::rides`]) and the ride for a newcomer's
    /// copy of the player ([`protocol::MountState`]), and while it moves as the
    /// kind the launcher works in (its f4, −1 any), the engine-ready launcher the conveyance
    /// attaches (0xA0 f4) stands on its bar with a fresh id (OBSERVED: the dragons' cannon, kind
    /// 2, 8 of 8 take-offs). What it passes wears by the block converters in the conveyance's 0xA0
    /// f3, a harvester or a destroyer (FACT: a galleon's or clipper's f3 is empty, 5 amphibious
    /// hulls hold the harvester; OBSERVED: the harvester came with every raptor and dragon mount,
    /// never with a boat), and a sailed boat's particle mappings follow its own in 0x1CA ([`boat_mappings`]). A
    /// change of the bar or of 0x1CA comes back as the updates for the player and the others
    /// ([`HubEntry::changes`]), with the conveyance's when `riding` joins them, in the official
    /// order ([`class_switch_update`]). The engine hears the ride first
    /// ([`actions::Riding::ride`]). While it rides, the collectable it rides stays on its bar,
    /// owned ([`Member::ride_pin`]); at the ride's end its slot shows what it owns now, under a
    /// fresh id when that changed, its stats and ally after.
    pub(crate) fn ride(
        &mut self,
        store: &mut Store,
        session: SessionId,
        riding: actions::Riding,
    ) -> Option<[RawMessage; 2]> {
        let member = self.members.get_mut(&session)?;
        let mounted = member.riding.is_none() && riding.slot.is_some();
        (member.riding, member.mount) = (riding.slot, riding.mount_state());
        let entity = member.entity;
        // A mount summoned moves the `mounttype` objectives (`golden_thread`).
        if mounted && riding.kind == 0 {
            self.adventure_event(session, &libretrv_world::adventures::Event::Mounted);
        }
        let (ride, now) = (AbilityInput::Rode(riding.ride()), Instant::now());
        let events = self.registry.ability_input(session, ride, now);
        self.route_engine(store, events, now);
        let conveyance = self.ridden(store, session);
        // A form's mount puts its rider in the form rather than the saddle (`forms`).
        if mounted && let Some(mount) = &conveyance {
            self.start_form(store, session, mount);
        }
        let speed = (conveyance.as_ref())
            .map(|def| libretrv_world::stats::conveyance_modifiers(def, riding.kind));
        self.registry.ride_stats(session, speed.unwrap_or_default());
        let abilities = (conveyance.as_ref()).map(|def| def.riding_abilities.clone());
        let events = (self.registry).ride_abilities(session, abilities.unwrap_or_default(), now);
        self.route_engine(store, events, now);
        let content = Arc::clone(self.registry.content());
        let converters = conveyance
            .iter()
            .flat_map(|conveyance| &conveyance.riding_abilities)
            .filter_map(|path| content.prefabs.get(path)?.converter.as_deref().cloned())
            .collect();
        let tenders = garden::tenders(conveyance.as_ref(), &content.prefabs);
        let boat = conveyance
            .as_ref()
            .filter(|_| riding.kind == protocol::BOAT_KIND)
            .map(|hull| boat_mappings(&hull.tags))
            .unwrap_or_default();
        let abilities = &content.abilities;
        // Each engine-ready launcher at a slot type of its own, a two-headed dragon's two heads.
        let mut launchers: Vec<Equippable> = Vec::new();
        let parts = conveyance
            .into_iter()
            .flat_map(|conveyance| conveyance.accessories);
        for part in parts.filter(|part| part.kind == -1 || part.kind == riding.kind) {
            let path = prefab_key(&part.prefab);
            let launches = matches!(
                abilities.get(&path).map(|use_| &use_.kind),
                Some(UseKind::Launcher(_))
            ) && abilities.engine_ready(&path);
            let slot_type = usize::try_from(part.slot_type).ok();
            let free = launchers.iter().all(|held| held.slot_type != slot_type);
            if launches && free && launchers.len() < content::MOST_LAUNCHERS {
                launchers.push(Equippable { path, slot_type });
            }
        }
        let pin = self.ride_pin(store, session, riding);
        let member = self.members.get_mut(&session)?;
        (member.converters, member.tenders) = (converters, tenders);
        // A pin taken shows what the bar showed; one let go may change it.
        let let_go = (member.ride_pin.iter()).any(|held| !pin.contains(held));
        let worn = member.launchers != launchers || member.boat != boat;
        if !worn && !let_go {
            member.ride_pin = pin;
            return None;
        }
        let before = self.player_profile(store, session)?;
        let before_ids = self.own_ids(entity);
        let member = self.members.get_mut(&session)?;
        (member.launchers, member.boat, member.ride_pin) = (launchers, boat, pin);
        let after = self.player_profile(store, session)?;
        self.renew(session, self.entry.renewed_roles(&before, &after));
        let players = self.entry.players();
        if let_go && players.chosen_on_bar(&before) != players.chosen_on_bar(&after) {
            self.regrant(store, session);
            self.sync_ally(store, session);
        }
        let changes = self
            .entry
            .changes(&before, &before_ids, &after, &self.own_ids(entity))?;
        if !worn && changes == crate::world::content::Changes::default() {
            return None;
        }
        let conveyance = |slot| {
            let body = protocol::conveyance_body(riding.kind, slot);
            riding
                .joins
                .then_some((protocol::CONVEYANCE_COMPONENT, body))
        };
        // The rider's own client is told no kind ([`actions`]' `ride_on`).
        let (own, mut others) = (changes.own, changes.others);
        others.extend(conveyance(riding.shown));
        Some([
            class_switch_update(entity.0, own),
            class_switch_update(entity.0, others),
        ])
    }

    /// What [`Member::ride_pin`] holds once `session`'s player rides as `riding` says: for the
    /// slot of its conveyance, and for the wings' slot through any glide (a glide from a mount
    /// keeps the mount's slot, [`actions::Riding::slot`]), the pin it holds already for that
    /// slot's kind, else what its bar shows there now; empty on foot.
    fn ride_pin(
        &self,
        store: &mut Store,
        session: SessionId,
        riding: actions::Riding,
    ) -> Vec<(i64, String)> {
        let gliding = riding.kind == protocol::WINGS_KIND;
        let mut slots: Vec<i64> = riding.slot.into_iter().collect();
        if gliding && riding.slot != Some(protocol::WINGS_SLOT) {
            slots.push(protocol::WINGS_SLOT);
        }
        let held = self.members.get(&session).map(|member| &member.ride_pin);
        let profile = self.player_profile(store, session);
        let players = self.entry.players();
        let pin = |slot: i64| {
            let kind = crate::world::content::COLLECTION_KINDS
                .iter()
                .find(|kind| i64::try_from(kind.slot_type) == Ok(slot))?
                .kind;
            if let Some(held) = held?.iter().find(|(held, _)| *held == kind) {
                return Some(held.clone());
            }
            let mut chosen = players.chosen_on_bar(profile.as_ref()?).into_iter();
            let (key, _) = chosen.find(|(_, slot_type)| i64::try_from(*slot_type) == Ok(slot))?;
            Some((kind, key.to_owned()))
        };
        slots.into_iter().filter_map(pin).collect()
    }

    /// `session`'s player's client set its weapon slot's hide mask to `mask` (it mounted,
    /// dismounted, glided, built; `crate::world::actions`): while any bit is set the weapon's
    /// parts are off the rig, and when none is they come back at their keys, an update of the rig
    /// to the player and the others of its world, as the official server took the weapon off for
    /// a ride and put it back after (OBSERVED, docs/research/gear-items.md section 3.4). The mask
    /// itself went with the action's own answer.
    pub(crate) fn hide_weapon(&mut self, session: SessionId, mask: i64) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        if member.weapon_hidden == mask {
            return;
        }
        member.weapon_hidden = mask;
        let entity = member.entity;
        let before = member.look.clone();
        self.keep_look(session);
        let after = self
            .members
            .get(&session)
            .and_then(|member| member.look.clone());
        let (Some(before), Some(after)) = (before, after) else {
            return;
        };
        let rig = match after.delta(&before) {
            Ok(delta) => delta.rig,
            Err(error) => {
                // The deltas are checked by the look's tests; this is a bug.
                error!(%error, "a hidden weapon's look could not be built");
                None
            }
        };
        let Some(rig) = rig else {
            return;
        };
        let update = class_switch_update(entity.0, vec![(0x50, rig)]);
        self.deliver_frame(session, vec![update.clone()], Delivery::Reliable);
        self.deliver_to_mates(session, &[update], Delivery::Reliable);
    }

    /// `session`'s player put the style `name` over its gear (`Equip (0, name)` from its
    /// collections window, `EquipAppearanceServer (name)`), or took it off (`on` false:
    /// `UnequipAppearanceServer (name)`), as the authority does (FACT `FUN_1406cda20`,
    /// `FUN_1406ce460`; docs/research/gear-items.md section 4.1): the name goes at its active
    /// class and the style's item type in 0x1B6, or goes from there when it is the one there; the
    /// store keeps it ([`STYLES_KEY`]); the class inventory's piece of that type shows it, and its
    /// part with it, the stats unchanged. One update goes to the own client and one to the others
    /// of its world ([`HubEntry::changes`]): the piece changed in place (its new look to the owner
    /// alone), the rig's part at its key, 0x1B6's class, the head. A style already on, or not on,
    /// changes nothing. Refused: a name no loot pool holds, a style put on that the player does
    /// not own (`collections`), and an item type the class hangs no part of.
    pub(crate) fn style(
        &mut self,
        store: &mut Store,
        session: SessionId,
        name: &str,
        on: bool,
    ) -> Result<(), StyleRefusal> {
        let member = self.members.get(&session).ok_or(StyleRefusal::NotInWorld)?;
        let (account, entity) = (member.account, member.entity);
        let before = self
            .player_profile(store, session)
            .ok_or(StyleRefusal::NotInWorld)?;
        let class = before.active_class;
        let style = self
            .entry
            .players()
            .looks()
            .style(name)
            .ok_or(StyleRefusal::Unknown)?;
        let (item_type, style_name) = (style.item_type, style.name().to_owned());
        let style_kind = libretrv_content::tables::collection_type::EQUIPMENT_APPEARANCE;
        if on && !self.entry.players().owns(&before, style_kind, &style_name) {
            return Err(StyleRefusal::Unknown);
        }
        if !self.entry.players().looks().fits(class, item_type) {
            return Err(StyleRefusal::NotForClass);
        }
        let mut styles = member.styles.clone();
        let current = styles
            .get(&class)
            .and_then(|by_type| by_type.get(&item_type));
        if on {
            if current == Some(&style_name) {
                return Ok(());
            }
            styles
                .entry(class)
                .or_default()
                .insert(item_type, style_name);
        } else {
            if !current.is_some_and(|held| held.eq_ignore_ascii_case(&style_name)) {
                return Ok(());
            }
            if let Some(by_type) = styles.get_mut(&class) {
                by_type.remove(&item_type);
                if by_type.is_empty() {
                    styles.remove(&class);
                }
            }
        }
        self.store_extra(store, account, STYLES_KEY, &styles)?;
        if let Some(member) = self.members.get_mut(&session) {
            member.styles = styles;
        }
        if on {
            // A style chosen moves the `equipped` objectives of its kind (`golden_thread`).
            let kind = style_kind;
            self.adventure_event(session, &libretrv_world::adventures::Event::Chose { kind });
        }
        let after = self
            .player_profile(store, session)
            .ok_or(StyleRefusal::NotInWorld)?;
        let ids = self.own_ids(entity);
        let changes = self.entry.changes(&before, &ids, &after, &ids);
        self.keep_look(session);
        let Some(changes) = changes else {
            return Ok(());
        };
        if !changes.own.is_empty() {
            self.deliver_frame(
                session,
                vec![class_switch_update(entity.0, changes.own)],
                Delivery::Reliable,
            );
        }
        if !changes.others.is_empty() {
            let update = class_switch_update(entity.0, changes.others);
            self.deliver_to_mates(session, &[update], Delivery::Reliable);
        }
        debug!(account = %account, on, item_type, "a style changed");
        Ok(())
    }

    /// `session`'s player put the costume or secondary skin `name` on (`Equip (4 or 17, name)` from
    /// its collections window, `EquipSkin (name)`) or took it off (`on` false: `UnequipSkin (name)`,
    /// `Unequip (4 or 17, name)`), as the authority does (FACT `FUN_140728aa0`; docs/research/
    /// gear-items.md section 4.3): a costume, a skin of its active class, goes at the class in
    /// 0x1AC field 1, and taken off the class wears the skin of its level again; a secondary skin
    /// goes into the class's list in field 2, in place of the one of its group. The store keeps
    /// them ([`COSTUMES_KEY`], [`SECONDARY_SKINS_KEY`]), and one update goes to the own client and
    /// one to the others of its world ([`HubEntry::changes`]): the skin's parts replaced at their
    /// keys, 0x1AC's class, 0x178 and 0x1CA, every id kept. What it holds already, or does not
    /// hold, changes nothing. Refused: a name no skin has, a skin put on that the player does not
    /// own (`collections`), and another class's costume.
    pub(crate) fn costume(
        &mut self,
        store: &mut Store,
        session: SessionId,
        name: &str,
        on: bool,
    ) -> Result<(), CostumeRefusal> {
        let member = self
            .members
            .get(&session)
            .ok_or(CostumeRefusal::NotInWorld)?;
        let (account, entity) = (member.account, member.entity);
        let (mut costumes, mut secondary) = (member.costumes.clone(), member.secondary.clone());
        let before = self
            .player_profile(store, session)
            .ok_or(CostumeRefusal::NotInWorld)?;
        let class = before.active_class;
        let players = self.entry.players();
        let found = players.costumes();
        let owns = |kind| !on || players.owns(&before, kind, name);
        if let Some(skin) = found.skin(name) {
            if skin.class != Some(class) {
                return Err(CostumeRefusal::NotForClass);
            }
            if !owns(libretrv_content::tables::collection_type::SKIN) {
                return Err(CostumeRefusal::Unknown);
            }
            let held = costumes.get(&class).map(String::as_str) == Some(name);
            if on == held {
                return Ok(());
            }
            if on {
                costumes.insert(class, name.to_owned());
            } else {
                costumes.remove(&class);
            }
            self.store_extra(store, account, COSTUMES_KEY, &costumes)?;
        } else if let Some(skin) = found.secondary(name) {
            if !owns(libretrv_content::tables::collection_type::SECONDARY_SKIN) {
                return Err(CostumeRefusal::Unknown);
            }
            let list = secondary.entry(class).or_default();
            let held = list.iter().any(|held| held == name);
            if on == held {
                return Ok(());
            }
            *list = if on {
                crate::world::content::with_secondary(list, name, &skin.group, |held| {
                    found.secondary(held).map(|other| other.group.clone())
                })
            } else {
                list.iter().filter(|held| *held != name).cloned().collect()
            };
            if list.is_empty() {
                secondary.remove(&class);
            }
            self.store_extra(store, account, SECONDARY_SKINS_KEY, &secondary)?;
        } else {
            return Err(CostumeRefusal::Unknown);
        }
        if let Some(member) = self.members.get_mut(&session) {
            member.costumes = costumes;
            member.secondary = secondary;
        }
        let after = self
            .player_profile(store, session)
            .ok_or(CostumeRefusal::NotInWorld)?;
        let ids = self.own_ids(entity);
        let changes = self.entry.changes(&before, &ids, &after, &ids);
        self.keep_look(session);
        let Some(changes) = changes else {
            return Ok(());
        };
        if !changes.own.is_empty() {
            self.deliver_frame(
                session,
                vec![class_switch_update(entity.0, changes.own)],
                Delivery::Reliable,
            );
        }
        if !changes.others.is_empty() {
            let update = class_switch_update(entity.0, changes.others);
            self.deliver_to_mates(session, &[update], Delivery::Reliable);
        }
        debug!(account = %account, on, "a costume changed");
        Ok(())
    }

    /// The value `profile_meta`'s `extra` keeps under `key` for `account`, read as a `T`; the
    /// default when there is none or it does not read.
    fn stored_extra<T: serde::de::DeserializeOwned + Default>(
        &self,
        store: &mut Store,
        account: AccountId,
        key: &str,
    ) -> T {
        self.read_extra(store, account, key).unwrap_or_default()
    }

    /// [`WorldHost::stored_extra`], but `None` when the store cannot be read or the value is no
    /// `T`.
    fn read_extra<T: serde::de::DeserializeOwned + Default>(
        &self,
        store: &mut Store,
        account: AccountId,
        key: &str,
    ) -> Option<T> {
        let profile = store.profile().load(account).ok()?;
        let extra = profile.meta.and_then(|row| row.value.extra);
        match extra.as_ref().and_then(|extra| extra.get(key)) {
            Some(value) => serde::Deserialize::deserialize(value).ok(),
            None => Some(T::default()),
        }
    }

    /// The Shadow Tower floors `account` cleared, as the store keeps them ([`CLEARS_KEY`]).
    pub(crate) fn stored_clears(&self, store: &mut Store, account: AccountId) -> Clears {
        self.stored_extra(store, account, CLEARS_KEY)
    }

    /// Keeps each floor that `events` tell a player it cleared, at the wall clock, and
    /// its time with its floor set's board (`boards`), and counts its boss's kills
    /// (`tally`); its own client is told the clear (`OnFloorSetCompleted`, with its
    /// floor's `clear_list`) and its own 0x272 goes again after it, for the Pinnacle's tower
    /// window.
    fn keep_clears(&mut self, store: &mut Store, events: &[Outgoing]) {
        let mut cleared = Vec::new();
        for outgoing in events {
            let WorldEvent::FloorCleared {
                floor,
                difficulty,
                seconds,
                flawless,
            } = outgoing.event
            else {
                continue;
            };
            cleared.push((outgoing.to, floor, difficulty));
            let member = self.members.get(&outgoing.to);
            let Some((account, entity)) = member.map(|member| (member.account, member.entity))
            else {
                continue;
            };
            let now = crate::tower::now_ms();
            let mut clears = self.stored_clears(store, account);
            clears.record(floor, difficulty, now);
            let mut kept = self.store_extra(store, account, CLEARS_KEY, &clears);
            if let Some(seconds) = seconds {
                let mut times: Times = self.stored_extra(store, account, TIMES_KEY);
                times.record(floor, difficulty, seconds, now);
                kept = kept.and(self.store_extra(store, account, TIMES_KEY, &times));
                let set = i64::try_from(floor).unwrap_or_default() - 1;
                let source = boards::Source::Tower(set, difficulty as i64);
                self.score(outgoing.to, source, f64::from(seconds));
            }
            match kept {
                Ok(()) => {
                    info!(account = %account, floor, ?difficulty, ?seconds, "a Shadow Tower floor cleared")
                }
                Err(error) => warn!(account = %account, %error, "a floor's clear was not stored"),
            }
            let tower = self.tower.as_ref().map(|(tower, _)| tower.data());
            let floors = &tower.unwrap_or(TowerData::builtin()).floors;
            let row = floor.checked_sub(1).and_then(|at| floors.get(at));
            let list = row.map_or(&[][..], |row| &row.clear_list);
            let seconds = seconds.unwrap_or_default();
            let clear =
                protocol::floor_set_completed(entity.0, floor, difficulty as i64, seconds, list);
            if let Some(set) = row.map(|row| row.set.clone()) {
                self.count_boss(outgoing.to, (&set, difficulty), flawless);
            }
            let mut frame = vec![clear];
            match tower_update(entity.0, &self.tower_shown(store, account)) {
                Ok(update) => frame.push(update),
                Err(error) => error!(%error, "a player's tower record could not be built"),
            }
            self.deliver_frame(outgoing.to, frame, Delivery::Reliable);
        }
        self.count_floors(&cleared);
    }

    /// What the tower window reads of `account`'s clears ([`Times::shown`]) of the
    /// host's tower's floors (the built-in data's without one, trvd's tests): an account of
    /// `admin.chat_accounts` has every floor but the last at every difficulty too, so all open
    /// (ours, as `!floor`'s rule).
    fn tower_shown(&self, store: &mut Store, account: AccountId) -> Vec<(usize, Difficulty, f32)> {
        let tower = self.tower.as_ref().map(|(tower, _)| tower.data());
        let floors = tower.unwrap_or(TowerData::builtin()).floors.len();
        let open = if self.admins.contains(&account) {
            floors.saturating_sub(1)
        } else {
            0
        };
        let times: Times = self.stored_extra(store, account, TIMES_KEY);
        let clears = self.stored_clears(store, account);
        times.shown(&clears, floors, open, crate::tower::now_ms())
    }

    /// Gives each player through a vault among `vaults` its floor's souls at `now`,
    /// on its first `souls_per_week` openings of the week for that floor and difficulty, which
    /// the store counts ([`SOULS_KEY`]): dropped at the vault, theirs, each with the install's
    /// reward line, {0} its name and {1} its count.
    fn give_souls(&mut self, store: &mut Store, vaults: Vec<Outgoing>, now: Instant) {
        for Outgoing { to, event } in vaults {
            let WorldEvent::VaultOpened {
                floor,
                difficulty,
                souls,
                souls_per_week,
                at: [x, y, z],
            } = event
            else {
                continue;
            };
            let account = self.members.get(&to).map(|member| member.account);
            let (Some(account), Some(world)) = (account, self.registry.world_of(to)) else {
                continue;
            };
            let mut given: Souls = self.stored_extra(store, account, SOULS_KEY);
            let now_ms = crate::tower::now_ms();
            if souls.is_empty() || !given.take(floor, difficulty, now_ms, souls_per_week) {
                continue;
            }
            let content = Arc::clone(self.registry.content());
            let names = &content.names;
            let text = |key: &str| names.get(key).map_or_else(|| key.to_owned(), Clone::clone);
            let lines = souls.iter().map(|souls| {
                let item = content.items.get(&souls.prefab);
                let item = item.map_or(souls.prefab.clone(), |item| text(&item.name_key));
                let line = text(EARNED).replace("{0}", &item);
                protocol::world_line(&line.replace("{1}", &souls.count.to_string()))
            });
            let lines = lines.collect();
            let drop = LootDrop {
                owner: to,
                at: Position::new(x, y + 0.5, z),
                items: souls,
            };
            let dropped = match self.registry.drop_loot(world, drop, now) {
                Ok(dropped) => dropped,
                Err(error) => {
                    warn!(account = %account, %error, "a vault's souls failed");
                    continue;
                }
            };
            self.route(dropped.events, None);
            self.deliver_frame(to, lines, Delivery::Reliable);
            match self.store_extra(store, account, SOULS_KEY, &given) {
                Ok(()) => info!(account = %account, floor, ?difficulty, "a vault's weekly souls"),
                Err(error) => warn!(account = %account, %error, "a vault's souls were not stored"),
            }
        }
    }

    /// Writes `value` under `key` of `account`'s `profile_meta` `extra`, keeping the rest.
    fn store_extra<T: serde::Serialize>(
        &self,
        store: &mut Store,
        account: AccountId,
        key: &str,
        value: &T,
    ) -> Result<(), StoreError> {
        let mut meta = store
            .profile()
            .load(account)?
            .meta
            .map(|row| row.value)
            .unwrap_or_default();
        let mut extra = meta.extra.take().unwrap_or_else(|| serde_json::json!({}));
        if !extra.is_object() {
            extra = serde_json::json!({});
        }
        let value = serde_json::to_value(value).unwrap_or(serde_json::Value::Null);
        if let Some(object) = extra.as_object_mut() {
            object.insert(key.to_owned(), value);
        }
        meta.extra = Some(extra);
        store.profile().upsert_profile_meta_local(account, &meta)?;
        Ok(())
    }

    /// The collectables `account` chose, by kind, as the store keeps them (`profile_meta`'s
    /// `extra`, [`COLLECTIONS_KEY`]); none when it chose none or the store cannot be read.
    fn stored_selections(&self, store: &mut Store, account: AccountId) -> BTreeMap<i64, String> {
        let Ok(profile) = store.profile().load(account) else {
            return BTreeMap::new();
        };
        profile
            .meta
            .and_then(|row| row.value.extra)
            .and_then(|extra| {
                let chosen = extra.get(COLLECTIONS_KEY)?.as_object()?.iter();
                let chosen = chosen
                    .filter_map(|(kind, key)| Some((kind.parse().ok()?, key.as_str()?.to_owned())));
                Some(chosen.collect())
            })
            .unwrap_or_default()
    }

    /// `session`'s player held its revive's channel whole on the tombstone `target`
    /// (`libretrv_world`'s `revive`): its world is told the raise.
    pub(crate) fn revive(&mut self, session: SessionId, target: i64) {
        let target = EntityId(target.cast_unsigned());
        let events = self.registry.revive(session, target, Instant::now());
        self.route(events, None);
    }

    /// `session`'s dead player asks to respawn (`RequestImmediateRespawn`, crate::world::actions):
    /// libretrv-world brings it back at the spawn and every player who sees it is told; a request of
    /// a living player, or before the respawn is allowed, changes nothing (libretrv_world::combat).
    pub(crate) fn respawn(&mut self, session: SessionId) {
        match self.registry.respawn(session, Instant::now()) {
            Ok(events) => {
                self.route(events, None);
            }
            Err(refusal) => {
                debug!(session = %session, %refusal, "a respawn request refused");
                self.count_refused(&refusal);
            }
        }
    }

    /// `session`'s player clicks off its effect `effect` (`UserRequestRemoveEffect`,
    /// crate::world::actions): libretrv-world ends it if its player may remove it, routed as the
    /// engine's events, so that a slot swap it held gives its picker back
    /// ([`Registry::click_off`]).
    pub(crate) fn click_off(&mut self, store: &mut Store, session: SessionId, effect: i64) {
        let events = self.registry.click_off(session, effect);
        self.route_engine(store, events, Instant::now());
    }

    // block edits (crate::world::build)

    /// A player's build request ([`build`]): a block placed or taken away goes through
    /// libretrv-world's edit (bounds, protected areas, cornerstones), and every player of the world
    /// with a map-data connection gets the block change, the editor included (OBSERVED: the
    /// change reaches the editor too); a refused or impossible one gives the editor alone the block
    /// back as the world holds it. Damage wears blocks down as libretrv-world decides it and is shown
    /// to every player of the world. Requests beyond [`build::BUILD_REACH`] of where libretrv-world
    /// has the player are refused the same way. A held object is placed, and the block tool picks
    /// a placed object up (module docs).
    pub(crate) fn build(
        &mut self,
        store: &mut Store,
        session: SessionId,
        request: BuildRequest,
        now: Instant,
    ) {
        let Some(world) = self.registry.world_of(session) else {
            return;
        };
        // A delve's world takes no placement (`delves::rules`).
        if self.delve_place_refused(world, session, &request) {
            return;
        }
        // A cave's block destruction is its gathering's (`geode::gather`).
        if let BuildRequest::Destroy { pos } = request
            && self
                .registry
                .instance(world)
                .map(|instance| instance.kind())
                == Some(WorldKind::GeodeCave)
            && geode::gather::confirm(self, store, (world, session), pos, now)
                == geode::Route::Handled(())
        {
            return;
        }
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let Some(at) = self
            .registry
            .instance(world)
            .and_then(|instance| instance.player(session))
            .map(|view| [view.position.x, view.position.y, view.position.z])
        else {
            return;
        };
        trace!(session = %session, request = request.name(), "build request");
        match request {
            BuildRequest::Place {
                pos,
                item,
                to,
                tool,
            } => {
                let block = build::item_block(&self.registry.content().blocks, &item);
                // A drag's line, refused whole past its cap (crate::world::build); the editor
                // placed the line up to the tool's own cap.
                let cells = match to {
                    None => Some(vec![pos]),
                    Some(to) => build::line_cells(pos, to, self.line_cap(session, &item, block)),
                };
                let shown = cells.clone().unwrap_or_else(|| {
                    to.and_then(|to| build::line_cells(pos, to, build::MAX_LINE))
                        .unwrap_or_else(|| vec![pos])
                });
                let placeable = |cell: &[i32; 3]| {
                    let free = (self.registry.instance(world)).is_some_and(|instance| {
                        instance.block_at(build::block_pos(*cell)).is_air()
                    });
                    let allowed =
                        to.is_none() || self.registry.may_place(session, build::block_pos(*cell));
                    let ruled = self.placement_refused(session, &item, *cell).is_none();
                    free && allowed && ruled && build::within_reach(at, *cell)
                };
                match (block, cells) {
                    (Some(block), Some(cells)) if cells.iter().all(placeable) => {
                        for cell in cells {
                            self.place_block(world, session, cell, block, &item, tool);
                        }
                    }
                    (block, cells) => {
                        debug!(
                            session = %session,
                            places_a_block = block.is_some(),
                            capped = cells.is_none(),
                            cells = shown.len(),
                            "block placement refused; the editor gets the cells back"
                        );
                        self.show_cells(&[session], world, &shown);
                        let rule = |cell: &[i32; 3]| self.placement_refused(session, &item, *cell);
                        if shown
                            .iter()
                            .any(|cell| rule(cell) == Some(AT_MAX_GARDENING))
                        {
                            self.max_gardening_told(session);
                        }
                    }
                }
            }
            BuildRequest::PlaceObject {
                pos,
                item,
                orientation,
            } => self.place_object(store, world, session, at, pos, &item, orientation),
            BuildRequest::Framework {
                pos,
                item,
                rotation,
                name,
                blueprint,
            } => {
                let held = (item.as_ref(), name.as_str(), blueprint.as_ref());
                self.build_framework(world, session, at, pos, held, rotation);
            }
            BuildRequest::Destroy { pos } => {
                if !build::within_break_reach(at, pos) {
                    debug!(session = %session, "block removal out of reach; the editor gets it back");
                    self.show_cells(&[session], world, &[pos]);
                } else if self.object_at(world, pos).is_some() {
                    self.break_object(store, world, session, pos, now);
                } else {
                    self.take_block(world, session, pos, now);
                }
            }
            BuildRequest::Damage { positions } => {
                // An admin may take anyone's placed objects.
                let takes_any = self.admins.contains(&account);
                self.damage(store, world, session, takes_any, at, &positions, now);
            }
        }
    }

    /// `DamageBlocks` (module docs): the block tool's hits within [`build::BREAK_REACH`], as
    /// libretrv-world decides them, first on the blocks ([`Registry::hit_blocks`]), then on the
    /// placed objects the player may take, any for an admin (`takes_any`,
    /// [`Registry::hit_objects`]). Every player of the world is shown the hits, and what they wore
    /// out goes: a block as the block tool takes one away ([`WorldHost::take_block`]), an object
    /// as its break does ([`WorldHost::break_object`]).
    #[allow(clippy::too_many_arguments)] // the request's fields, its world, session and clock
    fn damage(
        &mut self,
        store: &mut Store,
        world: WorldId,
        session: SessionId,
        takes_any: bool,
        at: [f32; 3],
        positions: &[[i32; 3]],
        now: Instant,
    ) {
        let reached: Vec<BlockPos> = positions
            .iter()
            .filter(|&&pos| build::within_break_reach(at, pos))
            .map(|&pos| build::block_pos(pos))
            .collect();
        match self.registry.hit_blocks(session, &reached, self.tool, now) {
            Ok(hits) => {
                self.route(hits.events, None);
                for pos in hits.worn_out {
                    self.take_block(world, session, pos.to_array(), now);
                }
            }
            Err(error) => debug!(session = %session, %error, "the block tool's hits not taken"),
        }
        // The objects' part after the blocks', as the world's wear kept them.
        match self
            .registry
            .hit_objects(session, &reached, self.tool, takes_any, now)
        {
            Ok(hits) => {
                self.route(hits.events, None);
                for pos in hits.worn_out {
                    self.break_object(store, world, session, pos.to_array(), now);
                }
            }
            Err(error) => debug!(session = %session, %error, "the block tool's hits not taken"),
        }
    }

    /// What `session`'s player's attack does to blocks (`libretrv_world::attack`): the strike's
    /// blocks take a hit of the power and damage of the ability's prefab
    /// ([`crate::world::content::PlayerBuilder::attacks`], its mining part from trvd's stat 14,
    /// [`BaseStats::of`]): a swing the blocks before the player, a class ability those
    /// around it, a shot the first block on its line. Every player of the world is shown the
    /// hits, and what they wear out goes as the block tool takes a block away
    /// ([`WorldHost::take_block`]), its item to the player's bag. An ability trvd knows no
    /// attack of, or one that does nothing to blocks, hits none.
    pub(crate) fn attack_blocks(
        &mut self,
        session: SessionId,
        strike: Strike,
        ability: Option<&[u8]>,
        now: Instant,
    ) {
        let attack = ability
            .and_then(|path| std::str::from_utf8(path).ok())
            .and_then(|path| self.entry.players().attacks().get(path));
        let Some(attack) = attack else {
            return;
        };
        let mining = f64::from(self.entry.players().stats().0[build::MINING_STAT]);
        let tool = BlockTool {
            power: attack.power,
            damage: attack.hit(mining),
            damage_type: attack.damage_type,
        };
        if tool.damage == 0 {
            return;
        }
        let reach = match strike {
            Strike::Swing { yaw } => AttackReach::Swing { yaw },
            Strike::Ability => AttackReach::Around,
            Strike::Melee { yaw, reach, .. } => AttackReach::Melee { yaw, reach },
            Strike::Shot { origin, direction } => AttackReach::Shot { origin, direction },
        };
        self.hit_by(session, reach, tool, now);
    }

    /// How the client times the swings of `session`'s player's attack of `path` begun at `now`
    /// ([`SwingPlan`]: a held basic attack's swings, a class ability's one), when the ability's
    /// swings were read from the install and hold a hit event
    /// ([`crate::world::content::PlayerBuilder::swing_set`]): each variant at its attack speed if
    /// the set scales it, else at speed 1 (the knight's slam, the whirlwind;
    /// `libretrv_content::granny::gsf::scaled_variants`), from the variant after the player's last
    /// swing while that one's animation still plays, else the state's start
    /// (`libretrv_content::granny::gsf::state_cycle`).
    pub(crate) fn swing_plan(
        &mut self,
        session: SessionId,
        path: &[u8],
        now: Instant,
    ) -> Option<SwingPlan> {
        let path = std::str::from_utf8(path).ok()?;
        let players = self.entry.players();
        let (source, set) = players.swing_set(path)?;
        // An animation without a hit event times nothing: the fixed cadence.
        if set.variants.iter().all(|variant| variant.hits.is_empty()) {
            return None;
        }
        let last = self
            .members
            .get(&session)
            .and_then(|member| member.swing.as_ref())
            .filter(|last| last.ability == source);
        let start = set.next(
            last.map(|last| last.variant),
            last.map_or(f32::MAX, |last| last.elapsed(now)),
        );
        let rate = self.attack_rate(session);
        trace!(session = %session, ability = %source, rate, start, "an attack's swing plan");
        // Every key a 0x278 names, whatever is worn now: one put on mid-hold hears it, the key's
        // moment judging what it applies (`Registry::text_key`); another event asks nothing.
        let prefabs = &self.registry.content().prefabs;
        let named = |text: &str| prefabs.names_player_key(text);
        Some(SwingPlan {
            start,
            variants: set
                .variants
                .iter()
                .enumerate()
                .map(|(index, variant)| PlannedSwing {
                    hits: variant.hits.iter().map(|(at, _)| *at).collect(),
                    keys: variant
                        .events
                        .iter()
                        .filter(|(_, text)| named(text))
                        .cloned()
                        .collect(),
                    next_at: variant.next_at,
                    after: set.after(index),
                    rate: if variant.at_attack_speed { rate } else { 1.0 },
                })
                .collect(),
        })
    }

    /// How fast `session`'s player's client plays its swings: its attack speed stat × 0.01
    /// (FACT, `FUN_140777aa0`: stat 15 times 0.01 at `0x14077860d` into the animation set's
    /// "Attack Speed" parameter, which scales the swings' `Time shift`; rig 2: 1.79 at a stat of
    /// 179, the swings' events 1.79 times as fast). 1 without stats; at least 0.1 (ours).
    fn attack_rate(&self, session: SessionId) -> f32 {
        let rate = self
            .registry
            .stats(session)
            .map_or(1.0, |stats| stats.value(ATTACK_SPEED) * 0.01);
        if rate.is_finite() {
            rate.clamp(0.1, 10.0)
        } else {
            1.0
        }
    }

    /// `strike` of `session`'s player at `now` with the melee volume of its ability (`ability`,
    /// its prefab path), when the install gives one
    /// ([`libretrv_content::tables::BlockAttacks::melee`]): a swing of any, a class ability of one
    /// on the attacker itself (the knight's smash) or of one on a bone whose swing was read,
    /// facing `yaw`. A shape on a bone sweeps the swing the client plays
    /// ([`crate::world::content::PlayerBuilder::swing_set`]): for a held attack's hit `timed` by
    /// its [`SwingPlan`], that swing's hit window or pose; otherwise the whole of the variant
    /// after the player's last one while that one's animation plays, else the first (the
    /// animation set's state machine, `libretrv_content::granny::gsf::state_cycle`). Another
    /// ability's strike between them starts the cycle again, as the client's state machine
    /// leaves the swing for it. A class ability whose shape hangs on a bone without a read swing
    /// keeps hitting all around; a swing without a volume keeps S1's rule.
    pub(crate) fn melee_of(
        &mut self,
        session: SessionId,
        strike: Strike,
        ability: Option<&[u8]>,
        yaw: Option<f32>,
        now: Instant,
        timed: Option<SwingHit>,
    ) -> Strike {
        let path = ability.and_then(|path| std::str::from_utf8(path).ok());
        let rate = self.attack_rate(session);
        let players = self.entry.players();
        let set = path.and_then(|path| players.swing_set(path));
        let last = self
            .members
            .get_mut(&session)
            .and_then(|member| member.swing.take());
        let Some(volume) = path.and_then(|path| players.attacks().melee(path)) else {
            return strike;
        };
        let mut reach = MeleeReach::of(volume);
        if reach.on_bone
            && let Some((source, set)) = set
        {
            let (variant, sweep, swing) = match timed {
                Some(timed) => {
                    let sweep = set
                        .variants
                        .get(timed.variant)
                        .and_then(|variant| variant.hits.get(timed.hit))
                        .and_then(|(_, sweep)| sweep.clone());
                    let swing = LastSwing {
                        ability: source.clone(),
                        variant: timed.variant,
                        began: timed.began,
                        rate: timed.rate,
                    };
                    (timed.variant, sweep, swing)
                }
                None => {
                    let last = last.filter(|last| last.ability == source);
                    let variant = set.next(
                        last.as_ref().map(|last| last.variant),
                        last.as_ref().map_or(f32::MAX, |last| last.elapsed(now)),
                    );
                    let sweep = set
                        .variants
                        .get(variant)
                        .and_then(|variant| variant.sweep.clone());
                    let at_attack_speed = set
                        .variants
                        .get(variant)
                        .is_some_and(|variant| variant.at_attack_speed);
                    let swing = LastSwing {
                        ability: source.clone(),
                        variant,
                        began: now,
                        rate: if at_attack_speed { rate } else { 1.0 },
                    };
                    (variant, sweep, swing)
                }
            };
            reach = reach.with_sweep(sweep);
            trace!(session = %session, ability = %source, variant, hit = ?timed.map(|t| t.hit), "a swing's variant");
            if let Some(member) = self.members.get_mut(&session) {
                member.swing = Some(swing);
            }
        }
        match strike {
            Strike::Swing { yaw } => Strike::Melee {
                yaw,
                reach,
                ability: false,
            },
            Strike::Ability if !reach.on_bone || reach.sweep.is_some() => Strike::Melee {
                yaw,
                reach,
                ability: true,
            },
            other => other,
        }
    }

    /// The hits of `tool` on the blocks `reach` reaches for `session`'s player, as libretrv-world
    /// decides them ([`Registry::attack_blocks`]): shown to every player of its world, and what
    /// they wear out taken away.
    fn hit_by(&mut self, session: SessionId, reach: AttackReach, tool: BlockTool, now: Instant) {
        let Some(world) = self.registry.world_of(session) else {
            return;
        };
        match self.registry.attack_blocks(session, reach, tool, now) {
            Ok(hits) => {
                trace!(
                    session = %session,
                    power = tool.power,
                    damage = tool.damage,
                    hits = hits.events.len(),
                    worn = hits.worn_out.len(),
                    "an attack's hits on blocks"
                );
                self.route(hits.events, None);
                let worn: Vec<_> = hits.worn_out.into_iter().map(|pos| (pos, tool)).collect();
                if !worn.is_empty() {
                    self.take_worn(world, session, &worn, now);
                }
            }
            Err(error) => {
                trace!(session = %session, %error, "an attack's hits on blocks not taken")
            }
        }
    }

    /// The blocks `worn` that an attack, a mount, a bullet or a blast wore out, each with its
    /// tool, go (module docs): libretrv-world's edits to air, then what they give, the build bag's
    /// items in one change ([`Registry::break_blocks`]); every player learns of the changes
    /// through their events, and the hitter gets the cells as the world now holds them, in one
    /// show.
    fn take_worn(
        &mut self,
        world: WorldId,
        session: SessionId,
        worn: &[(BlockPos, BlockTool)],
        now: Instant,
    ) {
        match self.registry.break_blocks(session, worn, now) {
            Ok(broken) => {
                for (taken, (_, tool)) in broken.taken.into_iter().zip(worn) {
                    debug!(
                        session = %session,
                        power = tool.power,
                        gone = taken.as_ref().is_ok_and(|applied| applied.change.is_some()),
                        "a block worn out by an attack, a mount, a bullet or a blast"
                    );
                    self.edit_done(session, taken);
                }
                self.route(broken.events, None);
            }
            Err(error) => debug!(session = %session, %error, "worn-out blocks not taken"),
        }
        let cells: Vec<[i32; 3]> = worn.iter().map(|(pos, _)| pos.to_array()).collect();
        self.show_cells(&[session], world, &cells);
    }

    /// The placed object standing on `pos` in `world`.
    fn object_at(&self, world: WorldId, pos: [i32; 3]) -> Option<&ObjectView> {
        self.registry
            .instance(world)?
            .object_at(build::block_pos(pos))
    }

    /// A held item's object placed on `pos` ([`BuildRequest::PlaceObject`]): spawned from the prefab
    /// the item names, through libretrv-world's guard, one of the item taken from the build bag
    /// ([`Registry::place_held_object`]); every player of the world is shown it (route). A refused
    /// one gives the placer the cell back, as a refused block does.
    #[allow(clippy::too_many_arguments)] // the request's fields, its world, session and clock
    fn place_object(
        &mut self,
        store: &mut Store,
        world: WorldId,
        session: SessionId,
        at: [f32; 3],
        pos: [i32; 3],
        item: &[u8],
        orientation: i64,
    ) {
        let object = std::str::from_utf8(item)
            .ok()
            .and_then(|item| self.registry.content().objects.item(item).cloned());
        let Some(object) = object else {
            debug!(session = %session, "the held item places no object; the placer gets the cell back");
            self.show_cells(&[session], world, &[pos]);
            return;
        };
        if !build::within_reach(at, pos) {
            debug!(session = %session, "object placement out of reach; the placer gets the cell back");
            self.show_cells(&[session], world, &[pos]);
            return;
        }
        if let Some(rule) = self.placement_refused(session, item, pos) {
            debug!(session = %session, rule, "object placement against its placement rules; the placer gets the cell back");
            self.show_cells(&[session], world, &[pos]);
            return;
        }
        let rotation = build::quarter_turns(orientation);
        // A Delve Gateway stands live in its placer's lot (`delves::gateway`).
        let gateway = (&object, build::block_pos(pos), rotation);
        if self.place_gateway(store, world, session, gateway) {
            return;
        }
        match self.registry.place_held_object(
            store,
            session,
            &object,
            build::block_pos(pos),
            rotation,
        ) {
            Ok(placement) => {
                self.registry.forget_wear(world, build::block_pos(pos));
                debug!(session = %session, object = %placement.object.id, "object placed");
                self.route(placement.events, None);
            }
            Err(error) => {
                match &error {
                    WorldError::EditRejected(rejection) => {
                        debug!(
                            session = %session,
                            reason = %rejection.reason,
                            "object placement refused; the placer gets the cell back"
                        );
                        self.count_desync("edit_put_back");
                    }
                    other => warn!(session = %session, error = %other, "object placement failed"),
                }
                self.show_cells(&[session], world, &[pos]);
            }
        }
    }

    /// The block tool broke the placed object on `pos` at `now` (module docs): its owner takes it
    /// away (not audited) and gets its item back ([`Registry::remove_object`]); an admin takes
    /// anyone's, audited as the server naming the account, for nothing. Anyone else's break
    /// leaves it, and the breaker gets the cell it holds back.
    fn break_object(
        &mut self,
        store: &mut Store,
        world: WorldId,
        session: SessionId,
        pos: [i32; 3],
        now: Instant,
    ) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let Some(object) = self.object_at(world, pos).cloned() else {
            return;
        };
        self.registry.forget_wear(world, build::block_pos(pos));
        if object.owner == Some(account) {
            match self
                .registry
                .remove_object(store, session, build::block_pos(pos), now)
            {
                Ok(removal) => {
                    debug!(session = %session, object = %object.id, "object picked up by its owner");
                    self.route(removal.events, None);
                    return;
                }
                Err(error) => {
                    debug!(session = %session, %error, "the owner's pick-up was refused");
                    self.count_refused(&error);
                }
            }
        }
        if self.admins.contains(&account) {
            // The store's form for an account in the audit log.
            let note = format!("broken with the block tool by account:{}", account.0);
            match self.registry.admin_remove_objects(
                store,
                Actor::server(),
                world,
                &[object.id],
                Some(&note),
            ) {
                Ok(removed) => {
                    debug!(session = %session, object = %object.id, "object taken by an admin");
                    self.route(removed.events, None);
                }
                Err(error) => warn!(%error, "an admin's pick-up failed"),
            }
        } else {
            // The client took the cell the object holds away itself: it gets it back.
            debug!(session = %session, "not the player's object; it stays");
            self.show_cells(&[session], world, &[pos]);
        }
    }

    /// A framework placed by a build request ([`build`]'s frameworks), `held` the item, its
    /// blueprint's name and the blueprint as read: its blocks planned as a stamp's
    /// ([`crate::world::stamp::plan_stamp`]) with the model origin on `pos`, turned by `rotation`,
    /// and built by libretrv-world ([`Registry::build_framework`]), one item from the build bag.
    /// Refused whole, the placer getting the cell back, out of reach, against the item's placement
    /// rules, without its blueprint, past a stamp's size or where a cell is refused. The
    /// blueprint's objects are left out (ours).
    fn build_framework(
        &mut self,
        world: WorldId,
        session: SessionId,
        at: [f32; 3],
        pos: [i32; 3],
        (item, name, blueprint): (&[u8], &str, Option<&crate::world::stamp::Loaded>),
        rotation: i64,
    ) {
        use crate::world::stamp;
        let refused = |host: &mut Self, why: &str| {
            debug!(session = %session, name, why, "a framework refused; the placer gets the cell back");
            host.show_cells(&[session], world, &[pos]);
        };
        let Some(blueprint) = blueprint else {
            return refused(self, "its blueprint does not read");
        };
        if !build::within_reach(at, pos) {
            return refused(self, "out of reach");
        }
        if self.placement_refused(session, item, pos).is_some() {
            return refused(self, "against its placement rules");
        }
        let turn = stamp::framework_turn(rotation);
        let catalog = &self.registry.content().blocks;
        let Ok(plan) = stamp::plan_stamp(&blueprint.0, pos, turn, catalog) else {
            return refused(self, "too large or out of range");
        };
        let path = String::from_utf8_lossy(item);
        let built =
            (self.registry).build_framework(session, build::block_pos(pos), &path, &plan.cells);
        match built {
            Ok((events, placed)) => {
                let (placed, objects) = (placed.len(), plan.objects.len());
                debug!(session = %session, name, placed, objects, "a framework built");
                self.route(events, None);
            }
            Err(error) => {
                debug!(session = %session, name, %error, "a framework refused; the placer gets the cell back");
                self.show_cells(&[session], world, &[pos]);
            }
        }
    }

    /// Tells `session`'s player that its club's world's garden is full, the client's own text of
    /// placement bit 0x04 (FACT `$PlaceableNotWhenAtMaxGardening`; ours that trvd sends it, as its
    /// count holds sprouts, which the client's does not).
    fn max_gardening_told(&mut self, session: SessionId) {
        let line = protocol::keyed_world_line(MAX_GARDENING, &[]);
        self.deliver_frame(session, vec![line], Delivery::Reliable);
    }

    /// The first of the placement rules of the held item at `item` (its 0x64 section 1 field 4)
    /// that refuses it at `pos` for `session`'s player, as its bit
    /// ([`libretrv_world::placement_rules`]; the client checks them first, so trvd's refusal is
    /// silent).
    fn placement_refused(&self, session: SessionId, item: &[u8], pos: [i32; 3]) -> Option<i64> {
        let path = std::str::from_utf8(item).ok()?;
        let rules = self.registry.content().items.get(path)?.placement_rules;
        (rules != 0)
            .then(|| {
                self.registry
                    .placement_refusal(session, build::block_pos(pos), rules)
            })
            .flatten()
    }

    /// How many cells a dragged line of the held item at `item`, which places `block`, may place
    /// for `session`'s player (crate::world::build, FACT 457 `FUN_14077ef20`): its build bag's
    /// count of it, at most [`build::MAX_LINE`]; at most 1 for a block of [`build::SINGLE_KIND`]
    /// or an item with [`build::SINGLE_COMPONENT`].
    fn line_cap(&self, session: SessionId, item: &[u8], block: Option<BlockId>) -> usize {
        let path = String::from_utf8_lossy(item);
        let content = self.registry.content();
        let kind = block.and_then(|block| content.blocks.material(block));
        let single = kind.is_some_and(|m| m.block_type == i64::from(build::SINGLE_KIND))
            || (content.items.get(&path)).is_some_and(|def| def.has(build::SINGLE_COMPONENT));
        let held = self.registry.held_count(session, &path);
        let cap = usize::try_from(held).map_or(build::MAX_LINE, |held| held.min(build::MAX_LINE));
        if single { cap.min(1) } else { cap }
    }

    /// A block placed by a build request from the held item at `item`, its cell's data word
    /// carrying the building tool's bits `tool` ([`build::placed_word`]): libretrv-world's edit,
    /// which takes one from the build bag ([`Registry::place_held_block`]) and ends any wear of
    /// the cell when it changes it; the others learn of a change through its events
    /// ([`WorldHost::route`]), and the editor gets the cell as the world now holds it
    /// ([`WorldHost::edited`]).
    fn place_block(
        &mut self,
        world: WorldId,
        session: SessionId,
        pos: [i32; 3],
        block: BlockId,
        item: &[u8],
        tool: u32,
    ) {
        // `block` came from this path, so it is UTF-8.
        let item = String::from_utf8_lossy(item);
        // The building tool's rotation and value in the cell's data word (crate::world::build).
        let material = self.registry.content().blocks.material(block);
        let cell = material.and_then(libretrv_world::material_cell);
        let word = cell
            .map(|cell| build::placed_word(cell.data, tool))
            .filter(|word| cell.is_some_and(|cell| cell.data != *word));
        let placed = self.registry.place_held_block(
            session,
            build::block_pos(pos),
            Block::Palette(block),
            &item,
            word,
        );
        if placed
            .as_ref()
            .is_ok_and(|applied| applied.change.is_some())
        {
            self.registry.forget_wear(world, build::block_pos(pos));
        }
        if let Err(WorldError::EditRejected(refused)) = &placed
            && refused.reason == RejectReason::GardenFull
        {
            self.max_gardening_told(session);
        }
        self.edited(world, session, pos, placed);
    }

    /// The block tool takes the block at `pos` away, confirmed broken by the client or worn out
    /// (module docs): libretrv-world's edit to air, with the last hit of the rest of the block's
    /// health before the change ([`Registry::break_block`]), and what the block gives for the
    /// player at `now`; every player learns of the hit and the others of the change through its
    /// events, and the editor gets the cell as the world now holds it ([`WorldHost::edited`]).
    fn take_block(&mut self, world: WorldId, session: SessionId, pos: [i32; 3], now: Instant) {
        let taken = self
            .registry
            .break_block(session, build::block_pos(pos), self.tool, now);
        self.edited(world, session, pos, taken);
    }

    /// Sends what a block edit of a build request did: its events, as the encode table makes them
    /// ([`WorldHost::route`]), and to the editor the cell at `pos` as the world now holds it,
    /// whether the edit changed it, changed nothing or was refused.
    fn edited(
        &mut self,
        world: WorldId,
        session: SessionId,
        pos: [i32; 3],
        edit: Result<EditApplied, WorldError>,
    ) {
        self.edit_done(session, edit);
        self.show_cells(&[session], world, &[pos]);
    }

    /// Routes the events of `session`'s block edit `edit` ([`WorldHost::route`]), or logs why it
    /// did nothing.
    fn edit_done(&mut self, session: SessionId, edit: Result<EditApplied, WorldError>) {
        self.count_edit(session, edit.as_ref().ok());
        match edit {
            Ok(applied) => {
                self.route(applied.events, None);
            }
            Err(WorldError::EditRejected(rejection)) => {
                debug!(
                    session = %session,
                    reason = %rejection.reason,
                    "block edit refused; the editor gets the block back"
                );
                self.count_desync("edit_put_back");
            }
            Err(error) => debug!(session = %session, %error, "block edit not done"),
        }
    }

    /// The stored edits of `world` the player of `session` has not seen: those in the columns it
    /// holds ([`libretrv_world::Instance::has_column`]: all of them without streaming), nearest
    /// first, at most [`build::MAX_ENTRY_EDITS`] (module docs). The entry's map data does not hold
    /// them; a column the host sends later does.
    fn send_stored_edits(&mut self, session: SessionId, world: WorldId) {
        let Some(instance) = self.registry.instance(world) else {
            return;
        };
        if instance.edit_count() == 0 {
            return;
        }
        let Some(at) = instance.player(session).map(|view| view.position) else {
            return;
        };
        let mut positions: Vec<[i32; 3]> = instance
            .edits()
            .into_iter()
            .filter(|change| instance.has_column(session, change.pos))
            .map(|change| change.pos.to_array())
            .collect();
        if positions.is_empty() {
            return;
        }
        let away = |pos: &[i32; 3]| {
            (0..3)
                .map(|i| {
                    let d = f64::from(pos[i]) + 0.5 - f64::from([at.x, at.y, at.z][i]);
                    d * d
                })
                .sum::<f64>()
        };
        positions.sort_by(|a, b| away(a).total_cmp(&away(b)).then(a.cmp(b)));
        positions.truncate(build::MAX_ENTRY_EDITS);
        debug!(
            session = %session,
            edits = positions.len(),
            "stored block edits sent with the map data"
        );
        self.show_cells(&[session], world, &positions);
    }

    // game actions (crate::world::actions)

    /// Delivers the frames of an action of `from`'s player to the other players of its world
    /// within the interest radius of where libretrv-world last placed it (module docs), in order,
    /// each frame whole.
    pub(crate) fn relay(&mut self, from: SessionId, frames: Vec<(Vec<RawMessage>, Delivery)>) {
        let Some(world) = self.registry.world_of(from) else {
            trace!(session = %from, "relay from a player no longer in a world");
            return;
        };
        let Some(instance) = self.registry.instance(world) else {
            return;
        };
        let Some(origin) = instance.player(from).map(|view| view.position) else {
            return;
        };
        let radius = instance.config().interest_radius.map(f64::from);
        let from_entity = self.members.get(&from).map_or(0, |member| member.entity.0);
        let to: Vec<SessionId> = instance
            .players()
            .filter(|(session, view)| {
                *session != from
                    && radius.is_none_or(|radius| {
                        origin.distance_squared(view.position) <= radius * radius
                    })
            })
            .map(|(session, _)| session)
            .filter(|session| self.shown_to(from_entity, *session))
            .collect();
        for (frame, delivery) in frames {
            for &session in &to {
                self.deliver_frame(session, frame.clone(), delivery);
            }
        }
    }

    // delivery

    /// Delivers libretrv-world's events as the encode table makes them ([`WorldHost::encode`]):
    /// each frame on the connection and with the delivery the table names, but the frames for the
    /// world connection of `newcomer`, which are returned for its join to send. An event about a
    /// player reaches only the players it is shown to ([`WorldHost::shown_to`]: the hidden-puppet
    /// rule, a delivery policy). After the events, each recipient gets one update per holder of the
    /// fuel pools they changed, as the official frame ends with the holder's update (OBSERVED),
    /// and then each holder's fuel pickers follow
    /// ([`WorldHost::follow_fuel_picks`]). Before the events go the trade ends that a removal of a
    /// post or a player queued ([`WorldHost::send_trade_ends`]).
    fn route(&mut self, events: Vec<Outgoing>, newcomer: Option<SessionId>) -> Vec<Direct> {
        // The trade ends a removal made go first, before its despawns (`trade`).
        self.send_trade_ends();
        let mut direct = Vec::new();
        // Each player's arrival, built once for all it goes to.
        let mut arrivals: HashMap<EntityId, Option<RawMessage>> = HashMap::new();
        let mut fuel: BTreeMap<(SessionId, u64), BTreeMap<u32, protocol::FuelEntry>> =
            BTreeMap::new();
        // When each holder's pools were last written, which its pickers follow at.
        let mut written: BTreeMap<u64, Instant> = BTreeMap::new();
        // An equip's look, once for each player whose gear changed (`EquipmentChanged`).
        let mut looks = encode::Looks::new();
        // The players sent `TeleportTo` by these events, and where: their columns follow
        // (`mapdata`'s "Teleports").
        let mut teleported: Vec<(SessionId, [f32; 3])> = Vec::new();
        // The players who died, by their own copy of the death, and their killers.
        let mut died: Vec<(SessionId, EntityId)> = Vec::new();
        // An asset-form delve birth activated in its own batch: the adds the batch made on it
        // ride in its activation, held here until it comes (`encode`'s `activation_with_adds`;
        // OBSERVED delves capture, 41 of 41). No other world's mob is activated in its birth's
        // batch.
        let mut riding = riding_births(&events);
        let mut held: HashMap<(SessionId, EntityId), Vec<(WorldEvent, u64)>> = HashMap::new();
        // And a cast's begin's and reset's, the pole in the hand or gone (`encode`'s
        // `FishingState`).
        for out in &events {
            self.note_companions(out);
            let changed = match &out.event {
                WorldEvent::EquipmentChanged { player, .. }
                | WorldEvent::FishingState {
                    player,
                    state: 0 | 1,
                } => Some(*player),
                _ => None,
            };
            if let Some(player) = changed
                && !looks.contains_key(&player.0)
            {
                let change = self.look_change(player);
                looks.insert(player.0, change);
            }
        }
        for Outgoing { to, event } in events {
            if let Some(about) = event_subject(&event)
                && !self.shown_to(about, to)
            {
                continue;
            }
            self.count(to, &event);
            if let WorldEvent::PlayerDied { victim, killer, .. } = &event
                && self.members.get(&to).is_some_and(|m| m.entity == *victim)
            {
                died.push((to, *killer));
            }
            self.note_quest_end(to, &event);
            if let WorldEvent::ObjectiveChanged { player, change } = &event
                && self
                    .members
                    .get(&to)
                    .is_some_and(|member| member.entity == *player)
            {
                self.objective_effect(to, change);
            }
            if let WorldEvent::PowerRankChanged { .. } = event {
                self.log_stats(to);
            }
            // A binding told to its own player moves its `equipped` objectives, whatever request
            // made it (`golden_thread`).
            let own =
                |player: &EntityId| self.members.get(&to).is_some_and(|m| m.entity == *player);
            match &event {
                WorldEvent::EquipmentChanged {
                    player, bindings, ..
                } if own(player) => {
                    let bindings = bindings.clone();
                    self.slots_bound(to, &bindings);
                }
                WorldEvent::Loadout(libretrv_world::geode::loadout::LoadoutEvent::Bound {
                    player,
                    bindings,
                    ..
                }) if own(player) => {
                    let bindings: Vec<(i64, i64)> = (bindings.iter())
                        .filter_map(|&(slot, global)| Some((i64::try_from(slot).ok()?, global)))
                        .collect();
                    self.slots_bound(to, &bindings);
                }
                _ => {}
            }
            // Its connection keeps the player's rides to it (`actions`).
            if let WorldEvent::RideBlocked { on, .. } = event
                && let Some(member) = self.members.get(&to)
            {
                member.inbox.block_rides(on);
            }
            if let WorldEvent::FuelChanged {
                entity,
                kind,
                old,
                new,
                at,
            } = event
            {
                let held = fuel.entry((to, entity.0)).or_default();
                let entry = held.entry(kind).or_insert_with(|| self.fuel_entry(kind));
                let changed = old != new;
                entry.amount = changed.then_some(new).or(entry.amount);
                entry.at = at.map(|at| self.world_time_at(to, at)).or(entry.at);
                written.extend(at.map(|at| (entity.0, at)));
            }
            // A quiet drop's entry goes back to 0.
            if let WorldEvent::FuelDropped { entity, kind, .. } = event {
                let held = fuel.entry((to, entity.0)).or_default();
                let entry = held.entry(kind).or_insert_with(|| self.fuel_entry(kind));
                entry.amount = Some(0.0);
            }
            if let WorldEvent::PlayerSpawned(view) = &event {
                // The others present, for a newcomer: built off the world's thread, before it is
                // sent anything else (`Direct`).
                if Some(to) == newcomer {
                    let arrival = self.arrival_of(view).map(Box::new);
                    direct.extend(arrival.map(Direct::Arrival));
                    continue;
                }
                let arrival = arrivals.entry(view.entity).or_insert_with(|| {
                    let arrival = self.arrival_of(view)?;
                    arrival.build()
                });
                if let Some(arrival) = arrival.clone() {
                    self.deliver_frame(to, vec![arrival], Delivery::Reliable);
                }
                continue;
            }
            let told_size = self.note_told(to, &event);
            match &event {
                WorldEvent::EffectAdded { holder, .. } if riding.contains(&(to, *holder)) => {
                    if let Some(size) = told_size {
                        held.entry((to, *holder)).or_default().push((event, size));
                    }
                    continue;
                }
                WorldEvent::MobActivated { mob, fighting } if riding.remove(&(to, *mob)) => {
                    let adds: Vec<_> = (held.remove(&(to, *mob)).unwrap_or_default().iter())
                        .filter_map(|(add, size)| Some((encode::birth_effect(add)?, *size)))
                        .collect();
                    let update = (!adds.is_empty())
                        .then(|| self.activation_with_adds(to, *mob, *fighting, &adds))
                        .flatten();
                    if let Some(update) = update {
                        if Some(to) == newcomer {
                            direct.push(Direct::Message(update));
                        } else {
                            self.deliver_frame(to, vec![update], Delivery::Reliable);
                        }
                        continue;
                    }
                }
                _ => {}
            }
            let own = self.members.get(&to).map(|member| member.entity);
            teleported.extend(
                own.and_then(|own| teleport_of(&event, own))
                    .map(|at| (to, at)),
            );
            let mut frames = self.encode(&event, to, &looks, told_size);
            if frames.is_empty() {
                trace!(event = event_kind(&event), "no wire form for this event");
            }
            // A gated object's spawn carries its client's own entry (`visibility`), a store's
            // its activation and reset (`merchants`).
            match &event {
                WorldEvent::ObjectPlaced(object) if !frames.is_empty() => {
                    let flag = self.gate_placed(to, object);
                    let store = self.store_shown(to, object);
                    let spawn = frames
                        .iter_mut()
                        .find(|(_, via)| matches!(via, Via::World(_)));
                    if let Some((frame, _)) = spawn {
                        frame.extend(store);
                        frame.extend(flag);
                    }
                }
                WorldEvent::ObjectRemoved {
                    entity: Some(entity),
                    ..
                } => self.gate_gone(to, entity.0),
                _ => {}
            }
            for (frame, via) in frames {
                match via {
                    Via::World(_) if Some(to) == newcomer => {
                        direct.extend(frame.into_iter().map(Direct::Message));
                    }
                    Via::World(delivery) => self.deliver_frame(to, frame, delivery),
                    Via::Map(delivery) => self.send_map(to, frame, delivery),
                }
            }
        }
        // Adds whose activation did not come, on their own as any.
        for ((to, _), adds) in held {
            for (event, size) in adds {
                for (frame, via) in self.encode(&event, to, &looks, Some(size)) {
                    match via {
                        Via::World(_) if Some(to) == newcomer => {
                            direct.extend(frame.into_iter().map(Direct::Message));
                        }
                        Via::World(delivery) => self.deliver_frame(to, frame, delivery),
                        Via::Map(delivery) => self.send_map(to, frame, delivery),
                    }
                }
            }
        }
        let own = |(to, holder): &(SessionId, u64)| {
            let member = self.members.get(to);
            member.is_some_and(|member| member.entity.0 == *holder)
        };
        let holders: Vec<(SessionId, Option<Instant>)> = fuel
            .keys()
            .filter(|key| own(key))
            .map(|&(session, holder)| (session, written.get(&holder).copied()))
            .collect();
        // The count a flask fed by a changed pool shows, in the same update (`flask`).
        let mut bars: BTreeMap<u64, Option<Vec<u8>>> = BTreeMap::new();
        for ((to, holder), held) in fuel {
            let kinds: Vec<u32> = held.keys().copied().collect();
            let bar = bars
                .entry(holder)
                .or_insert_with(|| self.charges_patch(holder, &kinds));
            let entries: Vec<protocol::FuelEntry> = held.into_values().collect();
            let update = protocol::fuel_update(holder, &entries, bar.clone());
            let update = update.inspect_err(|error| error!(%error, "a fuel update failed"));
            match update {
                Ok(update) if Some(to) == newcomer => direct.push(Direct::Message(update)),
                Ok(update) => self.deliver_frame(to, vec![update], Delivery::Reliable),
                Err(_) => {}
            }
        }
        for (session, at) in holders {
            self.follow_fuel_picks(session, at.unwrap_or_else(Instant::now));
        }
        for (session, at) in teleported {
            self.send_burst(session, at);
        }
        // A PvP match counts its deaths and kills (`pvp`); a coin game brings its dead back
        // (`minigame`).
        for (victim, killer) in died {
            self.pvp_died(victim, killer);
            self.minigame_died(victim);
        }
        direct
    }

    /// After `session`'s player's fuel changed at `at`: each fuel picker on its bar whose pick
    /// changed tells its owner the tier it plays, or "" for none, after the event (FACT
    /// `FUN_1406dd2c0`, mode 1), and the picked use of what it played
    /// before ends as its end would, with no `CancelInteractionRPC` (FACT, the exe releases
    /// that use), its client stopping at the event; a pick that does not swing outlives its use's
    /// end here, and the engine drops a second end. For a class in [`actions::ENGINE_CLASSES`]
    /// alone.
    fn follow_fuel_picks(&mut self, session: SessionId, at: Instant) {
        let engine = self.engine_class(session);
        let bar = self.usable_bar(session).filter(|_| engine);
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (entity, picked, was) = (member.entity, member.picked, member.fuel_picks.clone());
        let (mut told, mut frame, mut ended) = (BTreeMap::new(), Vec::new(), None);
        for (path, id) in bar.unwrap_or_default() {
            let use_ = self.registry.content().abilities.get(&path);
            let Some(fuel) = use_.filter(|use_| use_.fuel_pick().is_some()) else {
                continue;
            };
            let now = self.fuel_reached(session, &path).pop();
            if now.as_ref() != was.get(&path) {
                let tier = now.as_deref().unwrap_or_default();
                frame.push(protocol::active_interactable(entity.0, id, tier));
                let played = |use_: &PickedUse| Some(use_.slot) == fuel.slot_type;
                ended = picked.filter(played).or(ended);
            }
            told.extend(now.map(|now| (path, now)));
        }
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        member.fuel_picks = told;
        member.picked.take_if(|_| ended.is_some());
        if !frame.is_empty() {
            self.deliver_frame(session, frame, Delivery::Reliable);
        }
        if let Some(PickedUse { counter, .. }) = ended {
            let end = AbilityInput::End {
                counter,
                path: String::new(),
                until: None,
            };
            let events = self.registry.ability_input(session, end, at);
            self.route(events, None);
        }
    }

    /// Logs `session`'s player's power rank and its stats as its client computes them, each as a
    /// whole number (`libretrv_world::stats::StatSheet::integer`), the stats the base and the
    /// modifiers leave at 0 and its maximum health (stat 2) left out: for the check against the
    /// client's HUD and character sheet.
    fn log_stats(&self, session: SessionId) {
        let Some(stats) = self.registry.stats(session) else {
            return;
        };
        let shown: Vec<String> = (0..libretrv_world::stats::STAT_COUNT)
            .filter(|&stat| stat != libretrv_world::stats::MAX_HEALTH)
            .map(|stat| (stat, stats.integer(stat)))
            .filter(|&(_, value)| value != 0)
            .map(|(stat, value)| format!("{stat}:{value}"))
            .collect();
        info!(
            session = %session,
            power_rank = stats.power_rank(),
            modifiers = stats.modifiers().len(),
            stats = %shown.join(" "),
            "the player's stats"
        );
    }

    /// Whether the player of `to` is told of the player entity `about`: always, unless `about` is
    /// a hidden puppet's, which only puppets are told of.
    fn shown_to(&self, about: u64, to: SessionId) -> bool {
        !self.hidden.contains(&about) || self.is_puppet(to)
    }

    /// Whether `session` is a puppet's.
    fn is_puppet(&self, session: SessionId) -> bool {
        self.members
            .get(&session)
            .is_some_and(|member| matches!(member.seat, Seat::Puppet { .. }))
    }

    /// The maximum health players get at their entry ([`WorldHost::set_player_health`]); each
    /// player's own health is libretrv-world's ([`Registry::player_health`]).
    #[cfg(test)]
    pub(crate) fn player_health(&self) -> f64 {
        self.player_health
    }

    /// Queues `frame` for `to`'s world connection; in an engine pass, holds its messages for the
    /// pass's frame ([`WorldHost::route_engine`]).
    fn deliver_frame(&mut self, to: SessionId, frame: Vec<RawMessage>, delivery: Delivery) {
        let messages = frame.into_iter().map(|message| (message, delivery));
        match &mut self.pass {
            Some(pass) => pass.entry(to).or_default().world.extend(messages),
            None => self.deliver(to, messages.collect()),
        }
    }

    /// Hands `messages` to `to`'s world outbox now ([`Lane::send`]).
    fn deliver(&mut self, to: SessionId, messages: Vec<(RawMessage, Delivery)>) {
        let Some(member) = self.members.get_mut(&to) else {
            trace!(session = %to, "event for a player no longer in a world");
            return;
        };
        let pushed = member.world.send(messages);
        member.note(WORLD, pushed);
    }

    /// Queues `frame` for the map-data connection of `to`'s player, after the entry's map data;
    /// in an engine pass, holds its messages for the pass's frame ([`WorldHost::route_engine`]).
    /// Puppets have none, and a frame for them is dropped.
    pub(crate) fn send_map(&mut self, to: SessionId, frame: Vec<RawMessage>, delivery: Delivery) {
        let Some(pass) = &mut self.pass else {
            return self.push_map(to, frame.into_iter().map(|m| (m, delivery)).collect());
        };
        let held = pass.entry(to).or_default();
        match delivery {
            Delivery::Lossy => held.damage.extend(frame),
            Delivery::Reliable => held.changes.extend(frame),
        }
    }

    /// Hands `messages` to `to`'s map-data outbox now ([`WorldHost::send_map`]).
    fn push_map(&mut self, to: SessionId, messages: Vec<(RawMessage, Delivery)>) {
        let Some(member) = self.members.get_mut(&to) else {
            trace!(session = %to, "map data for a player no longer in a world");
            return;
        };
        let Some(map) = &mut member.map else {
            return;
        };
        let pushed = map.send(messages);
        member.note(MAP_DATA, pushed);
    }

    fn current_rotation(&self, session: SessionId) -> Option<Rotation> {
        let world = self.registry.world_of(session)?;
        Some(self.registry.instance(world)?.player(session)?.rotation)
    }
}

#[cfg(test)]
pub(crate) mod tests;

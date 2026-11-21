//! Puppets: players troved runs itself, for testing a world without a game client.
//!
//! A puppet enters a world through the world host like a real player ([`super::host::WorldHost`]):
//! it has an account, an entity, a position in trove-world and an outbox, so mobs see it, chase it
//! and hit it, and its strikes go through the same [`super::host::Strike`] path as a client's.
//! What the host sends it is read as a client would read it, and kept as a [`PuppetReport`]:
//! message counts by name, its health, the mobs it was shown and what became of them, and the hits
//! it dealt and took. A mob's AI state is read from its updates through trove-entity's reader, as
//! trove-world names the states ([`mob_state`]). The admin endpoint drives it (`trovectl puppet
//! ...`, [`PuppetAction`]).
//!
//! A puppet is hidden by default: the real players of its world are not told of it, so a test
//! never shows them a player entity troved builds (the others' view of it,
//! [`crate::world::content::HubEntry::others_entity`]: a built player's projected own entity,
//! which the real client showed at owner check O1 of docs/refactor.md). A visible one is shown and
//! moves for them like another player, under its `puppet.add` name when given, else its account's
//! display name, with the ability ids troved gives it as it gives a client's own entity.
//!
//! What the others see of a puppet is what they see of a client: its moves (the host's movement
//! relay, `SetVelocity` among it) and its movement keys, forward while it walks
//! ([`protocol::input_update`], from which the client animates its walk), its facing, its swings and
//! abilities as `BeginInteraction` with the id its entity gives the ability and `EndInteraction`
//! (s7-net-events section 7.4), its jumps (section 6) and its emotes (`StartEmote`,
//! [`protocol::EMOTES`]).
//!
//! A puppet walks by the client's own motion rules ([`super::walker`]), over the blocks of its
//! world ([`host::WorldHost::walk`]). A client simulates another player itself from its movement
//! keys, facing and jumps, so a puppet's forward key, facing and jumps go to the others reliably,
//! in one frame, when its walker takes them, and its moves only correct a little drift. It speeds
//! up and slides to a stop as a player does, falls, climbs a step of a block and steps down one,
//! and steers as one: it sets off for a goal, lets go of forward where its slide ends there, turns
//! only past 5° ([`TURN_STEP`]), jumps when a block too high to climb stops it, and following a
//! player it waits until the player is a step away ([`FOLLOW_SLACK`]). The owner saw the puppet of
//! before, which moved in steps of 0.8 blocks at full speed, showed a new facing at most every
//! 0.25 s and crept toward the followed player's height, snap back to its path when it followed
//! the owner in circles, rubber-band at each small step and on stairs, and jitter after jumping
//! off a ledge (2026-10-23; docs/research/s10-remote-player-motion.md).
//!
//! Its chat lines (`say`) go to the real players it is shown to on their AS connections
//! ([`crate::sessions::Session::post_line`]) as a player's line ([`protocol::player_line`]); on the
//! say channel their clients show it over the puppet's head when they are within 40 blocks of it,
//! and do not show it at all otherwise (FACT, the client's chat handler). A line is never logged. A
//! class switch (`class`) is stored for its account as a client's is; a class the account does not
//! own is granted to it first, as a store purchase grants one.
//!
//! A puppet that dies (a mob's or a PvP hit, `trove_world::combat`) stands still, and once its
//! respawn is allowed asks for it as a client's death screen does (`RequestImmediateRespawn`,
//! [`crate::world::host::WorldHost::respawn`]); it comes back at the spawn.
//!
//! A puppet's account must be an allowed local account that is not in a world. Puppets live in
//! troved's memory only and end with it.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{OwnedMutexGuard, mpsc, oneshot};
use tokio::time::Instant;
use tracing::{debug, info};
use trove_codec::RawMessage;
use trove_codec::generated::exe_103_457 as wire;
use trove_codec::typed::Message;
use trove_content::tables::{
    BLINK_USE, BREATH_USE, CHARGED_THROW_USE, CHARGED_USE, FAN_USE, GRAPPLE_USE, MULTISHOT_USE,
    SHOOTER_USE, SUMMON_USE, THROWER_USE, UseKind, prefab_key,
};
use trove_entity::{UpdateView, Val, wires};
use trove_store::{AccountId, WorldId};
use trove_world::{EntityId, MobState, ObjectCatalog, SessionId};

use super::actions::{
    self, Actions, Answer, Context, EngineAbilities, FIRST_SWING, SWING_PERIOD, WorldClock,
};
use super::host::{self, Join, Seat, Strike, TickGate};
use super::inbox::Inbox;
use super::net_event::{self, MovementUpdate, Param};
use super::walker::{Inputs, Pilot, TURN_STEP, Walker};
use crate::chat;
use crate::net::lock;
use crate::protocol;
use crate::reading;
use crate::server::Shared;
use crate::store_actor::WorldHandle;
use crate::world::classes::CLASS_NUMBERS;

/// Puppets' sessions are numbered from here, far above the session registry's (which counts from
/// 1), so the two never meet in the world host.
const SESSION_BASE: u64 = 1 << 48;

/// Most puppets troved runs at once; ours.
pub(crate) const MAX_PUPPETS: usize = 8;

/// How often a puppet acts: steers its walker, swings, looks for its target; ours.
const DRIVE: Duration = Duration::from_millis(50);

/// How often a moving puppet tells the world where it is: the real client's `MovementUpdate`
/// cadence, 5 a second (OBSERVED, s1-gameplay-messages section 3.1).
const MOVE_PERIOD: Duration = Duration::from_millis(200);

/// A puppet's walking speed, in blocks per second: the speed the others' clients move a player of
/// troved's base stats at from its relayed movement keys, its MovementSpeed (stat 8, 80) × 0.1
/// (FACT, `FUN_140775c10`, and `FUN_1408f8eb0`, which smooths a position correction over
/// `error / (1.5 × max(5, stat 8 × 0.1))` seconds; mobs of stat 68 chased at the 6.8 OBSERVED in
/// S1). A slower puppet ran
/// ahead on the owner's client and was pulled back by each transform (2026-10-23).
const WALK_SPEED: f32 = 8.0;

/// A fighting or following puppet stops this near its target, in blocks; ours, inside the swing's
/// 3-block reach ([`host::SWING_REACH`]).
const CLOSE_IN: f32 = 1.8;

/// A following puppet that stands sets off again only when its target is this much further than
/// [`CLOSE_IN`], in blocks; ours: a small step of the target is not followed, as a player would
/// not (the owner saw a puppet rubber-band at each small step, 2026-10-23).
const FOLLOW_SLACK: f32 = 1.2;

/// A fighting puppet that stands walks to its mob again when the mob is this much further than
/// [`CLOSE_IN`], in blocks; ours.
const FIGHT_SLACK: f32 = 0.5;

/// A walking or wandering puppet sets off for a goal this far away or more, in blocks; ours.
const ARRIVED: f32 = 0.3;

/// A puppet that stands turns toward the player it follows when the player is this far off its
/// facing, in radians (30°); ours.
const FACE_SLACK: f32 = std::f32::consts::FRAC_PI_6;

/// A fighting puppet seeks mobs this near, in blocks; ours.
const FIGHT_RANGE: f32 = 40.0;

/// A shot leaves this high above the puppet's feet, in blocks; ours.
const SHOT_HEIGHT: f32 = 1.5;

/// A summon used by path without an aim aims this far ahead of the puppet, in blocks; ours.
const AIM_AHEAD: f32 = 5.0;

/// How far a puppet's charge (a 0x78 of movement 0) moves it each [`RUSH_PERIOD`] after its End,
/// in blocks, a `MovementUpdate` each; ours, 15 blocks a second, as no capture shows a charge's
/// pace yet (the knight's step KN9).
const RUSH_STRIDE: f32 = 1.5;

/// How often a puppet's charge moves it ([`RUSH_STRIDE`]); ours.
const RUSH_PERIOD: Duration = Duration::from_millis(100);

/// How long a ridden use waits for its copy's first move ([`Puppet::ride`]): a grapple's 0.5 s for
/// its origin and 1 s for its bite (lunarlancer step LL8), and a tick; ours.
const RIDE_WAIT: Duration = Duration::from_millis(1_600);

/// How many still polls of its copy end a ride ([`Puppet::ride`]); ours.
const RIDE_REST: u32 = 4;

/// The longest a puppet rides ([`Puppet::ride`]): a leap's 5 s and a little more; ours.
const RIDE_LONGEST: Duration = Duration::from_secs(6);

/// How long a puppet holds a channel's key (0x184) used by path before its End; ours, clear of the
/// Dracolyte's flame ticks at either rate (0.25 s and 0.2 s from 0.2 s, its step DR11).
const CHANNEL_HOLD: Duration = Duration::from_millis(1_100);

/// The barrel of a shooter's `SetProjectileOrigin` (OBSERVED: 2 in 116 of 116 of the ice mage's,
/// docs/research/abilities-icemage.md section 3.3).
const BARREL: i64 = 2;

/// Most message names a puppet counts; more are counted as `(other)`; ours.
const MAX_NAMES: usize = 256;

/// Commands waiting for a puppet; ours.
const COMMANDS: usize = 8;

/// How long the others are shown a puppet's ability or shot before its `EndInteraction`; ours,
/// within the official holds of 0.02 to 12.6 s (s7-net-events section 7.1).
const ABILITY_SHOWN: Duration = Duration::from_millis(300);

/// How long after a jump's begin its `EndJumpWithId` goes out: the key's release, a median of
/// 160 ms in S1 (OBSERVED, s7-net-events section 6).
const JUMP_KEY: Duration = Duration::from_millis(160);

/// The movement keys of walking forward, bit 0 of `SetInput`'s keys (OBSERVED, s7-net-events
/// section 5.3).
const FORWARD: i64 = 1;

/// The key of the basic attack held down, bit 4 of `SetInput`'s keys: the official server relayed
/// it to the others with the attacker's input, rising with each relayed `BeginInteraction` of a
/// held attack (58 of 58) and falling mostly with its `EndInteraction` (OBSERVED in capture c1 of
/// 2026-10-23, s7-net-events section 3.5); the others' clients swing the attacker from it.
const ATTACK_KEY: i64 = 16;

/// How often a dead puppet asks to respawn once it may; ours.
const RESPAWN_RETRY: Duration = Duration::from_millis(500);

/// Shortest and longest rest between two legs of a wander, in milliseconds; ours.
const WANDER_REST_MS: (u64, u64) = (1_000, 3_500);

/// What `puppet.add` asks for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PuppetSpec {
    /// The local account the puppet plays: allowed, and not in a world.
    pub(crate) account: AccountId,
    /// The world it enters; the hub when `None`.
    pub(crate) world: Option<WorldId>,
    /// The name shown to the others when visible; the account's display name when `None`.
    pub(crate) name: Option<String>,
    /// Whether the real players of its world see it.
    pub(crate) visible: bool,
}

/// What a puppet is told to do (`puppet.act`). Angles are in degrees, yaw 0 facing +z and 90
/// facing +x, as the client's `SetInput` yaw.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PuppetAction {
    /// Walk to a point.
    Goto { to: [f32; 3] },
    /// Stand at a point at once.
    Teleport { to: [f32; 3] },
    /// Turn to a yaw.
    Face { yaw_degrees: f32 },
    /// Stop walking, attacking and fighting.
    Stop,
    /// Hold the basic attack for a while, swinging where it faces.
    Attack { seconds: f32 },
    /// Use a class ability once: without a path the bar's class ability, struck at once; with
    /// the path of an ability on its bar, the inputs a real client sends for it, aimed at `aim`
    /// or ahead ([`Routing`]).
    Ability {
        path: Option<String>,
        aim: Option<[f32; 3]>,
    },
    /// Shoot once where it faces.
    Shoot,
    /// Seek the nearest living mob it was shown and fight it, then the next, until told to stop.
    Fight,
    /// Walk after an entity (a player or a mob), or a player by name.
    Follow { target: FollowTarget },
    /// Spawn mobs beside it, as an admin's `!spawn <mob> <count>`.
    Spawn { mob: String, count: usize },
    /// Remove the spawned mobs of its world, as `!despawn`.
    Despawn,
    /// Bring floor `floor`'s Titan beside it, as an admin's `!titan <floor> <difficulty>`.
    Titan {
        floor: u8,
        difficulty: trove_admin::TowerDifficulty,
    },
    /// Say a chat line to the real players it is shown to, on their say channel or, with
    /// `world`, their world channel. The text is never logged.
    Say { text: String, world: bool },
    /// Jump where it stands.
    Jump,
    /// Play the emote of `StartEmote` number `emote` ([`protocol::EMOTES`]) where it stands.
    Emote { emote: i64 },
    /// Switch to the class of file stem `class`.
    Class { class: String },
    /// Walk about at random within `radius` blocks of where it stands.
    Wander { radius: f32 },
    /// Equip the first piece of the prefab `prefab` it holds, as the client's `EquipItem` asks.
    Equip { prefab: String },
    /// Put the style `style` on (`on`) or take it off, as the collections window asks.
    Style { style: String, on: bool },
    /// Put the costume or secondary skin `skin` on (`on`) or take it off, as `EquipSkin` asks.
    Costume { skin: String, on: bool },
    /// Choose the collectable `key` of the `KCollectionType` `kind` for its bar (`on`), or take
    /// it off, as the collections window's `Equip` and `Unequip` ask.
    Choose { kind: i64, key: String, on: bool },
}

/// Whom a following puppet walks after.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FollowTarget {
    /// An entity of its world, by id.
    Entity(u64),
    /// The player of its world shown under this name, matched without regard to case.
    Player(String),
}

/// A mob as a puppet saw it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SeenMob {
    pub(crate) entity: u64,
    /// `WORLD_SPAWN_ENTITY` field 2.
    pub(crate) asset_path: Option<String>,
    /// Where the messages put it now.
    pub(crate) position: [f32; 3],
    /// Its distance from the puppet on the ground plane.
    pub(crate) distance: f32,
    /// Its health from the last `SetHealthLocal` or health update, if any came.
    pub(crate) health: Option<i64>,
    /// Whether it died (`PlayDyingEffects`, or the dead AI state), waiting for its removal.
    pub(crate) dying: bool,
}

/// A puppet's state and what it received.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PuppetReport {
    pub(crate) id: u32,
    pub(crate) account: AccountId,
    pub(crate) entity: u64,
    pub(crate) world: WorldId,
    pub(crate) visible: bool,
    pub(crate) position: [f32; 3],
    pub(crate) yaw_degrees: f32,
    /// What it is doing: `idle`, `walking`, `following`, `attacking`, `fighting`, `jumping`,
    /// `wandering`, or `dead` until its respawn.
    pub(crate) mode: &'static str,
    /// Its health as a share of its maximum, in percent (`None` for a maximum that is not above
    /// 0, which the world host never gives).
    pub(crate) health_percent: Option<f32>,
    /// Hits it dealt (combat texts it got) and their damage in all.
    pub(crate) hits_dealt: u64,
    pub(crate) damage_dealt: i64,
    /// Mobs that died after it hit them.
    pub(crate) kills: u64,
    /// Hits it took from mobs.
    pub(crate) hits_taken: u64,
    /// Its energy as its last `SetCombatEnergyLocal` told it.
    pub(crate) energy: Option<i64>,
    /// The mobs it was shown that are still there, nearest first.
    pub(crate) mobs: Vec<SeenMob>,
    /// Messages received, by name (net events by event name, others by message type), most first.
    pub(crate) received: Vec<(String, u64)>,
    /// What the last action did, when it says more than the state shows.
    pub(crate) note: Option<String>,
}

/// Why a puppet request failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PuppetError {
    #[error("no puppet {0}")]
    NotFound(u32),
    #[error("{0}")]
    Refused(String),
    #[error("troved is shutting down")]
    Gone,
}

impl fmt::Display for PuppetAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Goto { .. } => "goto",
            Self::Teleport { .. } => "teleport",
            Self::Face { .. } => "face",
            Self::Stop => "stop",
            Self::Attack { .. } => "attack",
            Self::Ability { .. } => "ability",
            Self::Shoot => "shoot",
            Self::Fight => "fight",
            Self::Follow { .. } => "follow",
            Self::Spawn { .. } => "spawn",
            Self::Despawn => "despawn",
            Self::Titan { .. } => "titan",
            Self::Say { .. } => "say",
            Self::Jump => "jump",
            Self::Emote { .. } => "emote",
            Self::Class { .. } => "class",
            Self::Wander { .. } => "wander",
            Self::Equip { .. } => "equip",
            Self::Style { on: true, .. } => "style",
            Self::Style { on: false, .. } => "unstyle",
            Self::Costume { on: true, .. } => "costume",
            Self::Costume { on: false, .. } => "uncostume",
            Self::Choose { on: true, .. } => "choose",
            Self::Choose { on: false, .. } => "unchoose",
        })
    }
}

/// The puppets of a running troved, held in [`crate::server::Shared`].
#[derive(Default)]
pub(crate) struct Puppets {
    board: Mutex<BTreeMap<u32, Handle>>,
    next: AtomicU32,
}

/// How the board reaches one puppet's task.
struct Handle {
    commands: mpsc::Sender<Command>,
    view: Arc<Mutex<View>>,
    /// What it was added as, for a move to another world ([`Puppets::relocate`]).
    spec: PuppetSpec,
}

enum Command {
    Act(
        PuppetAction,
        oneshot::Sender<Result<Option<String>, String>>,
    ),
    Remove(oneshot::Sender<()>),
}

impl Puppets {
    /// Puts a puppet into its world (module docs) and reports it.
    pub(crate) async fn add(
        &self,
        shared: &Arc<Shared>,
        spec: PuppetSpec,
    ) -> Result<PuppetReport, PuppetError> {
        if lock(&self.board).len() >= MAX_PUPPETS {
            return Err(PuppetError::Refused(format!(
                "troved runs at most {MAX_PUPPETS} puppets"
            )));
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        self.add_as(shared, id, spec).await
    }

    /// Moves puppet `id` to `world`, as a world change moves a player: out of its world, then
    /// into `world` at its spawn under the same id, account, name and visibility; reports it.
    pub(crate) async fn relocate(
        &self,
        shared: &Arc<Shared>,
        id: u32,
        world: WorldId,
    ) -> Result<PuppetReport, PuppetError> {
        let mut spec = lock(&self.board)
            .get(&id)
            .map(|handle| handle.spec.clone())
            .ok_or(PuppetError::NotFound(id))?;
        spec.world = Some(world);
        self.remove(id).await?;
        let report = self.add_as(shared, id, spec).await?;
        info!(puppet = id, world = %world, "puppet moved to another world");
        Ok(report)
    }

    /// [`Puppets::add`] under the id `id`.
    async fn add_as(
        &self,
        shared: &Arc<Shared>,
        id: u32,
        spec: PuppetSpec,
    ) -> Result<PuppetReport, PuppetError> {
        let kept = spec.clone();
        let session = SessionId(SESSION_BASE + u64::from(id));
        let entity = shared.next_entity_id();
        // Ids for what a built player's entity embeds, as a client's own entity gets them: the
        // others' view of the puppet names them.
        let embedded: Vec<u64> = (0..shared.hub_entry.embedded_entities())
            .map(|_| shared.next_entity_id())
            .collect();
        let account = spec.account;
        let visible = spec.visible;
        let shown_name = spec.name;
        let (outbox, reader) = host::outbox();
        let target = spec
            .world
            .or_else(|| shared.worlds.hub().map(|hub| hub.world.id));
        let Some(target) = target else {
            return Err(PuppetError::Refused("there is no hub".to_owned()));
        };
        let Some(instance) = shared.worlds.get(target) else {
            return Err(PuppetError::Refused(format!(
                "world {target} is not served"
            )));
        };
        if shared.worlds.of_account(account).is_some() {
            return Err(PuppetError::Refused(format!(
                "account {account} is in a world"
            )));
        }
        // As a client's join: the account's seat, until its leave ran (`crate::world_threads`).
        let Some(seat) = shared
            .worlds
            .seats
            .take(account, crate::world_threads::SEAT_WAIT)
            .await
        else {
            return Err(PuppetError::Refused(format!(
                "account {account} is in a world"
            )));
        };
        let world_host = instance.host.clone();
        let joined = world_host
            .call_world(move |store, world| {
                let join = Join {
                    world: target,
                    session,
                    account,
                    entity: EntityId(entity),
                    outbox,
                    map: None,
                    seat: Seat::Puppet { visible },
                    embedded,
                    shown_name,
                    clock: None,
                    started: None,
                };
                let direct = world.join(store, join).map_err(|error| error.to_string())?;
                let position = world
                    .registry()
                    .instance(target)
                    .and_then(|instance| instance.player(session))
                    .map(|view| [view.position.x, view.position.y, view.position.z])
                    .ok_or_else(|| "the puppet is not in its world".to_owned())?;
                // Its maximum health, the one trove-world gave it at the join.
                let max_health = world
                    .registry()
                    .player_health(session)
                    .map(|health| health.max)
                    .ok_or_else(|| "the puppet is not in its world".to_owned())?;
                let bar = world.usable_bar(session).unwrap_or_default();
                let ability_inbox = world.inbox(session);
                Ok((target, direct, position, max_health, bar, ability_inbox))
            })
            .await
            .map_err(|_| PuppetError::Gone)?
            .map_err(PuppetError::Refused)?;
        let (world, direct, position, max_health, bar, ability_inbox) = joined;
        shared.worlds.entered(session, account, &instance);
        let engine = EngineAbilities::of(
            &shared.world_content.abilities,
            &shared.world_content.prefabs,
            &shared.world_content.items,
            &actions::ENGINE_CLASSES,
        );
        let view = Arc::new(Mutex::new(View::new(position, max_health)));
        let now = Instant::now();
        {
            let mut seen = lock(&view);
            for message in &direct {
                seen.perceive(message, entity, now);
            }
        }
        let (commands, inbox) = mpsc::channel(COMMANDS);
        let puppet = Puppet {
            id,
            session,
            entity,
            account,
            visible,
            shared: Arc::clone(shared),
            host: world_host,
            seat: Some(seat),
            reader,
            gate: TickGate::default(),
            view: Arc::clone(&view),
            mode: Mode::Idle,
            pilot: Pilot::new(Walker::new(position, WALK_SPEED), DRIVE.as_secs_f32(), now),
            moving: false,
            told_at: now,
            started: now,
            bar,
            routing: Routing::new(entity, engine, ability_inbox),
            shown: None,
            shown_until: None,
            jumps: 0,
            jump_key: None,
            move_keys: 0,
            keys: 0,
            seed: u64::from(id).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ nanos_now(),
            respawn_asked: None,
        };
        shared.tracker.spawn(puppet.run(inbox));
        lock(&self.board).insert(
            id,
            Handle {
                commands,
                view: Arc::clone(&view),
                spec: kept,
            },
        );
        info!(puppet = id, account = %account, world = %world, entity, visible, "puppet added");
        Ok(report(id, account, entity, world, visible, &view))
    }

    /// Has puppet `id` do `action`, and reports it.
    pub(crate) async fn act(
        &self,
        id: u32,
        action: PuppetAction,
    ) -> Result<PuppetReport, PuppetError> {
        let commands = self.commands(id)?;
        let (tx, rx) = oneshot::channel();
        commands
            .send(Command::Act(action, tx))
            .await
            .map_err(|_| PuppetError::NotFound(id))?;
        let note = rx.await.map_err(|_| PuppetError::NotFound(id))?;
        if let Err(refusal) = &note {
            return Err(PuppetError::Refused(refusal.clone()));
        }
        let report = self.report(id).await?;
        Ok(report)
    }

    /// Reports puppet `id`.
    pub(crate) async fn report(&self, id: u32) -> Result<PuppetReport, PuppetError> {
        let board = lock(&self.board);
        let handle = board.get(&id).ok_or(PuppetError::NotFound(id))?;
        Ok(lock(&handle.view).report(id))
    }

    /// Reports every puppet, by id.
    pub(crate) async fn list(&self) -> Vec<PuppetReport> {
        let board = lock(&self.board);
        board
            .iter()
            .map(|(id, handle)| lock(&handle.view).report(*id))
            .collect()
    }

    /// Takes puppet `id` out of its world; reports it as it was last.
    pub(crate) async fn remove(&self, id: u32) -> Result<PuppetReport, PuppetError> {
        let handle = lock(&self.board)
            .remove(&id)
            .ok_or(PuppetError::NotFound(id))?;
        let (tx, rx) = oneshot::channel();
        if handle.commands.send(Command::Remove(tx)).await.is_ok() {
            let _ = rx.await;
        }
        let report = lock(&handle.view).report(id);
        info!(puppet = id, "puppet removed");
        Ok(report)
    }

    fn commands(&self, id: u32) -> Result<mpsc::Sender<Command>, PuppetError> {
        lock(&self.board)
            .get(&id)
            .map(|handle| handle.commands.clone())
            .ok_or(PuppetError::NotFound(id))
    }
}

fn report(
    id: u32,
    account: AccountId,
    entity: u64,
    world: WorldId,
    visible: bool,
    view: &Mutex<View>,
) -> PuppetReport {
    let mut view = lock(view);
    view.identity = Some((account, entity, world, visible));
    view.report(id)
}

/// What a puppet does between commands.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Idle,
    Walk {
        to: [f32; 3],
    },
    Follow {
        entity: u64,
    },
    Attack {
        until: Instant,
        next: Instant,
    },
    Fight {
        next: Instant,
    },
    /// Walking about `home` within `radius`: to `to`, or resting until `rest`.
    Wander {
        home: [f32; 3],
        radius: f32,
        to: Option<[f32; 3]>,
        rest: Instant,
    },
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Walk { .. } => "walking",
            Self::Follow { .. } => "following",
            Self::Attack { .. } => "attacking",
            Self::Fight { .. } => "fighting",
            Self::Wander { .. } => "wandering",
        }
    }
}

/// A mob as a puppet keeps it.
#[derive(Debug, Clone)]
struct Seen {
    asset_path: Option<String>,
    /// Where it was at `at`, and how it moved since.
    origin: [f32; 3],
    velocity: [f32; 3],
    at: Instant,
    health: Option<i64>,
    dying: bool,
    /// Its AI state from its last state update, if one came ([`mob_state`]).
    state: Option<MobState>,
    /// Whether this puppet hit it.
    hit: bool,
}

impl Seen {
    fn position(&self, now: Instant) -> [f32; 3] {
        let elapsed = now.saturating_duration_since(self.at).as_secs_f32();
        let [x, y, z] = self.origin;
        let [vx, vy, vz] = self.velocity;
        [x + vx * elapsed, y + vy * elapsed, z + vz * elapsed]
    }

    /// Whether it died, waiting for its removal: its dying effects played or its state is the
    /// dead one, as a client shows either.
    fn is_dead(&self) -> bool {
        self.dying || self.state == Some(MobState::Dead)
    }
}

/// The AI state that a `WORLD_ENTITY_UPDATE` shows of the mob it names, read as a client reads it
/// through trove-entity's reader ([`UpdateView`]): the state's key in the behaviour's section 0
/// (0x76 f0: 1 `idlewander`, 2 `meleeattack`, 6 `return`, and at death 4, a key outside the
/// states' map) and, for a chase, its target in the brain (0x56 f8), as trove-world names the
/// states (OBSERVED forms, s8-mob-motion section 3.3; [`protocol::mob_state`] writes them, and the
/// activation leaves a mob idle). `None` for any other message, a key it does not name, and a
/// chase without a target.
fn mob_state(message: &RawMessage) -> Option<(u64, MobState)> {
    if message.type_id != wire::WorldEntityUpdate::TYPE_ID {
        return None;
    }
    let entity = message
        .field(0)
        .and_then(|field| field.value.as_int())
        .and_then(|value| u64::try_from(value).ok())?;
    let run = message.field(1)?.value.as_bytes()?;
    let update = UpdateView::parse_lenient(run).ok()?;
    let Val::Int(key) = update.component(wires::BEHAVIOUR)?.get(0, 0)? else {
        return None;
    };
    let state = match key {
        1 => MobState::Idle,
        2 => {
            let Val::I64(target) = update.component(wires::AI)?.field(8)? else {
                return None;
            };
            MobState::Chase {
                target: EntityId(u64::try_from(target).ok()?),
            }
        }
        4 => MobState::Dead,
        6 => MobState::GiveUp,
        _ => return None,
    };
    Some((entity, state))
}

/// Where a player is, as a client carries it: from where its last transform put it, along its last
/// relayed velocity.
#[derive(Debug, Clone, Copy)]
struct Carried {
    origin: [f32; 3],
    velocity: [f32; 3],
    at: Instant,
}

impl Carried {
    /// On the ground plane: a client's relayed velocity may hold its fall, which its ground stops
    /// and this does not know of.
    fn position(&self, now: Instant) -> [f32; 3] {
        let elapsed = now
            .saturating_duration_since(self.at)
            .min(CARRY_LIMIT)
            .as_secs_f32();
        let [x, y, z] = self.origin;
        let [vx, _, vz] = self.velocity;
        [x + vx * elapsed, y, z + vz * elapsed]
    }
}

/// Longest a player is carried along its velocity without a new transform or velocity; ours, a
/// little more than the host's transform period.
const CARRY_LIMIT: Duration = Duration::from_millis(1500);

/// What a puppet knows, shared between its task and the board's reports.
struct View {
    identity: Option<(AccountId, u64, WorldId, bool)>,
    position: [f32; 3],
    yaw: f32,
    mode: &'static str,
    /// Its health and the maximum (never reported as values: they come from the entry content's
    /// profile).
    health: f64,
    max_health: f64,
    hits_dealt: u64,
    damage_dealt: i64,
    kills: u64,
    hits_taken: u64,
    energy: Option<i64>,
    mobs: HashMap<u64, Seen>,
    /// The players it was shown, carried along their last relayed velocity between transforms.
    players: HashMap<u64, Carried>,
    received: HashMap<String, u64>,
    note: Option<String>,
    /// When it died, until its `OnPlayerResurrect`.
    died: Option<Instant>,
    /// Where a `TeleportTo` of its own put it, until its driver takes it.
    teleported: Option<[f32; 3]>,
}

impl View {
    fn new(position: [f32; 3], max_health: f64) -> Self {
        Self {
            identity: None,
            position,
            yaw: 0.0,
            mode: Mode::Idle.name(),
            health: max_health,
            max_health,
            hits_dealt: 0,
            damage_dealt: 0,
            kills: 0,
            hits_taken: 0,
            energy: None,
            mobs: HashMap::new(),
            players: HashMap::new(),
            received: HashMap::new(),
            note: None,
            died: None,
            teleported: None,
        }
    }

    fn report(&self, id: u32) -> PuppetReport {
        let now = Instant::now();
        let (account, entity, world, visible) =
            self.identity
                .unwrap_or((AccountId(0), 0, WorldId(0), false));
        let mut mobs: Vec<SeenMob> = self
            .mobs
            .iter()
            .map(|(entity, seen)| {
                let position = seen.position(now);
                SeenMob {
                    entity: *entity,
                    asset_path: seen.asset_path.clone(),
                    position,
                    distance: trove_world::mobs::distance(self.position, position),
                    health: seen.health,
                    dying: seen.is_dead(),
                }
            })
            .collect();
        mobs.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        let mut received: Vec<(String, u64)> = self
            .received
            .iter()
            .map(|(name, count)| (name.clone(), *count))
            .collect();
        received.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let health_percent =
            (self.max_health > 0.0).then(|| (self.health / self.max_health * 100.0) as f32);
        PuppetReport {
            id,
            account,
            entity,
            world,
            visible,
            position: self.position,
            yaw_degrees: self.yaw.to_degrees(),
            mode: if self.died.is_some() {
                "dead"
            } else {
                self.mode
            },
            health_percent,
            hits_dealt: self.hits_dealt,
            damage_dealt: self.damage_dealt,
            kills: self.kills,
            hits_taken: self.hits_taken,
            energy: self.energy,
            mobs,
            received,
            note: self.note.clone(),
        }
    }

    fn count(&mut self, name: String) {
        let name = if self.received.len() < MAX_NAMES || self.received.contains_key(&name) {
            name
        } else {
            "(other)".to_owned()
        };
        *self.received.entry(name).or_default() += 1;
    }

    /// Reads one message the host sent the puppet `own`, as a client would.
    fn perceive(&mut self, message: &RawMessage, own: u64, now: Instant) {
        if message.type_id == wire::WorldNetEvent::TYPE_ID {
            let Ok(event) = wire::WorldNetEvent::from_raw(message) else {
                self.count("WORLD_NET_EVENT (undecodable)".to_owned());
                return;
            };
            let name = if event.event_name.len() <= 64
                && event
                    .event_name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            {
                event.event_name.clone()
            } else {
                "(odd name)".to_owned()
            };
            self.count(name);
            let params = net_event::parse_params(&event.params.bytes).unwrap_or_default();
            self.event(&event.event_name, event.entity_id, &params, own, now);
            return;
        }
        self.count(crate::type_name(message.type_id));
        if let Some(spawned) = reading::parse_object_spawn(message) {
            let origin = spawned.position.unwrap_or([0.0; 3]);
            self.mobs.insert(
                spawned.entity,
                Seen {
                    asset_path: spawned.asset_path,
                    origin,
                    velocity: [0.0; 3],
                    at: now,
                    health: None,
                    dying: false,
                    state: None,
                    hit: false,
                },
            );
        } else if let Some(gone) = reading::parse_object_despawn(message) {
            self.mobs.remove(&gone);
        } else if let Some((entity, position, velocity)) = reading::parse_mob_position(message) {
            if let Some(seen) = self.mobs.get_mut(&entity) {
                seen.origin = position;
                seen.velocity = velocity;
                seen.at = now;
            }
        } else if let Some((entity, health)) = reading::parse_health_update(message) {
            if entity == own {
                self.health = health;
            } else if let Some(seen) = self.mobs.get_mut(&entity) {
                seen.health = Some(health.round() as i64);
            }
        } else if let Some((entity, state)) = mob_state(message) {
            if let Some(seen) = self.mobs.get_mut(&entity) {
                seen.state = Some(state);
            }
        } else if let Some((entity, position, velocity)) = reading::parse_transform_update(message)
        {
            if entity != own {
                let velocity = velocity.unwrap_or_else(|| {
                    self.players
                        .get(&entity)
                        .map_or([0.0; 3], |carried| carried.velocity)
                });
                self.players.insert(
                    entity,
                    Carried {
                        origin: position,
                        velocity,
                        at: now,
                    },
                );
            }
        } else if let Some(shown) = reading::parse_player_full_data(message) {
            if let Some(position) = shown.position {
                self.players.insert(
                    shown.entity,
                    Carried {
                        origin: position,
                        velocity: [0.0; 3],
                        at: now,
                    },
                );
            }
        } else if let Some(gone) = reading::parse_player_removed(message) {
            self.players.remove(&gone);
        }
    }

    fn event(&mut self, name: &str, actor: u64, params: &[Param], own: u64, now: Instant) {
        let int64 = |index: usize| match params.get(index) {
            Some(Param::Int64(value)) => Some(*value),
            _ => None,
        };
        match name {
            net_event::SET_HEALTH_LOCAL => {
                let Some(health) = int64(0) else { return };
                if actor == own {
                    self.health = health as f64;
                } else if let Some(seen) = self.mobs.get_mut(&actor) {
                    seen.health = Some(health);
                }
            }
            net_event::DAMAGE_RECEIVED if actor == own => self.hits_taken += 1,
            net_event::SET_COMBAT_ENERGY_LOCAL if actor == own => {
                if let Some(Param::Int(energy)) = params.first() {
                    self.energy = Some(*energy);
                }
            }
            net_event::ON_PLAYER_DEATH if actor == own => self.died = Some(now),
            net_event::ON_PLAYER_RESURRECT if actor == own => self.died = None,
            net_event::TELEPORT_TO if actor == own => {
                if let Some(Param::Vec3f(to)) = params.first() {
                    self.teleported = Some(*to);
                }
            }
            net_event::QUEUE_COMBAT_TEXT if actor == own => {
                self.hits_dealt += 1;
                self.damage_dealt += int64(2).unwrap_or(0);
                if let Some(target) = int64(1).and_then(|id| u64::try_from(id).ok())
                    && let Some(seen) = self.mobs.get_mut(&target)
                {
                    seen.hit = true;
                }
            }
            net_event::PLAY_DYING_EFFECTS => {
                if let Some(seen) = self.mobs.get_mut(&actor) {
                    seen.dying = true;
                    if seen.hit {
                        self.kills += 1;
                    }
                }
            }
            net_event::SET_VELOCITY => {
                let Some(Param::Vec3f(velocity)) = params.first() else {
                    return;
                };
                if let Some(seen) = self.mobs.get_mut(&actor) {
                    seen.origin = seen.position(now);
                    seen.velocity = *velocity;
                    seen.at = now;
                } else if let Some(carried) = self.players.get_mut(&actor) {
                    // A player moves along it until its next transform, as a client carries it.
                    carried.origin = carried.position(now);
                    carried.velocity = *velocity;
                    carried.at = now;
                }
            }
            _ => {}
        }
    }

    /// The nearest living mob within `range` of `from`.
    fn nearest_mob(&self, from: [f32; 3], range: f32, now: Instant) -> Option<(u64, [f32; 3])> {
        self.mobs
            .iter()
            .filter(|(_, seen)| !seen.is_dead())
            .map(|(entity, seen)| (*entity, seen.position(now)))
            .map(|(entity, at)| (entity, at, trove_world::mobs::distance(from, at)))
            .filter(|(_, _, away)| *away <= range)
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(entity, at, _)| (entity, at))
    }

    /// Where the entity `entity` is, as the messages put it: a mob or a player.
    fn whereabouts(&self, entity: u64, now: Instant) -> Option<[f32; 3]> {
        self.mobs
            .get(&entity)
            .filter(|seen| !seen.is_dead())
            .map(|seen| seen.position(now))
            .or_else(|| {
                self.players
                    .get(&entity)
                    .map(|carried| carried.position(now))
            })
    }
}

/// One puppet's task: it reads its outbox, takes commands and acts every [`DRIVE`].
struct Puppet {
    id: u32,
    session: SessionId,
    entity: u64,
    account: AccountId,
    visible: bool,
    shared: Arc<Shared>,
    /// Its world's thread.
    host: WorldHandle,
    /// Its account's seat (`crate::world_threads`), until its leave ran.
    seat: Option<OwnedMutexGuard<()>>,
    reader: host::OutboxReader,
    gate: TickGate,
    view: Arc<Mutex<View>>,
    mode: Mode,
    /// Its walker and how it steers it ([`super::walker`]): where it is, its velocity, facing
    /// and forward key.
    pilot: Pilot,
    /// Whether the world was last told it moves.
    moving: bool,
    /// When its position last went to the world.
    told_at: Instant,
    started: Instant,
    /// Its ability bar, the unlocked items: each ability's path and the id its entity gives it
    /// ([`super::host::WorldHost::usable_bar`]).
    bar: Vec<(String, u64)>,
    /// The game connection's routing its abilities used by path go through ([`Routing`]).
    routing: Routing,
    /// The ability whose `BeginInteraction` the others were shown last, until its end.
    shown: Option<u64>,
    /// When a shown ability or shot ends, outside the attacking and fighting modes.
    shown_until: Option<Instant>,
    /// Its jumps so far, the counter of `BeginJumpWithId` (from 1, as a client's).
    jumps: i64,
    /// When the last jump's `EndJumpWithId` is due.
    jump_key: Option<Instant>,
    /// Its movement keys: 1 while its walker holds forward, else 0.
    move_keys: i64,
    /// The keys the others were last shown ([`protocol::input_update`]): the movement keys, with
    /// [`ATTACK_KEY`] while its basic attack is shown.
    keys: i64,
    /// The state of its random walk ([`Puppet::random`]).
    seed: u64,
    /// When it last asked to respawn, while it is dead.
    respawn_asked: Option<Instant>,
}

/// Nanoseconds of the wall clock, to seed a wander.
fn nanos_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos() as u64)
}

/// The basic attack of `bar`: the first ability whose path names one, else the first.
fn basic_attack(bar: &[(String, u64)]) -> Option<u64> {
    bar.iter()
        .find(|(path, _)| path.contains("basic"))
        .or(bar.first())
        .map(|(_, id)| *id)
}

/// The class ability of `bar` a puppet uses: the first after the basic attack that is a class's
/// own (not passive, not the jump), else the basic attack.
fn class_ability(bar: &[(String, u64)]) -> Option<u64> {
    let basic = basic_attack(bar);
    bar.iter()
        .filter(|(_, id)| Some(*id) != basic)
        .find(|(path, _)| {
            path.starts_with("abilities/")
                && !path.contains("passive")
                && !path.starts_with("abilities/jump/")
        })
        .map(|(_, id)| *id)
        .or(basic)
}

/// The game connection's routing a puppet's abilities used by path go through: each event a real
/// client sends for a use goes to [`Actions::on_event`] with the puppet's context, and each answer
/// is carried out as the game connection carries it out ([`Actions::carry_out`]). So an ability
/// the engine runs ([`EngineAbilities`] of [`actions::ENGINE_CLASSES`]) reaches the puppet's
/// inbox, and any other takes a client's path for its kind (a class ability's strike, a shot).
struct Routing {
    /// The puppet's entity id.
    entity: u64,
    actions: Actions,
    engine: EngineAbilities,
    /// A game connection's world clock, which none of these events reads.
    clock: WorldClock,
    /// Its ability inbox, which the world host drains (`crate::world::inbox`).
    inbox: Option<Inbox>,
    /// Its last interaction counter: from 1, up by 1 with each use, as a client's on a world
    /// connection (OBSERVED, s7-net-events section 3.4).
    counter: i64,
}

/// The item RPC a use sends between its begin and its end.
#[derive(Debug, Clone, Copy, PartialEq)]
enum UseRpc {
    /// A shooter's (0xBA): `SetProjectileOrigin (vec3f origin, vec3f direction, int barrel)`.
    Shot {
        origin: [f32; 3],
        direction: [f32; 3],
    },
    /// A summon's (0x16E): `SetDirection (vec3f horizontal direction, vec3f target point)`.
    Aim {
        direction: [f32; 3],
        target: [f32; 3],
    },
    /// A thrower's (0x72): `SetAimDirectionAndFire (vec3f aim)`.
    Throw { direction: [f32; 3] },
    /// A charged throw's (0x2F8): a thrower's on its own component, once the key has been held
    /// `hold` (the Dino Tamer's step DT7).
    ChargedThrow { direction: [f32; 3], hold: Duration },
    /// A fan's (0x2FC): `SetProjectileOrigin` as a shot's, on its own component.
    Fan {
        origin: [f32; 3],
        direction: [f32; 3],
    },
    /// A multishot's (0x7E0): a fan's on its own component, one a volley (the Solarion's D24).
    Multishot {
        origin: [f32; 3],
        direction: [f32; 3],
    },
    /// A charged shooter's (0xBE): `SetProjectileOrigin (vec3f origin, vec3f direction)` (FACT
    /// `FUN_1406432c0`), once the key has been held `hold` (gunslinger step GS7).
    Charged {
        origin: [f32; 3],
        direction: [f32; 3],
        hold: Duration,
    },
    /// A channel's (0x184): none, its key held `hold` before the End (FACT, no 0x184 function
    /// sends; the Dracolyte's step DR11).
    Held { hold: Duration },
    /// A familiar breath's (0x198): `SetProjectileOriginAndFire (vec3f origin, vec3f direction)`
    /// (FACT `FUN_140658dc0`, the Dracolyte's step DR11).
    Breath {
        origin: [f32; 3],
        direction: [f32; 3],
    },
    /// A charge's (a 0x78 of movement 0): `SetPositionTarget (vec3f target, vec3f position)` on
    /// the dash (FACT `FUN_14075cb10`, mode 2), its line then walked ([`Puppet::rush`]; the
    /// knight's step KN9).
    Rush {
        target: [f32; 3],
        position: [f32; 3],
    },
    /// A blink's (0xE6): `SetDirection (vec3f direction)` on 115 (FACT `FUN_1407a4550`), its own
    /// move then made to where the world's blink put it ([`Puppet::blink`]; faetrickster step FT6).
    Blink { direction: [f32; 3] },
    /// A grapple's (0x27C): `SetProjectileOrigin (vec3f origin, vec3f direction)` on 318 in its
    /// release's frame (OBSERVED 3 of 3), then the pull ridden ([`Puppet::ride`]; lunarlancer step
    /// LL10).
    Grapple {
        origin: [f32; 3],
        direction: [f32; 3],
    },
    /// A leap's (a 0x78 of movement 2): a charge's `SetPositionTarget` alone (FACT
    /// `FUN_14075c820`), then the flight ridden ([`Puppet::ride`]; lunarlancer step LL10).
    Leap {
        target: [f32; 3],
        position: [f32; 3],
    },
}

/// What a picker plays, as the bar's 0x144 tells a client ([`WorldHost::picked_item`]).
#[derive(Debug, Clone, PartialEq)]
struct Played {
    path: String,
    item: u64,
    slot: i64,
}

/// An event of a use: its name and parameters.
type UseEvent = (&'static str, Vec<Param>);

impl Routing {
    fn new(entity: u64, engine: EngineAbilities, inbox: Option<Inbox>) -> Self {
        Self {
            entity,
            actions: Actions::default(),
            engine,
            clock: WorldClock::new(std::time::Instant::now()),
            inbox,
            counter: 0,
        }
    }

    /// The answer to the event `name` with `params` at `now`, as the game connection asks it.
    fn route(
        &mut self,
        objects: &ObjectCatalog,
        now: Instant,
        name: &str,
        params: &[Param],
    ) -> Option<Answer> {
        let context = Context {
            entity: self.entity,
            clock: &self.clock,
            home: None,
            now,
            objects,
            blocks: &trove_world::BlockCatalog::default(),
            keys: &[],
            items: &trove_content::tables::ItemCatalog::default(),
            prefabs: &trove_content::tables::Prefabs::default(),
            lootboxes: &trove_world::lootbox::LootboxBook::default(),
            engine: &self.engine,
            component: None,
            catalog: None,
        };
        self.actions.on_event(&context, name, params)
    }

    /// Routes its client's `SetInput (f32 0, f32 yaw, int keys, f32 1, f32 0)` (OBSERVED,
    /// s7-net-events section 5.3), so that its strikes go where it faces, as a client's do. The
    /// answer, its facing and keys for the others, is dropped: the puppet shows those itself
    /// ([`Puppet::send_inputs`]).
    fn face(&mut self, yaw: f32, keys: i64, objects: &ObjectCatalog, now: Instant) {
        let input = [
            Param::F32(0.0),
            Param::F32(yaw),
            Param::Int(keys),
            Param::F32(1.0),
            Param::F32(0.0),
        ];
        self.route(objects, now, net_event::SET_INPUT, &input);
    }

    /// One use of the ability `path` of `bar`: its interaction counter and the events to route, its
    /// begin on the bar's item, then `rpc`, then its end ([`use_events`]). An error when `path` is
    /// not on the bar.
    fn use_ability(
        &mut self,
        bar: &[(String, u64)],
        path: &str,
        played: Option<&Played>,
        rpc: Option<UseRpc>,
    ) -> Result<(i64, Vec<UseEvent>), String> {
        let key = prefab_key(path);
        let Some((held, item)) = bar.iter().find(|(held, _)| prefab_key(held) == key) else {
            return Err(format!("the puppet's bar has no {path}"));
        };
        self.counter += 1;
        // The id's eight bytes as they are, as the routing reads them back.
        Ok((
            self.counter,
            use_events(*item as i64, self.counter, held, played, rpc),
        ))
    }

    /// Carries out `answer` as the game connection does ([`Actions::carry_out`]), with the
    /// puppet's inbox; the puppet's own frames back.
    async fn carry_out(
        &mut self,
        shared: &Shared,
        host: &WorldHandle,
        session: SessionId,
        answer: Answer,
        now: Instant,
    ) -> Vec<Vec<RawMessage>> {
        let inbox = self.inbox.as_ref();
        self.actions
            .carry_out(shared, host, session, inbox, answer, now)
            .await
    }

    /// Hands the world its jump numbered `jump` at `now` as the game connection hands a client's
    /// `BeginJumpWithId`: the inputs alone, the puppet relaying the jump itself (faetrickster step
    /// FT6, the world's jump triggers).
    fn jumped(
        &mut self,
        (host, session): (&WorldHandle, SessionId),
        jump: i64,
        objects: &ObjectCatalog,
        now: Instant,
    ) {
        let params = [Param::Int64(jump)];
        let answer = self.route(objects, now, net_event::BEGIN_JUMP_WITH_ID, &params);
        if let (Some(answer), Some(inbox)) = (answer, &self.inbox) {
            (self.actions).post_inputs(host, session, inbox, answer.inputs, now);
        }
    }

    /// Posts the strikes of its uses that fell due by `now`, as the game connection posts a
    /// client's, facing `yaw` with `keys` ([`Routing::face`]); nothing before its first use.
    fn post_due(
        &mut self,
        (shared, host): (&Shared, &WorldHandle),
        session: SessionId,
        yaw: f32,
        keys: i64,
        now: Instant,
    ) {
        if self.counter == 0 {
            return;
        }
        self.face(yaw, keys, &shared.world_content.objects, now);
        let attacks = self.actions.attacks(now);
        self.actions.post_strikes(shared, host, session, attacks);
    }
}

/// The events a real client sends for one use of the bar item `item` at `path` on interaction
/// `counter`: `BeginOrQueueInteraction (i64 item, i64 counter, string path)`, the RPC as
/// `ReceiveItemRPCFromClient (i64 item, string rpc, int component, i64 counter, string
/// payload·00)` on the component's index (its type halved), then `EndOrQueueInteraction (i64
/// counter, string path)` (OBSERVED, s7-net-events sections 3.1, 7.1 and 9.1;
/// docs/research/abilities-icemage.md section 3.3). Field 4 (none, none, 202 for the bar) is not
/// among the parameters the routing reads: a throw comes from no container, which the world host
/// takes as the bar. A picker's begin names the picker, then `VerifySlot (int slot)` on 162 under
/// its id, and the RPC and the end name what it plays (OBSERVED, Boomeranger design section 1.2).
fn use_events(
    item: i64,
    counter: i64,
    path: &str,
    played: Option<&Played>,
    rpc: Option<UseRpc>,
) -> Vec<UseEvent> {
    let mut events = vec![(
        net_event::BEGIN_OR_QUEUE_INTERACTION,
        vec![Param::Int64(item), Param::Int64(counter), Param::text(path)],
    )];
    let item_rpc = |item: i64, name: &str, component: i64, params: &[Param]| {
        let mut payload = net_event::encode_params(params);
        payload.push(0x00);
        (
            net_event::RECEIVE_ITEM_RPC_FROM_CLIENT,
            vec![
                Param::Int64(item),
                Param::text(name),
                Param::Int(component),
                Param::Int64(counter),
                Param::text(payload),
            ],
        )
    };
    if let Some(played) = played {
        let slot = [Param::Int(played.slot)];
        events.push(item_rpc(
            item,
            net_event::VERIFY_SLOT,
            net_event::PICKER_COMPONENT,
            &slot,
        ));
    }
    // A hold sends nothing between its Begin and End.
    let sent = rpc.and_then(|rpc| match rpc {
        UseRpc::Shot { origin, direction }
        | UseRpc::Fan { origin, direction }
        | UseRpc::Multishot { origin, direction } => Some((
            net_event::SET_PROJECTILE_ORIGIN,
            match rpc {
                UseRpc::Fan { .. } => FAN_USE,
                UseRpc::Multishot { .. } => MULTISHOT_USE,
                _ => SHOOTER_USE,
            } / 2,
            vec![
                Param::Vec3f(origin),
                Param::Vec3f(direction),
                Param::Int(BARREL),
            ],
        )),
        UseRpc::Charged {
            origin, direction, ..
        } => Some((
            net_event::SET_PROJECTILE_ORIGIN,
            CHARGED_USE / 2,
            vec![Param::Vec3f(origin), Param::Vec3f(direction)],
        )),
        UseRpc::Aim { direction, target } => Some((
            net_event::SET_DIRECTION,
            SUMMON_USE / 2,
            vec![Param::Vec3f(direction), Param::Vec3f(target)],
        )),
        UseRpc::Throw { direction } => Some((
            net_event::SET_AIM_DIRECTION_AND_FIRE,
            THROWER_USE / 2,
            vec![Param::Vec3f(direction)],
        )),
        UseRpc::ChargedThrow { direction, .. } => Some((
            net_event::SET_AIM_DIRECTION_AND_FIRE,
            CHARGED_THROW_USE / 2,
            vec![Param::Vec3f(direction)],
        )),
        UseRpc::Breath { origin, direction } => Some((
            net_event::SET_PROJECTILE_ORIGIN_AND_FIRE,
            BREATH_USE / 2,
            vec![Param::Vec3f(origin), Param::Vec3f(direction)],
        )),
        UseRpc::Rush { target, position } | UseRpc::Leap { target, position } => Some((
            net_event::SET_POSITION_TARGET,
            u64::from(net_event::LEAP_COMPONENT),
            vec![Param::Vec3f(target), Param::Vec3f(position)],
        )),
        UseRpc::Blink { direction } => Some((
            net_event::SET_DIRECTION,
            BLINK_USE / 2,
            vec![Param::Vec3f(direction)],
        )),
        UseRpc::Grapple { origin, direction } => Some((
            net_event::SET_PROJECTILE_ORIGIN,
            GRAPPLE_USE / 2,
            vec![Param::Vec3f(origin), Param::Vec3f(direction)],
        )),
        UseRpc::Held { .. } => None,
    });
    if let Some((name, component, params)) = sent {
        let component = i64::try_from(component).unwrap_or(0);
        let item = played.map_or(item, |played| played.item as i64);
        events.push(item_rpc(item, name, component, &params));
    }
    let path = played.map_or(path, |played| played.path.as_str());
    events.push((
        net_event::END_OR_QUEUE_INTERACTION,
        vec![Param::Int64(counter), Param::text(path)],
    ));
    events
}

/// The RPC a puppet at `position` facing `yaw` (radians) sends for an ability of `kind`: a
/// shooter's, a fan's, a multishot's, a charged shooter's or a breath's shot from
/// [`SHOT_HEIGHT`], the charged one held to its full charge and one [`DRIVE`] more, along its
/// facing or towards `aim`, and a thrower's throw the same way, a charged throw's held as the
/// charged shot; a summon's aim, its facing or the way to `aim` on the ground plane, at `aim` or
/// [`AIM_AHEAD`] blocks ahead at its feet's height, and a charge's or a leap's target the same
/// way; a channel's hold of [`CHANNEL_HOLD`]; none for another use. A blink's direction goes as
/// a throw's, or its facing for one of f13 0, and a grapple's origin and direction as a shot's.
fn use_rpc(kind: &UseKind, position: [f32; 3], yaw: f32, aim: Option<[f32; 3]>) -> Option<UseRpc> {
    let [x, y, z] = position;
    let facing = [yaw.sin(), 0.0, yaw.cos()];
    let origin = [x, y + SHOT_HEIGHT, z];
    let towards_aim = aim
        .and_then(|[ax, ay, az]| normalized([ax - x, ay - origin[1], az - z]))
        .unwrap_or(facing);
    match kind {
        UseKind::Shooter(_) => Some(UseRpc::Shot {
            origin,
            direction: towards_aim,
        }),
        UseKind::Thrower(throw) => Some(match &throw.charge {
            Some(charge) => UseRpc::ChargedThrow {
                direction: towards_aim,
                hold: Duration::try_from_secs_f32(charge.full).unwrap_or(Duration::ZERO) + DRIVE,
            },
            None => UseRpc::Throw {
                direction: towards_aim,
            },
        }),
        UseKind::Fan(_) => Some(UseRpc::Fan {
            origin,
            direction: towards_aim,
        }),
        UseKind::Multishot(_) => Some(UseRpc::Multishot {
            origin,
            direction: towards_aim,
        }),
        UseKind::Charged(charged) => Some(UseRpc::Charged {
            origin,
            direction: towards_aim,
            hold: Duration::try_from_secs_f32(charged.full).unwrap_or(Duration::ZERO) + DRIVE,
        }),
        UseKind::Breath(_) => Some(UseRpc::Breath {
            origin,
            direction: towards_aim,
        }),
        UseKind::Grapple(_) => Some(UseRpc::Grapple {
            origin,
            direction: towards_aim,
        }),
        UseKind::Channel(_) => Some(UseRpc::Held { hold: CHANNEL_HOLD }),
        UseKind::Blink(blink) => Some(UseRpc::Blink {
            direction: if blink.aim_3d { towards_aim } else { facing },
        }),
        UseKind::Summon(_) | UseKind::Rush(_) | UseKind::Leap(_) => {
            let direction = aim
                .and_then(|[ax, _, az]| normalized([ax - x, 0.0, az - z]))
                .unwrap_or(facing);
            let ahead = [
                x + direction[0] * AIM_AHEAD,
                y,
                z + direction[2] * AIM_AHEAD,
            ];
            let target = aim.unwrap_or(ahead);
            Some(match kind {
                UseKind::Rush(_) => UseRpc::Rush { target, position },
                UseKind::Leap(_) => UseRpc::Leap { target, position },
                _ => UseRpc::Aim { direction, target },
            })
        }
        _ => None,
    }
}

/// `v` scaled to length 1; `None` for a vector too short to give a direction.
fn normalized(v: [f32; 3]) -> Option<[f32; 3]> {
    let length = v.iter().map(|c| c * c).sum::<f32>().sqrt();
    (length.is_finite() && length > 1e-6).then(|| v.map(|c| c / length))
}

impl Puppet {
    async fn run(mut self, mut inbox: mpsc::Receiver<Command>) {
        let mut drive = tokio::time::interval(DRIVE);
        drive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let shutdown = self.shared.shutdown.clone();
        let behind = self.reader.fell_behind().clone();
        loop {
            tokio::select! {
                () = shutdown.cancelled() => break,
                () = behind.cancelled() => {
                    info!(puppet = self.id, "the puppet fell behind its outbox; it leaves");
                    break;
                }
                frame = self.reader.recv() => {
                    let Some(frame) = frame else {
                        // The host took it out (its account entered as a player).
                        info!(puppet = self.id, "the world let the puppet go");
                        lock(&self.view).mode = "gone";
                        return;
                    };
                    self.perceive(&frame, Instant::now());
                }
                command = inbox.recv() => match command {
                    Some(Command::Act(action, reply)) => {
                        let name = action.to_string();
                        let note = self.act(action).await;
                        debug!(puppet = self.id, action = %name, ok = note.is_ok(), "puppet action");
                        if let Ok(Some(text)) = &note {
                            lock(&self.view).note = Some(text.clone());
                        }
                        let _ = reply.send(note);
                    }
                    Some(Command::Remove(done)) => {
                        self.leave().await;
                        let _ = done.send(());
                        return;
                    }
                    None => break,
                },
                _ = drive.tick() => self.drive().await,
            }
        }
        self.leave().await;
    }

    async fn leave(&mut self) {
        let session = self.session;
        self.shared.worlds.left(session);
        // The seat goes back once the leave ran, even if this task stops waiting.
        let seat = self.seat.take();
        let _ = self
            .host
            .call_world(move |store, world| {
                world.leave(store, session);
                drop(seat);
            })
            .await;
        lock(&self.view).mode = "gone";
    }

    /// Stands at `to` at once, as a teleport puts it: still, in the air until its walker lands.
    fn land_at(&mut self, to: [f32; 3], now: Instant) {
        self.pilot.walker.position = to;
        self.pilot.walker.velocity = [0.0; 3];
        self.pilot.walker.grounded = false;
        self.moving = false;
        self.tell_position([0.0; 3], now);
    }

    /// A drive while it is dead (it died at `at`): it does nothing, as a dead player cannot, and
    /// once the data's `respawn_delay` (data/tuning.yaml's `combat`) has passed it asks to respawn
    /// every [`RESPAWN_RETRY`], as a client's death screen does when its key is pressed.
    async fn dead(&mut self, at: Instant, now: Instant) {
        if !matches!(self.mode, Mode::Idle) {
            self.set_mode(Mode::Idle);
            self.end_shown();
            let inputs = self.pilot.halt();
            self.send_inputs(inputs);
        }
        let delay = self.shared.world_content.data.tuning().combat.respawn_delay;
        let due = now.saturating_duration_since(at) >= delay;
        if !due
            || self
                .respawn_asked
                .is_some_and(|asked| now - asked < RESPAWN_RETRY)
        {
            return;
        }
        self.respawn_asked = Some(now);
        let session = self.session;
        let _ = self
            .host
            .call_world(move |_, world| world.respawn(session))
            .await;
    }

    /// Carries out a command; `Ok` with a note worth reporting, `Err` with a refusal.
    async fn act(&mut self, action: PuppetAction) -> Result<Option<String>, String> {
        let now = Instant::now();
        match action {
            PuppetAction::Goto { to } => self.set_mode(Mode::Walk { to }),
            PuppetAction::Teleport { to } => {
                self.set_mode(Mode::Idle);
                self.advance(now).await;
                let inputs = self.pilot.halt();
                self.send_inputs(inputs);
                // Where it lands, if `to` is in the air, its next moves tell.
                self.land_at(to, now);
            }
            PuppetAction::Face { yaw_degrees } => {
                let yaw = self.pilot.face(yaw_degrees.to_radians(), 0.0);
                self.send_inputs(Inputs {
                    yaw,
                    ..Inputs::default()
                });
            }
            PuppetAction::Stop => {
                self.set_mode(Mode::Idle);
                let inputs = self.pilot.release();
                self.send_inputs(inputs);
            }
            PuppetAction::Attack { seconds } => {
                let until = now + Duration::from_secs_f32(seconds.clamp(0.1, 60.0));
                self.set_mode(Mode::Attack {
                    until,
                    next: now + FIRST_SWING,
                });
                let inputs = self.pilot.release();
                self.send_inputs(inputs);
                self.show_begin(basic_attack(&self.bar));
            }
            PuppetAction::Ability {
                path: Some(path),
                aim,
            } => return self.use_ability(&path, aim, now).await.map(Some),
            // trove-admin's check refuses it first; a guard.
            PuppetAction::Ability {
                path: None,
                aim: Some(_),
            } => return Err("an aim goes with an ability's path".to_owned()),
            PuppetAction::Ability { path: None, .. } => {
                self.show_begin(class_ability(&self.bar));
                self.shown_until = Some(now + ABILITY_SHOWN);
                let hits = self.strike(Strike::Ability).await;
                return Ok(Some(format!("the ability hit {hits} mob(s)")));
            }
            PuppetAction::Shoot => {
                self.show_begin(basic_attack(&self.bar));
                self.shown_until = Some(now + ABILITY_SHOWN);
                let [x, y, z] = self.pilot.walker.position;
                let yaw = self.pilot.walker.yaw;
                let strike = Strike::Shot {
                    origin: [x, y + SHOT_HEIGHT, z],
                    direction: [yaw.sin(), 0.0, yaw.cos()],
                };
                let hits = self.strike(strike).await;
                return Ok(Some(format!("the shot hit {hits} mob(s)")));
            }
            PuppetAction::Fight => self.set_mode(Mode::Fight { next: now }),
            PuppetAction::Follow { target } => {
                let entity = match target {
                    FollowTarget::Entity(entity) => entity,
                    FollowTarget::Player(name) => {
                        let session = self.session;
                        self.host
                            .call_world(move |_, world| world.player_named(session, &name))
                            .await
                            .map_err(|_| "troved is shutting down".to_owned())??
                    }
                };
                if lock(&self.view).whereabouts(entity, now).is_none() {
                    return Err(format!("the puppet was shown no entity {entity}"));
                }
                self.set_mode(Mode::Follow { entity });
            }
            PuppetAction::Spawn { mob, count } => {
                let line = format!("!spawn {mob} {count}");
                return Ok(Some(
                    chat::run_line(&self.shared, self.account, &line).await,
                ));
            }
            PuppetAction::Despawn => {
                return Ok(Some(
                    chat::run_line(&self.shared, self.account, "!despawn").await,
                ));
            }
            PuppetAction::Titan { floor, difficulty } => {
                let line = format!("!titan {floor} {difficulty}");
                return Ok(Some(
                    chat::run_line(&self.shared, self.account, &line).await,
                ));
            }
            PuppetAction::Say { text, world } => return self.say(&text, world).await.map(Some),
            PuppetAction::Jump => {
                self.advance(now).await;
                if !self.pilot.walker.jump() {
                    return Err("the puppet is in the air".to_owned());
                }
                self.send_inputs(Inputs {
                    jump: true,
                    ..Inputs::default()
                });
            }
            PuppetAction::Emote { emote } => {
                self.set_mode(Mode::Idle);
                let inputs = self.pilot.release();
                self.send_inputs(inputs);
                self.relay(vec![protocol::start_emote(self.entity, emote)]);
            }
            PuppetAction::Class { class } => return self.switch_class(&class).await.map(Some),
            PuppetAction::Wander { radius } => self.set_mode(Mode::Wander {
                home: self.pilot.walker.position,
                radius: radius.clamp(0.5, 32.0),
                to: None,
                rest: now,
            }),
            PuppetAction::Equip { prefab } => {
                let session = self.session;
                return self
                    .host
                    .call_world(move |store, world| world.equip_prefab(store, session, &prefab))
                    .await
                    .map_err(|_| "troved is shutting down".to_owned())?
                    .map(Some);
            }
            PuppetAction::Style { style, on } => {
                let session = self.session;
                return self
                    .host
                    .call_world(move |store, world| world.style(store, session, &style, on))
                    .await
                    .map_err(|_| "troved is shutting down".to_owned())?
                    .map(|()| Some(if on { "style on" } else { "style off" }.to_owned()))
                    .map_err(|refusal| refusal.to_string());
            }
            PuppetAction::Costume { skin, on } => {
                let session = self.session;
                return self
                    .host
                    .call_world(move |store, world| world.costume(store, session, &skin, on))
                    .await
                    .map_err(|_| "troved is shutting down".to_owned())?
                    .map(|()| Some(if on { "costume on" } else { "costume off" }.to_owned()))
                    .map_err(|refusal| refusal.to_string());
            }
            PuppetAction::Choose { kind, key, on } => {
                let session = self.session;
                return self
                    .host
                    .call_world(move |store, world| {
                        if on {
                            world.equip(store, session, kind, &key)
                        } else {
                            world.unequip_collectable(store, session, kind, &key)
                        }
                    })
                    .await
                    .map_err(|_| "troved is shutting down".to_owned())?
                    .map(|()| Some(if on { "chosen" } else { "taken off" }.to_owned()))
                    .map_err(|refusal| refusal.to_string());
            }
        }
        Ok(None)
    }

    /// `ability <path>`: the inputs of the ability `path` of its bar, or of what that picker plays
    /// on its weapon ([`Played`]), aimed at `aim` or ahead ([`use_rpc`]), facing where it does,
    /// through the game connection's routing ([`Routing`]), each carried out before the next, as a
    /// melee pick's end needs its begin's swings, a charged shot or a channel's end after its hold
    /// ([`Puppet::hold`]), and a charge's line walked or a blink's move made after its end
    /// ([`Puppet::rush`], [`Puppet::blink`]), or a grapple's pull or a leap's flight ridden
    /// ([`Puppet::ride`]); its own frames read as its client reads them. A note of the
    /// interaction, or why it was refused.
    async fn use_ability(
        &mut self,
        path: &str,
        aim: Option<[f32; 3]>,
        now: Instant,
    ) -> Result<String, String> {
        let shared = Arc::clone(&self.shared);
        let content = &shared.world_content;
        // Its bar as it is now: a held swap may have put another item on it (the Bard's Crystal
        // Pop, step BD7).
        let session = self.session;
        if let Ok(Some(bar)) = self
            .host
            .call_world(move |_, host| host.usable_bar(session))
            .await
        {
            self.bar = bar;
        }
        let played = if content.abilities.picker(path).is_some() {
            let (session, path) = (self.session, path.to_owned());
            self.host
                .call_world(move |_, host| host.picked_item(session, &path))
                .await
                .map_err(|_| "troved is shutting down".to_owned())?
                .map(|(path, item, slot)| Played { path, item, slot })
        } else {
            None
        };
        let walker = &self.pilot.walker;
        let used = played.as_ref().map_or(path, |played| played.path.as_str());
        let rpc = content
            .abilities
            .get(used)
            .and_then(|ability| use_rpc(&ability.kind, walker.position, walker.yaw, aim));
        self.routing
            .face(walker.yaw, self.keys, &content.objects, now);
        let (counter, events) = self
            .routing
            .use_ability(&self.bar, path, played.as_ref(), rpc)?;
        // The others see the use as the routing shows it, not as one shown before.
        self.end_shown();
        // A charged use's RPC, the one before the end, and a held one's end wait for its hold.
        let hold_at = match rpc {
            Some(UseRpc::Charged { hold, .. } | UseRpc::ChargedThrow { hold, .. }) => {
                Some((events.len() - 2, hold))
            }
            Some(UseRpc::Held { hold }) => Some((events.len() - 1, hold)),
            _ => None,
        };
        let mut now = now;
        for (at, (name, params)) in events.into_iter().enumerate() {
            if let Some((rpc_at, hold)) = hold_at
                && rpc_at == at
            {
                now = self.hold(hold).await;
            }
            let Some(answer) = self.routing.route(&content.objects, now, name, &params) else {
                continue;
            };
            let own = self
                .routing
                .carry_out(&self.shared, &self.host, self.session, answer, now)
                .await;
            self.perceive(own.iter().flatten(), now);
        }
        match rpc {
            Some(UseRpc::Rush { target, .. }) => self.rush(target).await,
            Some(UseRpc::Blink { .. }) => self.blink().await,
            Some(UseRpc::Grapple { .. } | UseRpc::Leap { .. }) => self.ride().await,
            _ => {}
        }
        Ok(format!("used {path} on interaction {counter}"))
    }

    /// Moves itself where the world's blink put it, as its own client moves after its
    /// `SetDirection`, and tells where it stands ([`WorldHost::moved_to`]); nowhere when the
    /// world refused the blink. The world runs the direction's drain, queued before this call,
    /// first: its decoy is born where the puppet stood.
    async fn blink(&mut self) {
        let (session, feet) = (self.session, self.pilot.walker.position);
        let stop = (self.host).call_world(move |_, host| host.moved_to(session, feet));
        if let Ok(Some(to)) = stop.await {
            self.land_at(to, Instant::now());
        }
    }

    /// Rides a grapple's pull or a leap's flight as its own client moves itself, telling nothing
    /// (troved moves its copy the same way, lunarlancer steps LL7 and LL9): it follows the world's
    /// copy from its first move within [`RIDE_WAIT`] until the copy rests [`RIDE_REST`] polls,
    /// then tells where it stands. Nothing moves for a miss or a refused use.
    async fn ride(&mut self) {
        let session = self.session;
        let (start, mut at, mut rest) = (Instant::now(), self.pilot.walker.position, 0);
        let mut moved = false;
        while rest < RIDE_REST && (moved || start.elapsed() < RIDE_WAIT) {
            self.hold(DRIVE).await;
            let feet = at;
            let to = (self.host).call_world(move |_, host| host.moved_to(session, feet));
            match to.await {
                Ok(Some(to)) => (at, moved, rest) = (to, true, 0),
                _ => rest += u32::from(moved),
            }
            if start.elapsed() > RIDE_LONGEST {
                break;
            }
        }
        if moved {
            self.land_at(at, Instant::now());
        }
    }

    /// Walks a charge's line from where it stands to `target` by [`RUSH_STRIDE`]s, telling each as
    /// its client's `MovementUpdate`s do, since troved moves nobody on a charge (the knight's D14).
    /// It walks the whole way to `target`, past where troved clamps the flight and stops it.
    async fn rush(&mut self, target: [f32; 3]) {
        let (step, period) = (RUSH_STRIDE, RUSH_PERIOD);
        let from = self.pilot.walker.position;
        let way = [0, 1, 2].map(|k| target[k] - from[k]);
        let length = way.iter().map(|k| k * k).sum::<f32>().sqrt();
        let steps = (length / step).ceil().max(1.0);
        let velocity = way.map(|k| k / length * step / period.as_secs_f32());
        let mut now = Instant::now();
        for at in 1..=steps as u32 {
            now = self.hold(period).await;
            let done = at as f32 / steps;
            self.pilot.walker.position = [0, 1, 2].map(|k| from[k] + way[k] * done);
            self.tell_position(velocity, now);
        }
        self.land_at(target, now);
    }

    /// Waits `hold`, its frames read meanwhile as its client reads them; the time after.
    async fn hold(&mut self, hold: Duration) -> Instant {
        let until = Instant::now() + hold;
        while let Ok(Some(frame)) = tokio::time::timeout_at(until, self.reader.recv()).await {
            self.perceive(&frame, Instant::now());
        }
        tokio::time::sleep_until(until).await;
        Instant::now()
    }

    /// Reads `messages` the host sent the puppet at `now`, as its client would.
    fn perceive<'a>(&self, messages: impl IntoIterator<Item = &'a RawMessage>, now: Instant) {
        let mut view = lock(&self.view);
        for message in messages {
            view.perceive(message, self.entity, now);
        }
    }

    /// Says `text` to the real players it is shown to (module docs); a note of how many.
    async fn say(&self, text: &str, world: bool) -> Result<String, String> {
        let session = self.session;
        let listeners = self
            .host
            .call_world(move |_, host| host.listeners(session))
            .await
            .map_err(|_| "troved is shutting down".to_owned())?
            .ok_or_else(|| "the puppet is not in a world".to_owned())?;
        let (class, channel) = if world {
            (protocol::WORLD_CHANNEL, "world")
        } else {
            (protocol::SAY_CHANNEL, "say")
        };
        if listeners.accounts.is_empty() {
            return Ok(if self.visible {
                format!("nobody heard it on the {channel} channel: no player is here")
            } else {
                "nobody heard it: the real players are not shown a hidden puppet".to_owned()
            });
        }
        let mut heard = 0;
        for account in listeners.accounts {
            let Some(listener) = self.shared.registry.in_world(account) else {
                continue;
            };
            let name = protocol::world_channel_name(
                class,
                protocol::wire_world_id(listener.assignment().world.0),
            );
            let line = protocol::player_line(listener.id, &listeners.name, text, &name);
            if listener.post_line(line) {
                heard += 1;
            }
        }
        debug!(puppet = self.id, heard, channel, "puppet said a line");
        Ok(format!(
            "said a line on the {channel} channel to {heard} player(s){}",
            if world {
                ""
            } else {
                "; it shows over its head within 40 blocks"
            }
        ))
    }

    /// Switches to the class of file stem `class` as a client's `SetClass` does; a note.
    async fn switch_class(&mut self, class: &str) -> Result<String, String> {
        let Some(wire) = CLASS_NUMBERS
            .iter()
            .find(|(_, stem)| *stem == class)
            .map(|(wire, _)| *wire)
        else {
            let names: Vec<&str> = CLASS_NUMBERS.iter().map(|(_, stem)| *stem).collect();
            return Err(format!(
                "no class {class}; the classes are {}",
                names.join(", ")
            ));
        };
        let session = self.session;
        let stem = class.to_owned();
        let switched = self
            .host
            .call_world(move |store, host| {
                // A class the account does not own is granted first, as the store's purchase
                // grants one, and made active; an owned one is switched to.
                let (switch, granted) = match host
                    .purchase_class(store, session, &stem)
                    .map_err(|refusal| refusal.to_string())?
                {
                    Some(switch) => (switch, true),
                    None => (
                        host.switch_class(store, session, wire)
                            .map_err(|refusal| refusal.to_string())?,
                        false,
                    ),
                };
                let health = host.registry().player_health(session);
                let bar = host.usable_bar(session);
                Ok::<_, String>((
                    switch.changed,
                    granted,
                    bar,
                    health.map(|health| health.max),
                ))
            })
            .await
            .map_err(|_| "troved is shutting down".to_owned())??;
        let (changed, granted, bar, max_health) = switched;
        // The new class's abilities have new ids: a swing shown under the old one ends.
        self.end_shown();
        self.bar = bar.unwrap_or_default();
        // Its health's share of the class's maximum at its level (the knight's step KN9), read at
        // the join and here alone: a level set or gear that moves the maximum without a switch
        // leaves the share against the old one.
        if let Some(max_health) = max_health {
            lock(&self.view).max_health = max_health;
        }
        Ok(match (granted, changed) {
            (true, _) => format!("granted {class} and switched to it"),
            (false, true) => format!("switched to {class}"),
            (false, false) => format!("already {class}"),
        })
    }

    fn set_mode(&mut self, mode: Mode) {
        if !matches!(mode, Mode::Attack { .. } | Mode::Fight { .. }) {
            self.end_shown();
        }
        self.mode = mode;
        lock(&self.view).mode = mode.name();
    }

    /// Shows the others the begin of the ability `subject` (its entity id), as a client's
    /// `BeginOrQueueInteraction` is relayed; the one shown before ends first.
    fn show_begin(&mut self, subject: Option<u64>) {
        let Some(subject) = subject else { return };
        if self.shown == Some(subject) {
            return;
        }
        self.end_shown();
        self.shown = Some(subject);
        self.shown_until = None;
        let subject = i64::try_from(subject).unwrap_or(i64::MAX);
        // The attack key goes with the begin, in its frame, as the official relay sent them.
        self.send(
            vec![protocol::begin_interaction(self.entity, subject)],
            None,
        );
    }

    /// Shows the others the basic attack held, unless an ability or a shot is shown.
    fn hold_basic_attack(&mut self) {
        if self.shown_until.is_none() {
            self.show_begin(basic_attack(&self.bar));
        }
    }

    /// Shows the others the end of the ability shown, if one is.
    fn end_shown(&mut self) {
        self.shown_until = None;
        if self.shown.take().is_some() {
            self.send(vec![protocol::end_interaction(self.entity)], None);
        }
    }

    /// Relays `frame` to the others in range, as a client's actions are, when it is visible.
    fn relay(&self, frame: Vec<RawMessage>) {
        self.relay_as(frame, host::Delivery::Lossy);
    }

    /// [`Puppet::relay`] with the delivery `delivery`.
    fn relay_as(&self, frame: Vec<RawMessage>, delivery: host::Delivery) {
        if !self.visible {
            return;
        }
        let session = self.session;
        self.host.post_world(move |_, world| {
            world.relay(session, vec![(frame, delivery)]);
        });
    }

    /// The next number of its random walk, xorshift64*.
    fn random(&mut self) -> u64 {
        let mut x = self.seed.max(1);
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.seed = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// A random number in `[0, 1)`.
    fn unit(&mut self) -> f32 {
        (self.random() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// One step of what the puppet is doing: its walker moved on to now, then steered, then its
    /// moves told to the world ([`Puppet::tell_moves`]).
    async fn drive(&mut self) {
        let now = Instant::now();
        let (died, teleported) = {
            let mut view = lock(&self.view);
            (view.died, view.teleported.take())
        };
        if let Some(to) = teleported {
            self.land_at(to, now);
        }
        if let Some(at) = died {
            self.dead(at, now).await;
            return;
        }
        self.advance(now).await;
        // The strikes of its uses by path that fell due, where it faces now.
        let yaw = self.pilot.walker.yaw;
        self.routing.post_due(
            (&self.shared, &self.host),
            self.session,
            yaw,
            self.keys,
            now,
        );
        if self.jump_key.is_some_and(|due| now >= due) {
            self.jump_key = None;
            self.relay(vec![protocol::jump_end_relay(self.entity, self.jumps)]);
        }
        if self.shown_until.is_some_and(|due| now >= due) {
            self.end_shown();
        }
        match self.mode {
            Mode::Idle => {}
            Mode::Walk { to } => {
                let inputs = self.pilot.steer(to, 0.0, ARRIVED);
                self.send_inputs(inputs);
                if self.pilot.stands() {
                    self.set_mode(Mode::Idle);
                }
            }
            Mode::Follow { entity } => {
                let target = lock(&self.view).whereabouts(entity, now);
                match target {
                    Some(at) => {
                        let mut inputs = self.pilot.steer(at, CLOSE_IN, FOLLOW_SLACK);
                        // Standing, it looks at the player when the player is well off its facing.
                        if !self.pilot.walker.forward && inputs.yaw.is_none() {
                            inputs.yaw = self.pilot.face_towards(at, FACE_SLACK);
                        }
                        self.send_inputs(inputs);
                    }
                    None => {
                        lock(&self.view).note = Some(format!("entity {entity} is gone"));
                        self.set_mode(Mode::Idle);
                        let inputs = self.pilot.release();
                        self.send_inputs(inputs);
                    }
                }
            }
            Mode::Wander {
                home,
                radius,
                to,
                rest,
            } => match to {
                Some(to) => {
                    let inputs = self.pilot.steer(to, 0.0, ARRIVED);
                    self.send_inputs(inputs);
                    if self.pilot.stands() {
                        let (low, high) = WANDER_REST_MS;
                        let pause = low + self.random() % (high - low);
                        self.mode = Mode::Wander {
                            home,
                            radius,
                            to: None,
                            rest: now + Duration::from_millis(pause),
                        };
                    }
                }
                None if now >= rest => {
                    let angle = self.unit() * std::f32::consts::TAU;
                    let away = radius * self.unit().sqrt();
                    let to = [
                        home[0] + away * angle.sin(),
                        home[1],
                        home[2] + away * angle.cos(),
                    ];
                    self.mode = Mode::Wander {
                        home,
                        radius,
                        to: Some(to),
                        rest,
                    };
                }
                None => {}
            },
            Mode::Attack { until, next } => {
                if now > until {
                    self.set_mode(Mode::Idle);
                } else if now >= next {
                    self.mode = Mode::Attack {
                        until,
                        next: next + SWING_PERIOD,
                    };
                    self.hold_basic_attack();
                    self.strike(Strike::Swing {
                        yaw: Some(self.pilot.walker.yaw),
                    })
                    .await;
                }
            }
            Mode::Fight { next } => {
                let position = self.pilot.walker.position;
                let target = lock(&self.view).nearest_mob(position, FIGHT_RANGE, now);
                match target {
                    None => {
                        self.end_shown();
                        let inputs = self.pilot.release();
                        self.send_inputs(inputs);
                    }
                    Some((_, at))
                        if self.pilot.walker.forward
                            || (at[0] - position[0]).hypot(at[2] - position[2])
                                > CLOSE_IN + FIGHT_SLACK =>
                    {
                        // Walking, it holds no attack.
                        self.end_shown();
                        let inputs = self.pilot.steer(at, CLOSE_IN, FIGHT_SLACK);
                        self.send_inputs(inputs);
                        // The first swing comes FIRST_SWING after it lets go, as after a begin.
                        self.mode = Mode::Fight {
                            next: now + FIRST_SWING,
                        };
                    }
                    Some((_, at)) => {
                        let yaw = self.pilot.face_towards(at, TURN_STEP);
                        self.send_inputs(Inputs {
                            yaw,
                            ..Inputs::default()
                        });
                        self.hold_basic_attack();
                        if now >= next {
                            self.mode = Mode::Fight {
                                next: now + SWING_PERIOD,
                            };
                            self.strike(Strike::Swing {
                                yaw: Some(self.pilot.walker.yaw),
                            })
                            .await;
                        }
                    }
                }
            }
        }
        self.tell_moves(now);
    }

    /// Tells the world where it is, as a client's `MovementUpdate`s do: every [`MOVE_PERIOD`]
    /// while its walker moves, sliding to a stop too, and once when it stands again.
    fn tell_moves(&mut self, now: Instant) {
        lock(&self.view).position = self.pilot.walker.position;
        if !self.pilot.walker.is_still() {
            self.moving = true;
            if now.saturating_duration_since(self.told_at) >= MOVE_PERIOD {
                self.tell_position(self.pilot.walker.velocity, now);
            }
        } else if self.moving {
            self.moving = false;
            self.tell_position([0.0; 3], now);
        }
    }

    /// Moves its walker on to `now` over its world's blocks, which the store thread holds
    /// ([`host::WorldHost::walk`]); it stays where it is when the world cannot be asked.
    async fn advance(&mut self, now: Instant) {
        let seconds = self.pilot.elapse(now);
        if seconds <= 0.0 {
            return;
        }
        let (session, walker) = (self.session, self.pilot.walker);
        if let Ok(Some(walker)) = self
            .host
            .call_world(move |_, world| world.walk(session, walker, seconds))
            .await
        {
            self.pilot.walker = walker;
        }
    }

    /// Shows the others its new inputs at once, in one frame ([`Puppet::send`]): a new facing as
    /// `SetRotationLocal`, forward taken or let go as its movement keys, and a jump as a client's
    /// is relayed (`DisableWingsMovement` and `BeginJumpWithId`, s7-net-events section 6). A
    /// jump's rise goes to the world at once, as the official relay sent the jumper's first
    /// `SetVelocity` in the jump's frame (OBSERVED, docs/research/s10-remote-player-motion.md
    /// section 5.1).
    fn send_inputs(&mut self, inputs: Inputs) {
        if let Some(forward) = inputs.forward {
            self.move_keys = if forward { FORWARD } else { 0 };
        }
        let mut frame = Vec::new();
        if let Some(yaw) = inputs.yaw {
            lock(&self.view).yaw = yaw;
            frame.push(protocol::rotation_local(self.entity, yaw));
        }
        let now = Instant::now();
        if inputs.jump {
            self.jumps += 1;
            frame.extend(protocol::jump_begin_relay(self.entity, self.jumps));
            self.jump_key = Some(now + JUMP_KEY);
            let objects = &self.shared.world_content.objects;
            (self.routing).jumped((&self.host, self.session), self.jumps, objects, now);
        }
        self.send(frame, inputs.yaw);
        if inputs.jump {
            self.moving = true;
            self.tell_position(self.pilot.walker.velocity, now);
        }
    }

    /// Relays `frame` (a facing, an interaction's begin or end), followed in the same frame by its
    /// keys when they changed: the movement keys, and [`ATTACK_KEY`] while its basic attack is
    /// shown; a facing `yaw` the world keeps first, for its next transform and the players who
    /// arrive. The others' clients walk, turn and swing it from them, as from a client's relayed
    /// `SetInput` (`protocol::input_update`), so they go reliably: a lost one would leave its copy
    /// walking where it does not.
    fn send(&mut self, mut frame: Vec<RawMessage>, yaw: Option<f32>) {
        let attacking = self.shown.is_some() && self.shown == basic_attack(&self.bar);
        let keys = self.move_keys | if attacking { ATTACK_KEY } else { 0 };
        if self.keys != keys {
            self.keys = keys;
            frame.push(protocol::input_update(self.entity, keys));
        }
        if !self.visible || frame.is_empty() {
            return;
        }
        let session = self.session;
        self.host.post_world(move |_, world| {
            if let Some(yaw) = yaw {
                world.face(session, yaw);
            }
            world.relay(session, vec![(frame, host::Delivery::Reliable)]);
        });
    }

    /// Posts its position as a `MovementUpdate` would (the same bounded path).
    fn tell_position(&mut self, velocity: [f32; 3], now: Instant) {
        self.told_at = now;
        let position = self.pilot.walker.position;
        lock(&self.view).position = position;
        let update = MovementUpdate {
            position,
            velocity,
            time: now.saturating_duration_since(self.started).as_secs_f64(),
            interval: MOVE_PERIOD.as_secs_f32(),
        };
        if let Some(tick) = self.gate.tick(self.session, &update) {
            self.host.post_tick(tick);
        }
    }

    /// Strikes and returns how many mobs it hit.
    async fn strike(&mut self, strike: Strike) -> usize {
        let session = self.session;
        self.host
            .call_world(move |store, world| {
                world.strike(store, session, strike, None, std::time::Instant::now())
            })
            .await
            .unwrap_or(0)
    }
}

impl fmt::Debug for Puppets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Puppets")
            .field("puppets", &lock(&self.board).len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::content::{HUB_TAG, MobCatalog};

    /// The mob 70,000 as its birth shows it to a puppet, with its ability 70,001.
    fn shown_mob(view: &mut View, now: Instant) {
        let data = trove_world::data::Data::builtin();
        let fae = data.find("fae").unwrap();
        let at = [10.5, 41.0, 20.5];
        let birth = MobCatalog::synthetic()
            .birth(fae, 70_001, at, [10, 41, 20], 0.5, HUB_TAG)
            .unwrap();
        let spawn = protocol::object_spawn(70_000, &data.mob(fae).prefab, birth, at);
        view.perceive(&spawn, 41, now);
    }

    /// With the engine running all three (injected: production keeps `ENGINE_CLASSES`), the
    /// routing answers a shooter's use by path with the begin, the shot and the end for the inbox
    /// on one counter, a summon's with the begin, the aim and the end on the next, and a thrower's
    /// with the begin, the throw and the end on the third. A path not on the bar is refused, and a
    /// use the engine does not run strikes where the last `SetInput` faced.
    #[test]
    fn an_ability_by_path_is_routed_as_a_clients_inputs_on_one_counter() {
        use trove_world::abilities::AbilityInput;
        use trove_world::ability_entities::ShotHit;
        const SHARDS: &str = "abilities/test/engine_shards";
        const CRASH: &str = "abilities/test/engine_crash";
        const SEEDS: &str = "abilities/test/engine_seeds";
        const BASIC: &str = "abilities/test/basic_attack";
        let bar = vec![
            (SHARDS.to_owned(), 4_242),
            (CRASH.to_owned(), 4_243),
            (SEEDS.to_owned(), 4_245),
            (BASIC.to_owned(), 4_244),
        ];
        let engine = EngineAbilities::from_paths([
            (SHARDS, ShotHit::Full),
            (CRASH, ShotHit::Full),
            (SEEDS, ShotHit::Full),
        ]);
        let mut routing = Routing::new(41, engine, None);
        let objects = ObjectCatalog::default();
        let now = Instant::now();
        let mut inputs = |path: &str, rpc: UseRpc| -> Vec<AbilityInput> {
            let (_, events) = routing.use_ability(&bar, path, None, Some(rpc)).unwrap();
            events
                .iter()
                .filter_map(|(name, params)| routing.route(&objects, now, name, params))
                .flat_map(|answer| answer.inputs)
                .collect()
        };
        let (origin, direction) = ([1.0, 2.5, 3.0], [0.0, 0.0, 1.0]);
        let path = SHARDS.to_owned();
        assert_eq!(
            inputs(SHARDS, UseRpc::Shot { origin, direction }),
            [
                AbilityInput::Begin {
                    item: 4_242,
                    counter: 1,
                    path: path.clone(),
                    hit: ShotHit::Full,
                },
                AbilityInput::Shot {
                    counter: 1,
                    origin,
                    direction,
                },
                AbilityInput::End {
                    counter: 1,
                    path,
                    until: None
                },
            ]
        );
        let (direction, target) = ([1.0, 0.0, 0.0], [6.0, 1.0, 3.0]);
        let path = CRASH.to_owned();
        assert_eq!(
            inputs(CRASH, UseRpc::Aim { direction, target }),
            [
                AbilityInput::Begin {
                    item: 4_243,
                    counter: 2,
                    path: path.clone(),
                    hit: ShotHit::Full,
                },
                AbilityInput::Aim {
                    counter: 2,
                    direction,
                    target,
                },
                AbilityInput::End {
                    counter: 2,
                    path,
                    until: None
                },
            ]
        );
        let direction = [0.0, -0.6, 0.8];
        let path = SEEDS.to_owned();
        assert_eq!(
            inputs(SEEDS, UseRpc::Throw { direction }),
            [
                AbilityInput::Begin {
                    item: 4_245,
                    counter: 3,
                    path: path.clone(),
                    hit: ShotHit::Full,
                },
                AbilityInput::Throw {
                    item: 4_245,
                    counter: 3,
                    direction,
                    container: 0,
                },
                AbilityInput::End {
                    counter: 3,
                    path,
                    until: None
                },
            ]
        );
        let refused = routing.use_ability(&bar, "abilities/test/other", None, None);
        assert_eq!(
            refused.err().as_deref(),
            Some("the puppet's bar has no abilities/test/other")
        );
        routing.face(1.25, 0, &objects, now);
        let (counter, events) = routing.use_ability(&bar, BASIC, None, None).unwrap();
        assert_eq!(counter, 4, "a refused use takes no counter");
        for (name, params) in &events {
            routing.route(&objects, now, name, params);
        }
        assert_eq!(
            routing.actions.strikes(now + FIRST_SWING),
            [Strike::Swing { yaw: Some(1.25) }]
        );
    }

    /// A picker's use as a client sends it: the begin and `VerifySlot` name the picker, the RPC its
    /// own item on the fan's component, the end what it plays.
    #[test]
    fn a_pickers_use_names_the_picker_then_what_it_plays() {
        let played = Played {
            path: "abilities/test/fan".to_owned(),
            item: 7,
            slot: 23,
        };
        let shot = UseRpc::Fan {
            origin: [1.0, 2.5, 3.0],
            direction: [0.0, 0.0, 1.0],
        };
        let events = use_events(4, 18, "abilities/test/picker", Some(&played), Some(shot));
        let [begin, verify, shoot, end] = &events[..] else {
            panic!("not four events");
        };
        assert_eq!(begin.1[2], Param::text("abilities/test/picker"));
        assert_eq!(verify.1[0], Param::Int64(4));
        assert_eq!(verify.1[1], Param::text(net_event::VERIFY_SLOT));
        assert_eq!(verify.1[2], Param::Int(net_event::PICKER_COMPONENT));
        assert_eq!(shoot.1[0], Param::Int64(7));
        assert_eq!(shoot.1[2], Param::Int(net_event::FAN_COMPONENT));
        assert_eq!(end.1[1], Param::text("abilities/test/fan"));
    }

    #[test]
    fn a_puppet_carries_a_player_along_its_velocity_on_the_ground() {
        let start = Instant::now();
        let mut view = View::new([0.0; 3], 1000.0);
        view.perceive(
            &protocol::transform_update(42, [10.0, 85.0, 10.0], None, None),
            41,
            start,
        );
        assert_eq!(view.whereabouts(42, start), Some([10.0, 85.0, 10.0]));
        // Its velocity, with a fall the ground stops: carried along x and z only.
        let velocity = protocol::set_velocity(42, [4.0, -9.8, 0.0]);
        view.perceive(&velocity, 41, start);
        let later = start + Duration::from_millis(500);
        assert_eq!(view.whereabouts(42, later), Some([12.0, 85.0, 10.0]));
        // Never past CARRY_LIMIT without news.
        let much_later = start + Duration::from_secs(10);
        assert_eq!(view.whereabouts(42, much_later), Some([16.0, 85.0, 10.0]));
        // A transform puts it where it is.
        view.perceive(
            &protocol::transform_update(42, [11.0, 85.0, 10.0], Some([0.0; 3]), None),
            41,
            later,
        );
        assert_eq!(view.whereabouts(42, much_later), Some([11.0, 85.0, 10.0]));
    }

    #[test]
    fn a_puppet_reads_a_mobs_ai_state_as_trove_world_names_it() {
        let data = trove_world::data::Data::builtin();
        let now = Instant::now();
        let mut view = View::new([0.0; 3], 1000.0);
        shown_mob(&mut view, now);
        let state = |view: &View| view.mobs[&70_000].state;
        assert_eq!(state(&view), None, "a birth names no state");
        // The activation leaves it idle; a chase names its target, the puppet's own entity.
        let activation = protocol::object_activation(70_000, MobCatalog::activation(data));
        view.perceive(&activation, 41, now);
        assert_eq!(state(&view), Some(MobState::Idle));
        let shown = [
            (
                protocol::MobState::Chase { target: 41 },
                MobState::Chase {
                    target: EntityId(41),
                },
            ),
            (
                protocol::MobState::GiveUp {
                    slow: data.tuning().ai.walk_slow,
                },
                MobState::GiveUp,
            ),
            (protocol::MobState::Idle, MobState::Idle),
        ];
        for (sent, read) in shown {
            view.perceive(&protocol::mob_state(70_000, sent), 41, now);
            assert_eq!(state(&view), Some(read));
        }
        let near = [10.0, 41.0, 20.0];
        assert_eq!(
            view.nearest_mob(near, 5.0, now).map(|(mob, _)| mob),
            Some(70_000)
        );
        // Dead: no target any more, and the report says it died.
        view.perceive(
            &protocol::mob_state(70_000, protocol::MobState::Dead),
            41,
            now,
        );
        assert_eq!(state(&view), Some(MobState::Dead));
        assert!(view.nearest_mob(near, 5.0, now).is_none());
        assert!(view.report(1).mobs[0].dying);
        // Another update says nothing of the state: a player's transform, a health bar.
        let walked = protocol::transform_update(42, [1.0, 2.0, 3.0], None, None);
        view.perceive(&walked, 41, now);
        assert_eq!(state(&view), Some(MobState::Dead));
        assert_eq!(mob_state(&protocol::health_update(70_000, 5.0)), None);
        assert_eq!(mob_state(&activation), Some((70_000, MobState::Idle)));
    }
}

//! Class abilities on one engine. [`Prediction`] generates a player's predicted shots, and
//! [`Interaction`] is the authority's interaction, one per player: the current counter, the running
//! ability and the queue of the client's inputs, with the checks and the starts of the use kinds
//! the engine runs. A player's energy and cooldowns are [`crate::energy`] and [`crate::cooldowns`].
//!
//! trvd hands over the client's events as [`AbilityInput`]s in arrival order
//! ([`crate::Registry::ability_input`]), begins keyed by their ability's path
//! ([`libretrv_content::tables::prefab_key`]); a begin the engine does not run ([`engine_begins`]) is
//! an [`AbilityInput::Other`], which interrupts the running ability and takes the counter, its
//! owner's triggers hearing it at the slot type its bar binds it at, and is never queued nor
//! refused. The engine begins what it can run all of, and a [`ShotHit::DamageOnly`] 0xBA whatever
//! its chain, since its bullets alone fly. What runs outside the player's part is handed off once
//! the player is released (`Instance::hand_off`), in the order the inputs and the queue made it.
//!
//! The uses, as trvd runs them:
//! - Shots: a fan's FanShot draws one value per transform of its data, a multishot's one per
//!   transform of the row its pool meets, spending that pool after its volley, a charged shooter's
//!   once per counter, and a breath's once per counter when the tier its pool meets has a shot,
//!   which spends the pool there.
//! - The check wants the owner alive, not stunned nor held by its fuel tiers ([`crate::effects`]),
//!   enough energy, the item's cooldown ready, and for a 0x10E its effects passing CanApply on the
//!   caster; the stun and CanApply read the whole instance, so they are asked before the player is
//!   borrowed. An end or an item RPC runs at once for the current counter with nothing queued, else
//!   behind its begin; the queue runs at each tick before the cooldowns. An Other and the owner's
//!   death clear the queue, each begin cancelled to its owner (ours).
//! - A shooter (0xBA, 0x2FC, 0x222) runs a shot loop, firing every Shot of its counter, after its
//!   End too (ours: trvd runs no animation), each Shot's number choosing its bullet, its f11 its
//!   modifiers from its begin to its end. A thrower carries its slow (`THROWN_LABEL`) from its
//!   begin to its Throw; a charged throw 0x2F8 throws and spends the tier its hold reached. A
//!   charged shooter (0xBE) fires once, the tier its hold reached on trvd's clock
//!   ([`libretrv_content::tables::Charged::tier_at`]), its end running there.
//! - A melee 0x6C, bare or picked, holds the interaction and its slow, paying its f5 and starting
//!   its f23 at its begin, since trvd swings it ([`RunningKind::Swings`]); its f19 lasts to the
//!   next-swing point of its swing in progress at its end, as trvd's connection times it
//!   ([`AbilityInput::End`]), at most `MAX_SWING_OUT` on.
//! - A channel (0x184) ticks each f7 on trvd's clock from its state's start event on its
//!   player's rig ([`libretrv_content::tables::ClassChannels`]) until any end, each tick its shape's
//!   hits and wear. A familiar breath (0x198) costs and starts nothing and fires, at its counter's
//!   first `SetProjectileOriginAndFire` ([`AbilityInput::Breath`]), the tier its owner's pool met.
//! - A self-cast (0x10E) with no finder and f9 false puts its effects on its caster once the player
//!   is released, so the next begin's CanApply sees them; with f20 false the item is the caster. A
//!   summon's release summons at the hand-off (`Sim::summon`), and a finder's cast puts its effects
//!   on the finder's targets there, as an applier with source −1 (`Instance::cast`).
//! - A world change or a class switch drops the interaction and its cast modifiers, and a class
//!   switch ends the effects of its self-casts' and leaps' items ([`Interaction::items`]). An item
//!   a gem's swap takes off the bar cancels its live ability, sending nothing
//!   ([`Registry::cancel_gone`]). A picked begin ([`AbilityInput::Picked`]) runs what a picker
//!   plays, waiting on the picker's cooldown too ([`AbilityUse::pick_cooldown`]), and a bar item's
//!   own requirements (0x1DE), all read, hold its begin, a picker's what it plays.
//! - A teleport 0x78 carries its slow, labelled `charge`, to its end, which, farther than `NO_JUMP`
//!   and paid, records its player `DASH_SHORT` short of its clamped `SetPositionTarget` and hits on
//!   its way (`Sim::dash`); a charge 0x78 flies there while its client moves its player, hitting at
//!   each position reported (`Sim::rush_path`), and stops with its end hit (`Sim::rush_end`). A
//!   blink 0xE6 pays f1 at its first `SetDirection` ([`AbilityInput::Blink`]), its 0x146 born where
//!   its player stood and its player recorded where its box stops (`Sim::blink`).
//! - An animated use 0x14E's keys ([`libretrv_content::tables::MoveKeys`]) fire on trvd's clock
//!   from its begin, one due after its end too (ours).
//!
//! The sources of the rules:
//! - Each Shot draws the owner's next [`Prediction`] value as it arrives, before anything queues or
//!   drops it: the client draws one per shot (FACT).
//! - The queue is the authority's (FACT): a begin starts at once when the queue is empty and its
//!   check passes, is refused past `QUEUE_HELD_LIMIT` entries, and otherwise waits until
//!   `QUEUE_DEADLINE`.
//! - A thrower spends its f11 and starts its f16 cooldown at its Throw (FACT `FUN_1407a9b70`, once
//!   per throw).
//! - A melee's f19 holds until its swing's first `interruptible` past the release (FACT
//!   `FUN_14076f890`), its cleanup then taking it off (INFERRED, `FUN_14076f4c0`), and a cancel at
//!   once (INFERRED, its Interrupt).
//! - A launcher fires each owed shot a `SetProjectileOrigin` meets (FACT `FUN_14065a7b0` →
//!   `FUN_140819d80`; f13 owes one each f6 while held, `FUN_14065af60`) and starts its f6 cooldown
//!   at each shot (FACT `FUN_140659d10`).
//! - A blast leap (0xC8) blasts once, ended or not, before any later begin (FACT), on the first
//!   solid top at most `LEAP_RAY` blocks below the player (FACT `FUN_14061f7b0`).
//! - A toggle's (f17) off press pays, starts and applies nothing, and its end removes the item's
//!   effects, told (FACT `FUN_140742080`, `FUN_140742d50`, `FUN_140742470`).
//! - A grapple 0x27C fires its hook at its release (FACT `FUN_1406e26e0`, `FUN_1406e2200`), misses
//!   with no hold (FACT `FUN_1406e32e0`), lands and pays f2 (FACT `FUN_1406e40d0`, `FUN_1406e3850`,
//!   `FUN_1406e25c0`, `FUN_1406e32e0`), and is cut short by a begin, a cancel or a jump, its
//!   cooldown cut to 0 (FACT `FUN_1406e3ad0`), its attach gone (FACT `FUN_1406e3610`; INFERRED
//!   ready).
//! - An animated use 0x14E moves nothing: its client's root motion moves its player (FACT
//!   `FUN_140672ef0`).
//! - A leap 0x78 jumps at its end, slamming where it lands (`Sim::leap_slam`; FACT `FUN_14075c400`,
//!   `FUN_14075a930`, `FUN_14075c980`, `FUN_14075d820`; INFERRED the slam at once), its end heard
//!   after its slam (FACT).
//!
//! Research, "the note" below: docs/research/abilities-icemage.md, sections 3.2 to 3.7. No counter,
//! path, position, energy or stat value goes to a log.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_content::tables::{
    AbilityUse, AbilityUses, Animated, BlastLeap, Blink, CHANNEL_USE, Condition, Dash, Fan,
    Grapple, LeapUse, Melee, Modifier, Multishot, NamedModifier, Readiness, Rush, SelfCast,
    Thrower, UseKind, prefab_key,
};
use tracing::{debug, trace};

use crate::ability_entities::{EntitySpawn, ShotHit, cells};
use crate::content::WorldContent;
use crate::conveyance_forms::ConveyanceForms;
use crate::cooldowns::SwitchItem;
use crate::effects::{Heard, Outcome, SpawnRequest, Via};
use crate::energy::{EnergyRule, Spend};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::Position;
use crate::instance::{Instance, Player};
use crate::inventory::QuickSlotMode;
use crate::mobs::leap::{CHARGE_LABEL, NO_JUMP};
use crate::motion::{FALL_LIMIT, PLAYER_BOUNDS, PLAYER_GRAVITY, Terrain, body_box, sweep};
use crate::registry::Registry;
use crate::stats::{COOLDOWN_SPEED, Source, StatChange};

/// The generator of a player's predicted shots: the exe's TinyMT64 ([`crate::tinymt`]), seeded
/// with the player's entity id at each world join, and again by the client's
/// `ResyncRNG (seed)` ([`AbilityInput::Resync`]).
pub type Prediction = crate::tinymt::TinyMt64;

/// How long a queued begin or item RPC may wait: 0.2 s (FACT, the now + 0.2 of `FUN_1408cd070`
/// and `FUN_1408cd820`, note section 3.2); each is dropped once it has passed. The exe gives a
/// queued end the same (`FUN_1408cde30`), which trvd does not need: an end at the head never
/// waits (module docs).
pub(crate) const QUEUE_DEADLINE: Duration = Duration::from_millis(200);

/// The source, section 0 f1, a 0x10E with f20 false stores on its effects: 0, its caster (0x0C
/// f0) being the item (FACT `FUN_1407428b0` → `FUN_1406c20d0 (target, effect, item, 0, 0, 0)`,
/// note section 4.3); the item as caster is ours for the self path, whose exe caster is −1.
pub(crate) const ITEM_CAST_SOURCE: i64 = 0;

/// The item id of a class's own entry in what a player wears ([`Registry::wear`]): no item, its
/// path the class file stem, whose prefab's f30 it puts on
/// ([`libretrv_content::tables::AbilityUses::class_worn`]).
pub const CLASS_WORN: u64 = 0;

/// The item id of a held progression upgrade in what a player wears ([`Registry::wear`]): no
/// item, its path [`crate::progression::worn_path`], whose effects it puts on as the class's own
/// are (ours: the exe's upgrade source is UNKNOWN).
pub const PROGRESSION_WORN: u64 = u64::MAX;

/// The item id of a club fixture's effect in what a player wears ([`Registry::wear`]): no item,
/// its path the effect, which it puts on as the class's own are
/// ([`crate::club_fixtures::effects_of`]; ours: the exe's fixture source is UNKNOWN).
pub const FIXTURE_WORN: u64 = u64::MAX - 1;

/// The source, section 0 f1, a 0x10E's finder cast with f20 true stores on its effects: −1, its
/// caster (0x0C f0) the caster (FACT `FUN_1407428b0` → `FUN_1406c22a0`, note section 4.3).
pub(crate) const FINDER_CAST_SOURCE: i64 = -1;

/// A begin is refused at once when the queue already holds more than this many entries, so the
/// 10th begin is accepted and the 11th refused (FACT, `FUN_1408cd070`, note section 3.2). Queued
/// ends and item RPCs count, and are queued with no cap of their own.
pub(crate) const QUEUE_HELD_LIMIT: usize = 9;

/// The f13s of a 0x16E the engine begins: 1 on release (FACT `FUN_14079ed30`, note section 4.2),
/// and 0 at its animation's event 5 (FACT `FUN_14079eee0`; INFERRED the lag); another f13's moment
/// is UNKNOWN, so the engine begins none.
pub(crate) const RELEASE_AT_END: [i64; 2] = [0, 1];

/// The charges of a launcher's f6 cooldown, which has no charges field of its own (FACT
/// `FUN_140659d10` passes 1 to `FUN_14065ca10`).
pub(crate) const LAUNCHER_CHARGES: i32 = 1;

/// The label of a thrower's slow: MovementSpeed times its f10, with the item as source and
/// flags 0x33, from its begin until its throw, end or cancel (FACT: `FUN_1407aab30` adds it,
/// `FUN_1407a9b70` and `FUN_1407aa770` remove it by label and source; OBSERVED on the seeds and
/// bombs, docs/research/strikes.md section 6).
pub(crate) const THROWN_LABEL: &str = "thrown";

/// The flags of a thrower's slow ([`THROWN_LABEL`]).
pub(crate) const THROWN_FLAGS: i64 = 0x33;

/// The flags of a teleport's slow, labelled [`CHARGE_LABEL`] (OBSERVED f5 51 in the goldens'
/// dashes).
const CHARGE_FLAGS: i64 = 0x33;

/// The longest a melee's slow outlives its end (ours: a guard; the longest real swing-out is
/// about 1 s).
const MAX_SWING_OUT: Duration = Duration::from_secs(2);

/// How far from where the authority has its player a teleport's target may lie, in blocks (FACT
/// `FUN_14075cb10`: `225 < d²`).
const DASH_REACH: f32 = 15.0;

/// How far short of its target, toward its player, a teleport lands and a charge flies, in
/// blocks (FACT `FUN_14075a930`).
const DASH_SHORT: f32 = 0.5;

/// How long a charge or a leap flies at most, from its jump (FACT `FUN_14075d820`: start + 5 < now).
const RUSH_LONGEST: Duration = Duration::from_secs(5);

/// What a charge's jump adds to its first squared distance, so that a first position no farther
/// than where it jumped (its client not yet moving) does not stop it (FACT `FUN_14075a930`).
const RUSH_SLACK: f32 = 0.01;

/// How far below its player a blast leap's ray looks for ground, in blocks (FACT
/// `FUN_14061f7b0`).
const LEAP_RAY: f32 = 50.0;

/// How long after a grapple's release its origin may still come and fire it (FACT
/// `FUN_1406e40d0`: +0xA08 + 0.5).
const GRAPPLE_WAIT: Duration = Duration::from_millis(500);

/// A held grapple lands once its distance to the point changes by less than this in a step (FACT
/// `FUN_1406e40d0`).
const PULL_STALL: f32 = 0.001;

/// A held grapple's first distance is its player's at the hold plus this (FACT `FUN_1406e3d40`).
pub(crate) const HOLD_SLACK: f32 = 0.01;

/// Whether a cooldown the interaction starts ignores stat 18: the item's tag
/// `nocooldownreduction` decides (FACT, `FUN_14065ca10`), which the use tables do not read, so
/// none does (ours).
pub(crate) const NO_REDUCTION: bool = false;

/// What trvd hands the interaction, in the order the client sent it (module docs).
#[derive(Clone, Debug, PartialEq)]
pub enum AbilityInput {
    /// `BeginOrQueueInteraction`: the item's entity id, the client's counter and the item's
    /// prefab path. An item the engine does not run is an [`AbilityInput::Other`].
    Begin {
        /// The item's entity id.
        item: u64,
        /// The client's interaction counter.
        counter: i64,
        /// The item's prefab path, as the client names it; libretrv-world keys it by its ability's
        /// path (module docs).
        path: String,
        /// What its bullets' hits do, as trvd chose: a `DamageOnly` begin of a 0xBA runs whatever
        /// its chain, and of any other use is an Other.
        hit: ShotHit,
    },
    /// `EndOrQueueInteraction`.
    End {
        /// The interaction's counter.
        counter: i64,
        /// The item's prefab path (the exe does not compare it).
        path: String,
        /// When a melee's slow comes off: the next-swing point of its swing in progress, as
        /// trvd's connection times its swings, `None` at the end (module docs).
        until: Option<Instant>,
    },
    /// A begin of a picker, which trvd turned into the item it plays (`item`, `path`).
    Picked {
        /// The item's entity id.
        item: u64,
        /// The client's interaction counter.
        counter: i64,
        /// The item's prefab path.
        path: String,
        /// What its bullets' hits do.
        hit: ShotHit,
        /// The picker the client began.
        picker: PickedBy,
    },
    /// The item RPC `VerifySlot` of a picker: `slot`, the slot type the client plays. trvd
    /// compares it with its pick, so it never reaches the interaction.
    Verify {
        /// The RPC's counter.
        counter: i64,
        /// The slot type.
        slot: i64,
    },
    /// trvd takes back the begin `counter` (a wrong `VerifySlot`, its weapon off): its live
    /// ability cancelled to every viewer, or its queued begin to the owner (FACT `FUN_1408cd4a0`).
    Cancel {
        /// Its counter.
        counter: i64,
    },
    /// The item RPC `SetProjectileOrigin` of a shooter: it draws the owner's next [`Prediction`]
    /// u64 as it arrives, whatever becomes of it (module docs).
    Shot {
        /// The RPC's counter.
        counter: i64,
        /// Where the shot leaves.
        origin: [f32; 3],
        /// Its direction.
        direction: [f32; 3],
    },
    /// The item RPC `SetProjectileOrigin` of a charged shooter (95): a Shot, but a repeat of the
    /// last one's counter draws and fires nothing, as its client fires a use once (FACT
    /// `FUN_1406422e0`). A counter of 0, sent while the client's
    /// combat input is off the item, always draws.
    ChargedShot {
        /// The RPC's counter.
        counter: i64,
        /// Where the shot leaves.
        origin: [f32; 3],
        /// Its direction.
        direction: [f32; 3],
    },
    /// The item RPC `SetProjectileOriginAndFire` of a familiar breath (204), sent at every press
    /// (FACT `FUN_140658dc0`): as a Shot, it takes its tier, spend and draw as it arrives, from
    /// the pool its owner holds then, when that tier has a shot (FACT `FUN_140658870`,
    /// `FUN_140658390`); a repeat of its counter draws and fires nothing.
    Breath {
        /// The item's entity id, as the RPC names it.
        item: u64,
        /// The ability of that item on its owner's bar, which trvd fills in; it draws nothing
        /// when that is no breath.
        path: String,
        /// The RPC's counter.
        counter: i64,
        /// Where its shot leaves.
        origin: [f32; 3],
        /// Its direction.
        direction: [f32; 3],
    },
    /// The item RPC `SetProjectileOrigin` of a fan or a multishot: as a Shot, with one draw and one
    /// bullet per transform of `path`'s data, a multishot's of the row its owner's pool of its
    /// fuel meets as it arrives, then that row's spend of the pool where its volley runs, whether
    /// its bullets fire or not (FACT `FUN_14067e4f0`; INFERRED one RPC a volley).
    FanShot {
        /// The item's entity id, as the RPC names it.
        item: u64,
        /// The ability of that item on its owner's bar, which trvd fills in; it draws nothing
        /// when that is no fan nor multishot.
        path: String,
        /// The RPC's counter.
        counter: i64,
        /// Where its bullets leave.
        origin: [f32; 3],
        /// The direction its transforms turn.
        direction: [f32; 3],
    },
    /// The item RPC `SetAimDirectionAndFire` of a thrower: a Shot of its counter from no origin.
    /// trvd takes one from `item`'s stack in `container` (the RPC's field 4) first when the
    /// thrower consumes (f9), and hands a failed take on with counter 0, which draws alone.
    Throw {
        /// The item's entity id, as the RPC names it.
        item: u64,
        /// The RPC's counter.
        counter: i64,
        /// The aim, before the throw's lift.
        direction: [f32; 3],
        /// The container that holds the item.
        container: u32,
    },
    /// The item RPC `SetPositionTarget` of a teleport: where its client goes, and where it stood.
    PositionTarget {
        /// The RPC's counter.
        counter: i64,
        /// Where it goes.
        target: [f32; 3],
        /// Where its client had it.
        position: [f32; 3],
    },
    /// The item RPC `SetDirection` of a blink, on its component 115: the direction its client
    /// moves it (FACT `FUN_1407a4550`).
    Blink {
        /// The RPC's counter.
        counter: i64,
        /// The direction.
        direction: [f32; 3],
    },
    /// The item RPC `SetDirection` of a summon.
    Aim {
        /// The RPC's counter.
        counter: i64,
        /// The horizontal direction.
        direction: [f32; 3],
        /// The target point.
        target: [f32; 3],
    },
    /// `ResyncRNG`: the owner's [`Prediction`] is seeded again with `seed` at once.
    Resync {
        /// The client's new seed.
        seed: u64,
    },
    /// trvd's switch of the picked use `counter`, before its first shot, to `item` at `path`, a
    /// tier of the same fuel picker its client plays, queued as that use's
    /// item RPCs are, so that it stays ahead of the shot it came with; trvd fills in `path`, and
    /// an empty one switches nothing.
    Retier {
        /// The use's counter.
        counter: i64,
        /// The tier item's entity id, as its item RPC names it.
        item: u64,
        /// Its path.
        path: String,
    },
    /// `BeginJumpWithId`: its player's jump, whose start each held 0x388 hears at once
    /// (`Sim::hear_jump`) and which cuts its player's held grapple short
    /// (`Player::jump_cuts`). trvd has no jump check (the exe's asks the jump provider,
    /// `FUN_140764330`).
    Jumped,
    /// Its player rides as its client told trvd (`SetClientMounted`, `EnableWingsMovement`,
    /// `DisableWingsMovement`), which each held 0x5A hears at once (`Sim::hear_ride`).
    Rode(Ride),
    /// `SetMode`: its player's quick-slot mode, 0 adventure and 1 build, which the conditions
    /// `quickslotmode` ask (`Sim::set_mode`).
    Mode(i64),
    /// A fishing pole's begin, end or item RPC ([`crate::fishing::FishInput`]): the world host
    /// hands it to the fishing ([`crate::Registry::fish`]), never to the interaction.
    Fish(crate::fishing::FishInput),
    /// A begin trvd does not run on the engine: it interrupts the running ability and becomes
    /// the current counter.
    Other {
        /// Its counter.
        counter: i64,
        /// The item's prefab path, as the client names it (empty for a world interactive).
        path: String,
        /// The slot type at which its player's bar binds it, which trvd fills in; `None` off the
        /// bar or at 0 or below (FACT `FUN_140654f20`).
        slot_type: Option<i64>,
    },
}

/// What a player rides as the authority's 0xA2 stands ([`AbilityInput::Rode`]): the slot type of
/// its conveyance as the others are told it, the wings' 13 through a glide from foot, the
/// conveyance's slot through a glide off one, and its kind; neither on foot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ride {
    /// The slot type.
    pub slot: Option<i64>,
    /// The conveyance kind.
    pub kind: Option<i64>,
    /// The client's mounted bit, 0xA2 f0, as its `SetClientMounted` sets it: through a mount, the
    /// wings' and a glide off a mount, but not a glide from foot begun without it (OBSERVED 3 of
    /// 10 glides); it holds a polymorph past its end (`Sim::holds_form`).
    pub mounted: bool,
}

impl Ride {
    /// On foot.
    pub const FOOT: Self = Self {
        slot: None,
        kind: None,
        mounted: false,
    };
}

/// The picker a begin came under ([`AbilityInput::Picked`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickedBy {
    /// Its entity id, which the others see begin (OBSERVED 4 of 4).
    pub item: u64,
    /// Its path, whose cooldown (a class switch's) holds the begin too (INFERRED).
    pub path: String,
    /// The fuel picker it played through, whose f2 cooldown holds the begin and starts with it
    /// (FACT `FUN_1406dcce0`, `FUN_1406dd860`) and whose slot type the begin is heard at, as the
    /// client began it; `None` for another pick.
    pub fuel: Option<String>,
}

/// Who gets a `CancelInteractionRPC (counter)` ([`crate::WorldEvent::InteractionCancelled`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelTo {
    /// The owner alone, mode 1: a begin refused at once or dropped at its deadline (FACT,
    /// `FUN_1408cd070`, `FUN_1408cdfe0`), or cleared from the queue (ours, module docs).
    Owner,
    /// Every viewer of the owner, the owner included, mode 3: a live interaction a retried begin
    /// cancels (FACT, `FUN_1408cd4a0`).
    Viewers,
}

/// A summon's aim, from its latest `SetDirection` (FACT, `FUN_14079efd0` stores both).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aim {
    /// The horizontal direction.
    pub direction: [f32; 3],
    /// The target point.
    pub target: [f32; 3],
}

/// The ability an interaction runs ([`Interaction::running`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Running {
    /// The item's entity id.
    pub item: u64,
    /// Its ability's path (module docs).
    pub path: String,
    /// Its interaction counter.
    pub counter: i64,
    /// When it started.
    pub start: Instant,
    /// Whether its end ran (the exe's +0xf1): an ended ability is no longer live, so no begin
    /// cancels or interrupts it.
    pub ended: bool,
    /// The slot type its begin was heard at, above 0 (`Handed::Began`), where its end is heard
    /// too (`Handed::Ended`), taken once it is: an ended leap's is heard after its slam.
    pub heard: Option<i64>,
    /// Its use kind and that kind's state.
    pub kind: RunningKind,
}

impl Running {
    /// Whether it is live: started and not ended.
    #[must_use]
    pub fn is_live(&self) -> bool {
        !self.ended
    }
}

/// A running ability's use kind and its state (module docs).
#[derive(Clone, Debug, PartialEq)]
pub enum RunningKind {
    /// A 0x6C, which trvd swings (module docs).
    Swings,
    /// A 0xBA's shot loop, a 0x2FC's or a 0x222's (module docs).
    ShotLoop {
        /// Its cost f3, spent at each shot.
        cost: i64,
        /// The Shots of its counter it ran so far, fired or not.
        shots: u32,
        /// What its bullets' hits do, from its begin.
        hit: ShotHit,
        /// A launcher's f6, started at each shot; a shooter starts its cooldown at its begin.
        cooldown: Option<f64>,
    },
    /// A 0x16E's cast.
    Summon {
        /// Its latest aim, from `SetDirection`.
        aim: Option<Aim>,
    },
    /// A 0x10E's cast.
    SelfCast {
        /// Whether it is a toggle's off press, whose end removes its item's effects (module docs).
        off: bool,
    },
    /// A 0x72's throw, or a 0x2F8's.
    Throw {
        /// Whether it fired, which it does once.
        thrown: bool,
        /// What its projectile's hits do, from its begin.
        hit: ShotHit,
        /// When it ended unthrown, where a 0x2F8's hold stops.
        released: Option<Instant>,
    },
    /// A teleport 0x78.
    Dash {
        /// Its latest target, clamped, from `SetPositionTarget`.
        target: Option<[f32; 3]>,
    },
    /// A charge 0x78 (module docs).
    Rush {
        /// Its latest target, clamped, from `SetPositionTarget`.
        target: Option<[f32; 3]>,
        /// Its flight, from its jump at its end until it stops.
        flight: Option<Flight>,
    },
    /// A leap 0x78 (module docs).
    Leap {
        /// Its latest target, clamped, from `SetPositionTarget`.
        target: Option<[f32; 3]>,
        /// Its flight, from its jump at its end until it slams.
        flight: Option<Lob>,
    },
    /// A 0xBE's charge.
    Charge {
        /// Whether it fired, which it does once.
        fired: bool,
    },
    /// A 0xC8's leap (module docs).
    BlastLeap {
        /// Whether it blasted, which it does once, ended or not.
        blasted: bool,
    },
    /// A 0x184's hold (module docs).
    Channel {
        /// How many of its ticks ran.
        ticked: u32,
    },
    /// A 0x198's breath (module docs).
    Breath {
        /// Whether it fired, which it does once.
        fired: bool,
    },
    /// A 0xE6's blink (module docs).
    Blink {
        /// Whether its `SetDirection` came, which it takes once.
        blinked: bool,
    },
    /// A 0x27C's grapple (module docs).
    Grapple(Grappling),
    /// A 0x14E's animation, played by its client (module docs).
    Animated,
}

/// A grapple's state ([`RunningKind::Grapple`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Grappling {
    /// Its first origin: where, along what, its draw and when it arrived.
    pub origin: Option<([f32; 3], [f32; 3], u64, Instant)>,
    /// When its release came.
    pub released: Option<Instant>,
    /// When its hook fired.
    pub fired: Option<Instant>,
    /// Where its attach holds it.
    pub held: Option<Hold>,
}

/// A grapple's hold and pull ([`Grappling`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hold {
    /// The point, stored once.
    pub at: [f32; 3],
    /// The attach, which goes at the grapple's end.
    pub attach: EntityId,
    /// Its player's distance to the point at its last step.
    pub last: f32,
    /// When it last stepped.
    pub pulled: Instant,
}

/// A charge's flight ([`RunningKind::Rush`]; FACT `FUN_14075a930`, `FUN_14075d820`).
#[derive(Clone, Debug, PartialEq)]
pub struct Flight {
    /// Where it flies: its target, `DASH_SHORT` back toward where it jumped from.
    pub to: [f32; 3],
    /// When it jumped, and from where: its player's feet then.
    pub start: (Instant, [f32; 3]),
    /// Its player's feet at the last position it reported, first where it jumped from.
    pub at: [f32; 3],
    /// The squared distance from there to `to`, the jump's plus `RUSH_SLACK`.
    pub last: f32,
    /// What its path hit hit, each once a use.
    pub hit: BTreeSet<EntityId>,
}

/// A leap's flight ([`RunningKind::Leap`]; FACT `FUN_14075a930`, `FUN_14075d820`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lob {
    /// Its velocity, in blocks per second.
    pub velocity: [f32; 3],
    /// When it jumped.
    pub jumped: Instant,
    /// When its copy last stepped.
    pub stepped: Instant,
}

/// An item RPC in the queue.
#[derive(Clone, Debug, PartialEq)]
pub enum ItemRpc {
    /// `SetProjectileOrigin`, with the draw it took at its arrival (module docs).
    Shot {
        /// Where the shot leaves.
        origin: [f32; 3],
        /// Its direction.
        direction: [f32; 3],
        /// Its draw of the owner's [`Prediction`].
        draw: u64,
        /// When it arrived, which the bullets' rate cap measures ([`crate::ability_entities`]).
        arrived: Instant,
    },
    /// `SetProjectileOrigin` of a fan or a multishot, with the draw and the direction of each of
    /// its bullets.
    Fan {
        /// The fan or the multishot.
        path: String,
        /// Where its bullets leave.
        origin: [f32; 3],
        /// Each bullet's draw and direction, in its transforms' order.
        bullets: Vec<(u64, [f32; 3])>,
        /// A multishot's row's spend of a fuel type, made where its volley runs.
        spend: Option<(u32, f32)>,
        /// When it arrived ([`ItemRpc::Shot`]).
        arrived: Instant,
    },
    /// `SetProjectileOriginAndFire`, with the tier it took at its arrival, and when it arrived
    /// ([`ItemRpc::Shot`]).
    Breath {
        /// Where its shot leaves.
        origin: [f32; 3],
        /// Its direction.
        direction: [f32; 3],
        /// The key of the tier with a shot its owner's pool met, and its draw of the owner's
        /// [`Prediction`]; `None` for a tier with no shot.
        fires: Option<(u64, u64)>,
        /// When it arrived.
        arrived: Instant,
    },
    /// `SetDirection`.
    Aim(Aim),
    /// `SetDirection` of a blink: its direction.
    Blink([f32; 3]),
    /// `SetPositionTarget`: the target and the client's position.
    PositionTarget([f32; 3], [f32; 3]),
    /// trvd's [`AbilityInput::Retier`], which goes with the shot behind it.
    Retier {
        /// The tier item's entity id.
        item: u64,
        /// Its path.
        path: String,
    },
}

/// An entry of the queue (module docs).
#[derive(Clone, Debug, PartialEq)]
pub enum Queued {
    /// A begin whose check failed, or that came behind another entry.
    Begin {
        /// The item's entity id.
        item: u64,
        /// Its counter.
        counter: i64,
        /// Its ability's path.
        path: String,
        /// What its bullets' hits do.
        hit: ShotHit,
        /// The picker it came under.
        picker: Option<PickedBy>,
        /// When it is dropped if it has not started.
        deadline: Instant,
    },
    /// An end behind its begin; at the head it never waits.
    End {
        /// Its counter.
        counter: i64,
        /// When its melee slow comes off, as its [`AbilityInput::End`] says.
        until: Option<Instant>,
    },
    /// An item RPC; at the head, one of the current counter with no running ability of that
    /// counter waits until its deadline has passed (module docs).
    Rpc {
        /// Its counter.
        counter: i64,
        /// The RPC.
        rpc: ItemRpc,
        /// When it is dropped if it has not run.
        deadline: Instant,
    },
}

impl Queued {
    /// Its counter.
    #[must_use]
    pub fn counter(&self) -> i64 {
        match self {
            Self::Begin { counter, .. } | Self::End { counter, .. } | Self::Rpc { counter, .. } => {
                *counter
            }
        }
    }
}

/// A player's interaction, the authority's (module docs).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Interaction {
    /// The current counter: the last begin's that started, or the last Other's.
    current: i64,
    /// The ability it runs, live or ended, until another replaces it or it is cancelled.
    running: Option<Running>,
    /// The queue, oldest first.
    queue: VecDeque<Queued>,
    /// When the owner's cooldowns last ticked; `None` before the first tick.
    ticked: Option<Instant>,
    /// The items of the self-casts the engine began on the owner since its class was set that an
    /// effect the owner holds comes from, whose effects a class switch ends (module docs).
    items: BTreeSet<u64>,
    /// Of those items, the toggles' (0x10E f17) with when each last paid, its f19 (FACT
    /// `FUN_140742d50`), whose f18 an off press waits.
    paid: BTreeMap<u64, Instant>,
    /// The counter of the last [`AbilityInput::ChargedShot`] that drew.
    charged: Option<i64>,
    /// The counter of the last [`AbilityInput::Breath`] taken.
    breathed: Option<i64>,
    /// The item of the last begin of a conveyance form's throw, whose client predicts nothing, so
    /// that its `SetAimDirectionAndFire` draws nothing ([`crate::conveyance_forms`]).
    unpredicted: Option<u64>,
    /// The keys its animated uses will fire, each with when it is due, in time order (module
    /// docs).
    keys: Vec<(Instant, String)>,
    /// The ended melee item whose slow stays, and until when (module docs).
    swing_out: Option<(u64, Instant)>,
}

impl Interaction {
    /// The items of the self-casts the engine began on its owner since its class was set that an
    /// effect the owner held comes from at the last such start, in id order (module docs).
    pub fn items(&self) -> impl Iterator<Item = u64> + '_ {
        self.items.iter().copied()
    }

    /// The current counter.
    #[must_use]
    pub fn current(&self) -> i64 {
        self.current
    }

    /// The ability it runs, live or ended.
    #[must_use]
    pub fn running(&self) -> Option<&Running> {
        self.running.as_ref()
    }

    /// The live ability, if any.
    #[must_use]
    pub fn live(&self) -> Option<&Running> {
        self.running.as_ref().filter(|running| running.is_live())
    }

    /// The queue, oldest first.
    pub fn queued(&self) -> impl Iterator<Item = &Queued> {
        self.queue.iter()
    }

    /// How many entries are queued.
    #[must_use]
    pub fn queued_len(&self) -> usize {
        self.queue.len()
    }

    /// The paths of the queued begins, oldest first.
    fn queued_begins(&self) -> impl Iterator<Item = &str> {
        self.queue.iter().filter_map(|queued| match queued {
            Queued::Begin { path, .. } => Some(path.as_str()),
            Queued::End { .. } | Queued::Rpc { .. } => None,
        })
    }

    /// The begin entry of `begin`, queued now.
    fn queue_begin(&mut self, begin: Begin, now: Instant) {
        self.queue.push_back(Queued::Begin {
            item: begin.item,
            counter: begin.counter,
            path: begin.path,
            hit: begin.hit,
            picker: begin.picker,
            deadline: now + QUEUE_DEADLINE,
        });
    }

    /// Whether a throw of `counter` would throw: its begin is queued, or it runs as a throw that
    /// has not fired, ended or not ([`Registry::awaits_throw`]).
    #[must_use]
    pub fn awaits_throw(&self, counter: i64) -> bool {
        let running = self.running.as_ref().filter(|r| r.counter == counter);
        let unthrown =
            running.is_some_and(|r| matches!(r.kind, RunningKind::Throw { thrown: false, .. }));
        unthrown || self.begin_queued(counter)
    }

    /// Holds its live grapple, fired and not held, by `hold` when the slot type of its item is
    /// one of `slot_types` (FACT `FUN_1406e0bc0`, `FUN_1406e3d40`: the point stored once): whether
    /// it did.
    pub(crate) fn hold_grapple(
        &mut self,
        abilities: &AbilityUses,
        slot_types: &[i64],
        hold: Hold,
    ) -> bool {
        let Some(running) = self.running.as_mut().filter(|running| running.is_live()) else {
            return false;
        };
        let slot_type = abilities.get(&running.path).and_then(|use_| use_.slot_type);
        let RunningKind::Grapple(grapple) = &mut running.kind else {
            return false;
        };
        let holds = grapple.fired.is_some() && grapple.held.is_none();
        let holds = holds && slot_type.is_some_and(|slot_type| slot_types.contains(&slot_type));
        if holds {
            grapple.held = Some(hold);
        }
        holds
    }

    /// Whether `counter` runs as a 0x6C's swings, ended or not ([`Registry::swings`]).
    #[must_use]
    pub fn swings(&self, counter: i64) -> bool {
        let running = self.running.as_ref().filter(|r| r.counter == counter);
        running.is_some_and(|r| matches!(r.kind, RunningKind::Swings))
    }

    /// Whether a begin of `counter` is queued, scanning back from the tail (FACT,
    /// `FUN_1408cde30`).
    fn begin_queued(&self, counter: i64) -> bool {
        self.queue
            .iter()
            .rev()
            .any(|queued| matches!(queued, Queued::Begin { counter: c, .. } if *c == counter))
    }

    /// Queues an RPC of `counter` that arrived at `now` before the end of its counter, or at the
    /// tail (FACT, `FUN_1408cd820`).
    fn queue_rpc(&mut self, counter: i64, rpc: ItemRpc, now: Instant) {
        let entry = Queued::Rpc {
            counter,
            rpc,
            deadline: now + QUEUE_DEADLINE,
        };
        let end = self
            .queue
            .iter()
            .position(|queued| matches!(queued, Queued::End { counter: c, .. } if *c == counter));
        match end {
            Some(at) => self.queue.insert(at, entry),
            None => self.queue.push_back(entry),
        }
    }
}

/// A begin of an item the engine runs, keyed by its ability's path (module docs).
#[derive(Clone, Debug)]
struct Begin {
    item: u64,
    counter: i64,
    path: String,
    hit: ShotHit,
    picker: Option<PickedBy>,
}

/// A shooter's shot the interaction let through, whose bullet the hand-off fires at once
/// (`Instance::fire`; module docs).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Fire {
    /// The owner's entity.
    pub(crate) owner: EntityId,
    /// The item its interaction began with.
    pub(crate) item: u64,
    /// Its ability's path.
    pub(crate) path: String,
    /// The draw its Shot took from the owner's [`Prediction`] at its arrival: the bullet's f7.
    pub(crate) draw: u64,
    /// Where the shot leaves, as the client sent it.
    pub(crate) origin: [f32; 3],
    /// Its direction.
    pub(crate) direction: [f32; 3],
    /// When its Shot arrived: the bullets' rate cap measures the arrivals, so the Shots one queue
    /// run releases fire as they came ([`crate::ability_entities`]).
    pub(crate) arrived: Instant,
    /// Its number among its hold's Shots, from 0: which of the shooter's bullet prefabs it fires.
    /// The client's index advances per bullet fired (FACT `FUN_14078d6f0`, `FUN_14078e3e0`), a
    /// fan's per shot (FACT `FUN_140697cf0`);
    /// trvd counts every Shot it receives, fired here or not, to keep step with the client's
    /// predicted bullets (INFERRED); each Begin starts again at 0 (ours). A charged shooter's is
    /// the key of the tier it fires.
    pub(crate) shot: u32,
    /// What its bullet's hits do.
    pub(crate) hit: ShotHit,
    /// A cave module tool's hook, `None` for every other shot ([`HookPick`]).
    pub(crate) hook: Option<HookPick>,
}

/// A cave module tool's hook (`crate::geode::tools`): which of its 0x27C's f30 hooks it fires, by
/// its [`GRAPPLE_HOOK`] value, and for how long, its range through [`GRAPPLE_RANGE`] over its f0
/// speed (FACT the `hookshot_0N` upgrades' and the claw companions' names; INFERRED the range as
/// f0 × f1, `FUN_1406e2980`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HookPick {
    /// Its index among the hooks.
    pub(crate) index: usize,
    /// Its life in seconds.
    pub(crate) life: f32,
}

/// The named values of a grapple that a cave module tool's modifiers change (FACT the install's
/// `hookshot_effect_free`, `companion/claw_*_effect` and `hookshot_0N` upgrades).
const GRAPPLE_COST: &str = "grapple_use_cost";
/// Its hook's index among f30.
const GRAPPLE_HOOK: &str = "grapple_bullet_index";
/// Its range, f0 × f1.
const GRAPPLE_RANGE: &str = "grapple_range";

/// A summon's release at its end, which the hand-off summons at once (`Sim::summon`; module
/// docs).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Release {
    /// The caster's entity.
    pub(crate) owner: EntityId,
    /// Its ability's path.
    pub(crate) path: String,
    /// Its latest aim, `None` when no `SetDirection` came.
    pub(crate) aim: Option<Aim>,
}

/// What the player's part hands off once the player is released, in the order it recorded them
/// (`Instance::hand_off`; module docs).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Handed {
    /// A shot let through: its bullet fires.
    Fire(Fire),
    /// The bullets of a fan's or a multishot's shot let through, which the bullets' rate cap
    /// counts as one shot ([`crate::ability_entities`]).
    Volley(Vec<Fire>),
    /// A summon's release: it summons.
    Release(Release),
    /// The begin of a self-cast with a finder, whose effects go on the finder's targets
    /// (`Instance::cast`).
    Cast {
        /// The caster's entity.
        owner: EntityId,
        /// Its ability's path.
        path: String,
    },
    /// A shot of a hold, which plays its state's next text key on the owner
    /// ([`libretrv_content::tables::ShotKeys`], `Instance::text_key`).
    Shot {
        /// The owner's entity.
        owner: EntityId,
        /// Its ability's path.
        path: String,
        /// Its number among its hold's shots.
        shot: u32,
    },
    /// A teleport's move, which hits on its way (`Sim::dash`).
    Dash {
        /// The player's entity.
        owner: EntityId,
        /// Its ability's path.
        path: String,
        /// Where the authority had the player.
        from: [f32; 3],
        /// Where it lands.
        to: [f32; 3],
    },
    /// A leap's slam where its player stands (`Sim::leap_slam`).
    Slam {
        /// The player's entity.
        owner: EntityId,
        /// Its ability's path.
        path: String,
    },
    /// A blink's paid move along its unit direction (`Sim::blink`).
    Blink {
        /// The player's entity.
        owner: EntityId,
        /// Its ability's path.
        path: String,
        /// The direction.
        direction: [f32; 3],
    },
    /// A blast leap's blast over ground: its explosion's spawn, carrying its draw, or a grapple's
    /// landing, with none (module docs).
    Blast(Box<EntitySpawn>),
    /// An animated use's begin, whose state's keys go on its player's clock (module docs).
    Animated {
        /// The player's entity.
        owner: EntityId,
        /// Its ability's path.
        path: String,
        /// Its state.
        state: String,
    },
    /// A grapple's end, whose attach goes at the next tick (module docs).
    Unhook {
        /// The attach.
        attach: EntityId,
    },
    /// A breath's spend of its owner's pool of its fuel type at its arrival, or a multishot's after
    /// its volley (module docs).
    Spend {
        /// The player's entity.
        owner: EntityId,
        /// The fuel type and the spend, f7 and f8.
        spend: (u32, f32),
    },
    /// A begin of an item, which the owner's held 0x5C with s1.f6 follow, and of an item of a bar
    /// slot type above 0, an engine's or an Other's, its triggers hear
    /// ([`crate::effects::Heard::Began`]) and its slot swaps follow ([`crate::effects`]).
    Began {
        /// The player's entity.
        owner: EntityId,
        /// The item the client began, a picker rather than what it plays.
        item: String,
        /// The engine's item's slot type, 0x82 f0, or an Other's on the bar.
        slot_type: Option<i64>,
    },
    /// A spend's set of its owner's whole energy to `energy` of its integer maximum `most`, which
    /// its triggers hear ([`crate::effects::Heard::Energy`]).
    Energy {
        /// The player's entity.
        owner: EntityId,
        /// The new whole number.
        energy: i32,
        /// The integer maximum.
        most: i32,
    },
    /// A self-cast's consume of one of its item's charges (`Sim::consume`, [`crate::flask`]).
    Consume {
        /// The player's entity.
        owner: EntityId,
        /// Its ability's path.
        path: String,
    },
    /// A refused begin of an item whose use consumes its charges: its pool told as it is
    /// (`Sim::unconsumed`, [`crate::flask`]).
    Unconsumed {
        /// The player's entity.
        owner: EntityId,
        /// The item's path.
        path: String,
    },
    /// A toggle's off press's end, which removes its item's effects (`Sim::end_toggle`).
    ToggleOff {
        /// The player's entity.
        owner: EntityId,
        /// The toggle's item.
        item: u64,
    },
    /// Any end of a live ability whose begin its owner's triggers heard at `slot_type`, which their
    /// f20 hears (`Sim::hear_end`).
    Ended {
        /// The player's entity.
        owner: EntityId,
        /// The slot type its begin was heard at.
        slot_type: i64,
    },
}

/// What asks a charge's flight to go on or stop ([`Instance::fly`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fly {
    /// A new position of its player.
    Moved,
    /// The tick.
    Tick,
    /// A later begin of its player, which its client sends only once it stopped (INFERRED).
    Begin,
}

/// A self-cast's effects, to put on its caster once the player is released (module docs).
#[derive(Clone, Debug)]
struct SelfApply {
    /// The caster, which holds them.
    owner: EntityId,
    /// The item's entity id.
    item: u64,
    /// Its f2, in order.
    effects: Vec<String>,
    /// Its f20: the caster casts them and the item is their source; else the item casts them.
    caster_casts: bool,
}

/// What the player's instance asked before the player was borrowed, for its check (module docs).
#[derive(Clone, Debug, Default)]
struct Asked {
    /// The 0x10E paths whose f2 effects do not all pass CanApply on the owner
    /// ([`Instance::cannot_apply`]).
    cannot_apply: BTreeSet<String>,
    /// The paths of the owner's bar whose own requirements, all read, it fails
    /// ([`Instance::unmet`]).
    unmet: BTreeSet<String>,
    /// The begins of items whose use consumes their charges that show none ([`crate::flask`]).
    empty: BTreeSet<String>,
    /// The items of the owner's record that an effect it holds comes from
    /// ([`Instance::held_items`]).
    holding: BTreeSet<u64>,
    /// Whether the owner holds a stun ([`crate::effects::EffectStore::holds_stun`]) or fuel tiers
    /// that hold its begins (`Sim::tiers_hold`).
    held: bool,
    /// The arriving begins of thrown creatures, by path, each with whether the world bears it as a
    /// piñata ([`Instance::bears_pinata`]).
    pinatas: BTreeMap<String, bool>,
    /// Where the owner's leap would spawn its explosion if it blasted now
    /// ([`Instance::leap_ground`]).
    ground: Option<[f32; 3]>,
    /// The arriving breath's tier with a shot by key, and its spend ([`Instance::breath_tier`]).
    breath: Option<(u64, (u32, f32))>,
    /// The arriving multishot's row ([`Instance::multishot_row`]).
    multishot: Option<Volley>,
    /// Whether the owner or an effect it holds is tagged [`Animated::NO_DODGE`].
    no_dodge: bool,
    /// The owner's cave module tools by path, each with what its suit's upgrades and its held
    /// module modifiers add to its 0x382 ([`crate::geode::tools::asked`]): each runs whatever its
    /// readiness. Empty outside a cave.
    tools: BTreeMap<String, Vec<NamedModifier>>,
}

impl Asked {
    /// `ability`'s 0x382 with what its cave tool adds ([`Asked::tools`]).
    fn modifiers<'a>(&self, ability: &'a AbilityUse) -> Cow<'a, [NamedModifier]> {
        match self.tools.get(&ability.path) {
            Some(more) if !more.is_empty() => {
                Cow::Owned(ability.modifiers.iter().chain(more).cloned().collect())
            }
            _ => Cow::Borrowed(&ability.modifiers),
        }
    }

    /// `path`'s value `name` from `base` through its cave tool's modifiers; `base` for an ability
    /// that is no cave tool.
    fn tool_value(&self, path: &str, name: &str, base: f64) -> f64 {
        (self.tools.get(path)).map_or(base, |mods| NamedModifier::apply(base, name, mods))
    }
}

/// A fan's or a multishot's row's yaws, and its spend of a fuel type ([`AbilityInput::FanShot`]).
type Volley = (Vec<f32>, Option<(u32, f32)>);

/// What one input or one player's tick works with and makes.
struct Scene<'a> {
    owner: SessionId,
    sessions: &'a [SessionId],
    abilities: &'a AbilityUses,
    /// The conveyance forms, whose throws draw nothing and whose uses end at each throw.
    forms: &'a ConveyanceForms,
    /// What the instance asked before the owner was borrowed.
    asked: &'a Asked,
    now: Instant,
    events: Vec<Outgoing>,
    /// What is handed off once the owner is released, in record order.
    handed: Vec<Handed>,
    /// The self-casts started whose effects go on their caster once the owner is released.
    applies: Vec<SelfApply>,
}

impl<'a> Scene<'a> {
    fn new(
        owner: SessionId,
        sessions: &'a [SessionId],
        content: &'a WorldContent,
        asked: &'a Asked,
        now: Instant,
    ) -> Self {
        Self {
            owner,
            sessions,
            abilities: &content.abilities,
            forms: &content.forms,
            asked,
            now,
            events: Vec::new(),
            handed: Vec::new(),
            applies: Vec::new(),
        }
    }

    fn tell_owner(&mut self, event: WorldEvent) {
        self.events.push(Outgoing::new(self.owner, event));
    }

    fn tell_others(&mut self, event: &WorldEvent) {
        let owner = self.owner;
        self.events.extend(
            self.sessions
                .iter()
                .filter(|&&to| to != owner)
                .map(|&to| Outgoing::new(to, event.clone())),
        );
    }

    fn tell_all(&mut self, event: &WorldEvent) {
        self.events.extend(
            self.sessions
                .iter()
                .map(|&to| Outgoing::new(to, event.clone())),
        );
    }

    /// [`Scene::cancel`] of a begin of the item at `path` the engine refused or dropped: an item
    /// whose use consumes its charges also tells its pool as it is ([`crate::flask`]).
    fn refuse(&mut self, player: EntityId, (counter, path): (i64, &str), to: CancelTo) {
        self.cancel(player, counter, to);
        let path = prefab_key(path);
        if self
            .abilities
            .get(&path)
            .is_some_and(AbilityUse::consumes_charges)
        {
            self.handed.push(Handed::Unconsumed {
                owner: player,
                path,
            });
        }
    }

    fn cancel(&mut self, player: EntityId, counter: i64, to: CancelTo) {
        let event = WorldEvent::InteractionCancelled {
            player,
            counter,
            to,
        };
        match to {
            CancelTo::Owner => self.tell_owner(event),
            CancelTo::Viewers => self.tell_all(&event),
        }
    }
}

/// Whether the engine begins `ability`, trvd's rule too: the use kinds the module docs list, not
/// a self-cast with f9 true (UNKNOWN when its effects apply, note section 4.3) nor one with a
/// finder and f20 false (`FUN_1406c0560` → `FUN_1406bd950` unread).
pub fn engine_begins(ability: &AbilityUse) -> bool {
    match &ability.kind {
        UseKind::Shooter(_)
        | UseKind::Fan(_)
        | UseKind::Multishot(_)
        | UseKind::Charged(_)
        | UseKind::BlastLeap(_)
        | UseKind::Thrower(_)
        | UseKind::Launcher(_)
        | UseKind::Dash(_)
        | UseKind::Rush(_)
        | UseKind::Leap(_)
        | UseKind::Channel(_)
        | UseKind::Breath(_)
        | UseKind::Blink(_)
        | UseKind::Grapple(_)
        | UseKind::Animated(_)
        | UseKind::Melee(_) => true,
        UseKind::SelfCast(cast) => !cast.deferred && (ability.finder.is_none() || cast.field_20),
        UseKind::Summon(summon) => RELEASE_AT_END.contains(&summon.release),
        UseKind::ItemEffects(_) | UseKind::FuelPick(_) | UseKind::Other(_) | UseKind::None => false,
    }
}

/// The energy rule of `melee`'s f5: above 0, or with f31 not below 0 (FACT census exe 5).
fn melee_rule(melee: &Melee) -> EnergyRule {
    if melee.debt {
        EnergyRule::NotBelowZero
    } else {
        EnergyRule::AboveZero
    }
}

/// The energy rule of a blast leap's spend: with f18 at any energy, a negative f8 a gain, else
/// above 0 (FACT `FUN_14061f6c0`). Its begin's check stays above 0 (FACT `FUN_14061f5a0`).
fn leap_rule(leap: &BlastLeap) -> EnergyRule {
    if leap.pays_always {
        EnergyRule::NotBelowZero
    } else {
        EnergyRule::AboveZero
    }
}

/// `charges` as a cooldown's.
fn charges(charges: i64) -> i32 {
    i32::try_from(charges).unwrap_or(i32::MAX)
}

/// The cost of `throw`, f11 through `ability`'s `useCost`.
fn throw_cost(ability: &AbilityUse, throw: &Thrower) -> f32 {
    throw.cost_with(&ability.modifiers) as f32
}

/// `target` brought within [`DASH_REACH`] of `at` along its way (FACT `FUN_14075cb10`).
fn clamped(at: [f32; 3], target: [f32; 3]) -> [f32; 3] {
    let way = [0, 1, 2].map(|k| target[k] - at[k]);
    let length = way.iter().map(|k| k * k).sum::<f32>().sqrt();
    if length <= DASH_REACH {
        return target;
    }
    [0, 1, 2].map(|k| at[k] + way[k] / length * DASH_REACH)
}

/// The squared distance from `a` to `b`, in `f32` on the arrays a flight holds, against its `f32`
/// marks (`Position::distance_squared` takes positions and gives an `f64`).
fn squared(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|k| (b[k] - a[k]) * (b[k] - a[k])).sum()
}

/// Whether the effect `effect` passes CanApply on `holder`, which casts it (FACT `FUN_1406bbe00`,
/// which a 0x10E's check asks of each effect of its f2 with the caster as holder,
/// `FUN_140742080`): the effect store's answer at `now` with the caster as holder and as caster,
/// asked before the player is borrowed.
fn can_apply(instance: &Instance, holder: EntityId, effect: &str, now: Instant) -> bool {
    crate::effects::can_apply(instance, holder, holder, effect, now)
}

impl Player {
    /// One input (module docs), a leap's due blast first, or any blast before a begin.
    fn ability_input(&mut self, scene: &mut Scene<'_>, input: AbilityInput) {
        let begins = matches!(
            input,
            AbilityInput::Begin { .. } | AbilityInput::Picked { .. } | AbilityInput::Other { .. }
        );
        self.blast(scene, begins);
        match input {
            AbilityInput::Begin {
                item,
                counter,
                path,
                hit,
            } => {
                if scene.forms.has_throw(&path) {
                    self.interaction_mut().unpredicted = Some(item);
                }
                self.begin_input(
                    scene,
                    Begin {
                        item,
                        counter,
                        path,
                        hit,
                        picker: None,
                    },
                )
            }
            AbilityInput::Picked {
                item,
                counter,
                path,
                hit,
                picker,
            } => self.begin_input(
                scene,
                Begin {
                    item,
                    counter,
                    path,
                    hit,
                    picker: Some(picker),
                },
            ),
            AbilityInput::Verify { .. } => {}
            AbilityInput::Cancel { counter } => self.cancel_counter(scene, counter),
            AbilityInput::End { counter, until, .. } => self.end_arrived(scene, counter, until),
            AbilityInput::Shot {
                counter,
                origin,
                direction,
            } => {
                // One draw per Shot received, before anything queues or drops it (module docs).
                let draw = self.prediction().next_u64();
                let shot = ItemRpc::Shot {
                    origin,
                    direction,
                    draw,
                    arrived: scene.now,
                };
                self.rpc_arrived(scene, counter, shot);
            }
            AbilityInput::ChargedShot {
                counter,
                origin,
                direction,
            } => {
                if counter > 0 && self.interaction().charged == Some(counter) {
                    trace!(session = %scene.owner, "a charged shot's repeat; no draw");
                    return;
                }
                self.interaction_mut().charged = Some(counter);
                let shot = AbilityInput::Shot {
                    counter,
                    origin,
                    direction,
                };
                self.ability_input(scene, shot);
            }
            AbilityInput::FanShot {
                path,
                counter,
                origin,
                direction,
                ..
            } => {
                let row = match scene.abilities.get(&path).map(|use_| &use_.kind) {
                    Some(UseKind::Fan(fan)) => Some((fan.yaws.clone(), None)),
                    Some(UseKind::Multishot(_)) => scene.asked.multishot.clone(),
                    _ => None,
                };
                let Some((yaws, spend)) = row else {
                    trace!(session = %scene.owner, "a fan's shot of no fan nor row; no draw");
                    return;
                };
                // As a Shot's, before anything queues or drops it (module docs).
                let bullets = yaws
                    .iter()
                    // A fan's transform turns by degrees (FACT `FUN_140698210`).
                    .map(|yaw| {
                        let turned = cells::turned(direction, yaw.to_radians());
                        (self.prediction().next_u64(), turned)
                    })
                    .collect();
                let arrived = scene.now;
                let shot = ItemRpc::Fan {
                    path,
                    origin,
                    bullets,
                    spend,
                    arrived,
                };
                self.rpc_arrived(scene, counter, shot);
            }
            AbilityInput::Throw {
                item,
                counter,
                direction,
                ..
            } => {
                let origin = [0.0; 3];
                // A form's throw draws nothing, as its client predicts nothing (module docs).
                if self.interaction().unpredicted == Some(item) {
                    let arrived = scene.now;
                    let shot = ItemRpc::Shot {
                        origin,
                        direction,
                        draw: 0,
                        arrived,
                    };
                    self.rpc_arrived(scene, counter, shot);
                    return;
                }
                let shot = AbilityInput::Shot {
                    counter,
                    origin,
                    direction,
                };
                self.ability_input(scene, shot);
            }
            AbilityInput::Breath {
                counter,
                origin,
                direction,
                ..
            } => {
                if counter > 0 && self.interaction().breathed == Some(counter) {
                    trace!(session = %scene.owner, "a breath's repeat; no draw");
                    return;
                }
                self.interaction_mut().breathed = Some(counter);
                // Its spend and draw as a Shot's, before anything queues or drops it (module docs).
                let owner = self.entity;
                let fires = scene.asked.breath.map(|(key, spend)| {
                    scene.handed.push(Handed::Spend { owner, spend });
                    (key, self.prediction().next_u64())
                });
                let breath = ItemRpc::Breath {
                    origin,
                    direction,
                    fires,
                    arrived: scene.now,
                };
                self.rpc_arrived(scene, counter, breath);
            }
            AbilityInput::Aim {
                counter,
                direction,
                target,
            } => self.rpc_arrived(scene, counter, ItemRpc::Aim(Aim { direction, target })),
            AbilityInput::Blink { counter, direction } => {
                self.rpc_arrived(scene, counter, ItemRpc::Blink(direction));
            }
            AbilityInput::PositionTarget {
                counter,
                target,
                position,
            } => self.rpc_arrived(scene, counter, ItemRpc::PositionTarget(target, position)),
            AbilityInput::Resync { seed } => {
                trace!(session = %scene.owner, "the client seeded its prediction anew");
                self.prediction().reseed(seed);
            }
            AbilityInput::Retier {
                counter,
                item,
                path,
            } => self.rpc_arrived(scene, counter, ItemRpc::Retier { item, path }),
            AbilityInput::Other { counter, path, .. } if self.unthrowable(scene, &path) => {
                debug!(session = %scene.owner, "a throw in a conveyance form other than its own; cancelled");
                scene.refuse(self.entity, (counter, &path), CancelTo::Owner);
            }
            AbilityInput::Other {
                counter,
                path,
                slot_type,
            } => self.other(scene, counter, path, slot_type),
            // Heard by the instance alone (`Instance::ability_input`).
            AbilityInput::Jumped
            | AbilityInput::Rode(_)
            | AbilityInput::Mode(_)
            | AbilityInput::Fish(_) => {}
        }
    }

    /// trvd's switch of the live shot loop `counter`, when it has not shot, to the shooter
    /// `item` at `path` ([`AbilityInput::Retier`]): its item, path and cost, and its cast
    /// modifiers.
    fn retier(&mut self, scene: &mut Scene<'_>, counter: i64, item: u64, path: &str) {
        let Some(UseKind::Shooter(shooter)) = scene.abilities.get(path).map(|use_| &use_.kind)
        else {
            return;
        };
        let running = self.interaction_mut().running.as_mut();
        let Some(running) =
            running.filter(|running| running.is_live() && running.counter == counter)
        else {
            return;
        };
        let RunningKind::ShotLoop { cost, shots: 0, .. } = &mut running.kind else {
            return;
        };
        *cost = shooter.cost;
        let was = std::mem::replace(&mut running.item, item);
        running.path = prefab_key(path);
        self.set_cast(scene, was, Vec::new());
        self.set_cast(scene, item, shooter.cast_modifiers.clone());
    }

    /// A begin as trvd hands it: under its ability's own path when the engine runs it, else an
    /// Other (module docs).
    fn begin_input(&mut self, scene: &mut Scene<'_>, mut begin: Begin) {
        if self.unthrowable(scene, &begin.path) {
            debug!(session = %scene.owner, "a throw in a conveyance form other than its own; cancelled");
            scene.refuse(self.entity, (begin.counter, &begin.path), CancelTo::Owner);
            return;
        }
        let abilities = scene.abilities;
        // A thrown creature the engine cannot run runs as a piñata, its chain unread, or is
        // cancelled.
        let ability = abilities.get(&begin.path);
        // A flask is judged by its use alone (`crate::flask`).
        // A cave's module tool runs whatever its readiness (`crate::geode::tools`).
        let ready = ability.is_some_and(|ability| {
            abilities.engine_ready(&ability.path)
                || abilities.drinkable(&ability.path)
                || scene.asked.tools.contains_key(&ability.path)
        });
        let pinata = ability.and_then(|a| scene.asked.pinatas.get(&a.path).filter(|_| !ready));
        if pinata == Some(&false) {
            debug!(session = %scene.owner, "a throw of a creature the world does not bear; cancelled");
            scene.refuse(self.entity, (begin.counter, &begin.path), CancelTo::Owner);
            return;
        }
        let engine = ability.filter(|ability| match begin.hit {
            ShotHit::Full => (ready || pinata.is_some()) && engine_begins(ability),
            // Its bullets alone fly, so its chain is not read (module docs).
            ShotHit::DamageOnly => matches!(ability.kind, UseKind::Shooter(_)),
        });
        match engine {
            Some(ability) => {
                begin.path.clone_from(&ability.path);
                self.begin_arrived(scene, begin);
            }
            None => {
                // trvd cancelled it: a flask the engine does not run tells its count back.
                if ability.is_some_and(AbilityUse::consumes_charges) {
                    let path = prefab_key(&begin.path);
                    let owner = self.entity;
                    scene.handed.push(Handed::Unconsumed { owner, path });
                }
                let slot_type = ability.and_then(|a| a.slot_type);
                let item = begin.picker.map_or(begin.path, |picker| picker.path);
                self.other(scene, begin.counter, item, slot_type);
            }
        }
    }

    /// Whether `path` is a throw (a 0x72, a 0x2F8 too) other than a conveyance form's own while the
    /// player holds one: its client's use would wait for a key of the throw's animations, which
    /// no form's look plays, and hold every use behind it (FACT `FUN_1407aa970` ends it at that
    /// key or at a stop, `FUN_1408cd070` queues the rest), so it is refused at its begin
    /// (`crate::conveyance_forms`).
    fn unthrowable(&self, scene: &Scene<'_>, path: &str) -> bool {
        let throws = |ability: &AbilityUse| matches!(ability.kind, UseKind::Thrower(_));
        !self.form.0.is_empty()
            && !scene.forms.has_throw(path)
            && scene.abilities.get(path).is_some_and(throws)
    }

    /// A begin arrives (FACT `FUN_1408cd070`, module docs).
    fn begin_arrived(&mut self, scene: &mut Scene<'_>, begin: Begin) {
        let held = self.interaction().queue.len();
        if held == 0 {
            if self.try_start(scene, &begin) {
                return;
            }
        } else if held > QUEUE_HELD_LIMIT {
            debug!(session = %scene.owner, "a begin to a full queue; refused");
            scene.refuse(self.entity, (begin.counter, &begin.path), CancelTo::Owner);
            return;
        }
        trace!(session = %scene.owner, "a begin queued");
        self.interaction_mut().queue_begin(begin, scene.now);
    }

    /// An end arrives (FACT `FUN_1408cde30`).
    fn end_arrived(&mut self, scene: &mut Scene<'_>, counter: i64, until: Option<Instant>) {
        let interaction = self.interaction_mut();
        if interaction.queue.is_empty() && counter == interaction.current {
            self.end_now(scene, counter, until);
        } else if interaction.begin_queued(counter) {
            interaction.queue.push_back(Queued::End { counter, until });
        } else {
            trace!(session = %scene.owner, "an end of no current or queued begin; dropped");
        }
    }

    /// An item RPC arrives (FACT `FUN_1408cd820`, module docs).
    fn rpc_arrived(&mut self, scene: &mut Scene<'_>, counter: i64, rpc: ItemRpc) {
        if counter <= 0 {
            trace!(session = %scene.owner, "an item RPC without a counter; dropped");
            return;
        }
        let interaction = self.interaction_mut();
        if interaction.queue.is_empty() && counter == interaction.current {
            self.rpc_now(scene, counter, rpc);
        } else {
            interaction.queue_rpc(counter, rpc, scene.now);
        }
    }

    /// An Other of the item `item`, bound on the bar at `slot_type`: the queue cleared (ours), the
    /// live ability interrupted, and its counter the current one (module docs).
    fn other(&mut self, scene: &mut Scene<'_>, counter: i64, item: String, slot_type: Option<i64>) {
        self.clear_queue(scene);
        self.end_swing_out(scene, None);
        if self.cancel_live(scene).is_some() {
            trace!(session = %scene.owner, "another begin interrupted the live ability");
        }
        let interaction = self.interaction_mut();
        interaction.running = None;
        interaction.current = counter;
        let owner = self.entity;
        scene.handed.push(Handed::Began {
            owner,
            item,
            slot_type,
        });
    }

    /// Clears the queue, each begin in it getting its `CancelInteractionRPC (counter)` to the
    /// owner as at its deadline (ours, module docs).
    fn clear_queue(&mut self, scene: &mut Scene<'_>) {
        let entity = self.entity;
        for queued in self.interaction_mut().queue.drain(..) {
            if let Queued::Begin { counter, path, .. } = queued {
                scene.refuse(entity, (counter, &path), CancelTo::Owner);
            }
        }
    }

    /// The check of a begin of `ability` on `item`, CanBegin as trvd keeps it (module docs).
    fn may_begin(&mut self, scene: &Scene<'_>, ability: &AbilityUse, item: u64) -> bool {
        // The stun and the fuel tiers, asked before the player was borrowed (module docs).
        if self.death.is_some() || scene.asked.held {
            return false;
        }
        let now = scene.now;
        // A toggle's off press waits its f18 after the last paying begin, and nothing else.
        if let UseKind::SelfCast(cast) = &ability.kind
            && self.toggles_off(scene, cast, item)
        {
            let wait = Duration::try_from_secs_f64(cast.toggle_wait).unwrap_or_default();
            let paid = self.interaction().paid.get(&item);
            return paid.is_none_or(|paid| paid.checked_add(wait).is_some_and(|due| now >= due));
        }
        let energy = match &ability.kind {
            UseKind::Shooter(shooter)
            | UseKind::Fan(Fan { shooter, .. })
            | UseKind::Multishot(Multishot { shooter, .. }) => {
                let cost = shooter.cost as f32;
                self.energy(now).may_begin(cost, EnergyRule::AboveZero)
            }
            UseKind::Summon(summon) => self
                .energy(now)
                .may_begin(summon.cost, EnergyRule::AboveZero),
            UseKind::Charged(charged) => self
                .energy(now)
                .may_begin(charged.cost(), EnergyRule::AboveZero),
            UseKind::BlastLeap(leap) => self
                .energy(now)
                .may_begin(leap.cost as f32, EnergyRule::AboveZero),
            UseKind::SelfCast(cast) => {
                let cost = cast.cost_with(&scene.asked.modifiers(ability)) as f32;
                self.energy(now).may_begin(cost, EnergyRule::NotBelowZero)
            }
            UseKind::Thrower(throw) => self
                .energy(now)
                .may_begin(throw_cost(ability, throw), EnergyRule::AboveZero),
            UseKind::Dash(Dash { cost, .. })
            | UseKind::Rush(Rush { cost, .. })
            | UseKind::Leap(LeapUse { cost, .. })
            | UseKind::Blink(Blink { cost, .. }) => self
                .energy(now)
                .may_begin(*cost as f32, EnergyRule::AboveZero),
            UseKind::Melee(melee) => self
                .energy(now)
                .may_begin(melee.cost as f32, melee_rule(melee)),
            // Above 0 for a cost of 1 or more alone (FACT `FUN_1406e2340`).
            UseKind::Grapple(Grapple { cost, .. }) => {
                let cost = scene
                    .asked
                    .tool_value(&ability.path, GRAPPLE_COST, *cost as f64);
                let energy = self.energy(now);
                cost < 1.0 || energy.may_begin(cost as f32, EnergyRule::AboveZero)
            }
            // Not below 0 with a cost, and never tagged `no dodge` (FACT `FUN_140672b70`).
            UseKind::Animated(Animated { cost, .. }) => {
                let energy = self.energy(now);
                !scene.asked.no_dodge && energy.may_begin(*cost as f32, EnergyRule::NotBelowZero)
            }
            // A channel's f23 health a tick is not run (`ChannelUse::runs_whole`), and a breath
            // costs nothing (FACT, no field).
            UseKind::Launcher(_) | UseKind::Channel(_) | UseKind::Breath(_) => true,
            UseKind::ItemEffects(_) | UseKind::FuelPick(_) | UseKind::Other(_) | UseKind::None => {
                false
            }
        };
        // A 0x10E's CanApply, asked of its f2 before the player was borrowed (module docs), and a
        // flask's charge.
        let effects = !scene.asked.cannot_apply.contains(&ability.path);
        let met = !scene.asked.unmet.contains(&ability.path);
        let charged = !scene.asked.empty.contains(&ability.path);
        energy && effects && met && charged && self.cooldowns().ready(&ability.path)
    }

    /// Starts `begin` when its check passes, interrupting the live ability first: whether it
    /// started.
    fn try_start(&mut self, scene: &mut Scene<'_>, begin: &Begin) -> bool {
        let abilities = scene.abilities;
        let Some(ability) = abilities.get(&begin.path) else {
            return false;
        };
        let picker = begin.picker.as_ref();
        // Its picker's cooldown and own requirements hold it too.
        let holds = |path: &str| !self.cooldowns().ready(path) || scene.asked.unmet.contains(path);
        let held = picker
            .is_some_and(|picker| holds(&picker.path) || picker.fuel.as_deref().is_some_and(holds));
        if held || !self.may_begin(scene, ability, begin.item) {
            return false;
        }
        // Judged as its check judged it: the cancel below may take its item off the record.
        let off = matches!(&ability.kind,
            UseKind::SelfCast(cast) if self.toggles_off(scene, cast, begin.item));
        self.end_swing_out(scene, Some(begin.item));
        if self.cancel_live(scene).is_some() {
            trace!(session = %scene.owner, "a begin interrupted the live ability");
        }
        self.start(scene, begin, ability, off);
        true
    }

    /// Starts `begin` of `ability`, whose check passed (module docs), under the ability's own path,
    /// a toggle's off press when `off`.
    fn start(&mut self, scene: &mut Scene<'_>, begin: &Begin, ability: &AbilityUse, off: bool) {
        if !engine_begins(ability) {
            return;
        }
        let now = scene.now;
        let path = ability.path.as_str();
        scene.tell_others(&WorldEvent::InteractionStarted {
            player: self.entity,
            item: begin
                .picker
                .as_ref()
                .map_or(begin.item, |picker| picker.item),
        });
        let item = begin.picker.as_ref().map_or(path, |picker| &picker.path);
        let abilities = scene.abilities;
        let fuel = begin
            .picker
            .as_ref()
            .and_then(|picker| picker.fuel.as_deref());
        let fuel = fuel.and_then(|fuel| abilities.get(fuel));
        let slot_type = fuel.map_or(ability.slot_type, |fuel| fuel.slot_type);
        if let Some(fuel) = fuel
            && let UseKind::FuelPick(pick) = &fuel.kind
        {
            self.start_cooldown(scene, &fuel.path, pick.cooldown, ("", ""), 1);
        }
        // A picker's own f1 starts at its begin (FACT `FUN_1406e5610`).
        let picked = begin.picker.as_ref().and_then(|by| abilities.get(&by.path));
        if let Some(picker) = picked.filter(|picker| picker.pick_cooldown > 0.0) {
            self.start_cooldown(scene, &picker.path, picker.pick_cooldown, ("", ""), 1);
        }
        let (owner, item) = (self.entity, item.to_owned());
        scene.handed.push(Handed::Began {
            owner,
            item,
            slot_type,
        });
        let heard = slot_type.filter(|&t| t > 0);
        let kind = match &ability.kind {
            UseKind::Shooter(shooter)
            | UseKind::Fan(Fan { shooter, .. })
            | UseKind::Multishot(Multishot { shooter, .. }) => {
                let max = charges(shooter.charges);
                self.start_cooldown(scene, path, shooter.cooldown, ("", ""), max);
                if begin.hit == ShotHit::Full {
                    self.set_cast(scene, begin.item, shooter.cast_modifiers.clone());
                }
                RunningKind::ShotLoop {
                    cost: shooter.cost,
                    shots: 0,
                    hit: begin.hit,
                    cooldown: None,
                }
            }
            UseKind::Summon(summon) => {
                self.spend(scene, summon.cost, EnergyRule::AboveZero);
                let strings = ("", "");
                let max = charges(summon.charges);
                self.start_cooldown(scene, path, summon.cooldown, strings, max);
                self.set_cast(scene, begin.item, summon.cast_modifiers.clone());
                RunningKind::Summon { aim: None }
            }
            // A toggle's off press pays, starts and applies nothing (FACT `FUN_140742d50`).
            UseKind::SelfCast(_) if off => RunningKind::SelfCast { off: true },
            UseKind::SelfCast(cast) => {
                let modifiers = scene.asked.modifiers(ability);
                let cost = cast.cost_with(&modifiers) as f32;
                let duration = cast.cooldown_with(&modifiers);
                self.spend(scene, cost, EnergyRule::NotBelowZero);
                let strings = (cast.cooldown_vfx.as_str(), cast.cooldown_sound.as_str());
                self.start_cooldown(scene, path, duration, strings, charges(cast.charges));
                // A flask's charge, before its effects go on (`crate::flask`).
                if ability.consumes_charges() {
                    scene.handed.push(Handed::Consume {
                        owner: self.entity,
                        path: path.to_owned(),
                    });
                }
                // Its effects on the caster once the player is released, or a cast for the
                // finder's targets (module docs).
                if ability.finder.is_some() {
                    scene.handed.push(Handed::Cast {
                        owner: self.entity,
                        path: path.to_owned(),
                    });
                } else if !cast.effects.is_empty() {
                    scene.applies.push(SelfApply {
                        owner: self.entity,
                        item: begin.item,
                        effects: cast.effects.clone(),
                        caster_casts: cast.field_20,
                    });
                    // Its effects come from its item, which a class switch ends them by; the
                    // record is cut to the effects held once they are on.
                    let interaction = self.interaction_mut();
                    interaction.items.insert(begin.item);
                    if cast.toggle {
                        interaction.paid.insert(begin.item, now);
                    }
                }
                RunningKind::SelfCast { off: false }
            }
            UseKind::Thrower(throw) => {
                let slow = crate::mobs::sheet::slow(throw.slow, THROWN_LABEL, THROWN_FLAGS);
                self.set_cast(scene, begin.item, vec![slow]);
                RunningKind::Throw {
                    thrown: false,
                    hit: begin.hit,
                    released: None,
                }
            }
            // It costs nothing the engine runs (`Launcher::runs_all`); its cooldown starts at each
            // shot (module docs).
            UseKind::Launcher(launcher) => RunningKind::ShotLoop {
                cost: 0,
                shots: 0,
                hit: begin.hit,
                cooldown: Some(f64::from(launcher.cooldown)),
            },
            // Its f5 at the begin alone, where the exe spends it at each swing start (no listed
            // loop has one).
            UseKind::Melee(melee) => {
                self.spend(scene, melee.cost as f32, melee_rule(melee));
                let max = charges(melee.charges);
                self.start_cooldown(scene, path, melee.cooldown, ("", ""), max);
                self.set_cast(scene, begin.item, melee.cast_modifiers.clone());
                RunningKind::Swings
            }
            // Its energy and cooldown wait for its shot (FACT `FUN_140642460`).
            UseKind::Charged(charged) => {
                self.set_cast(scene, begin.item, charged.cast_modifiers.clone());
                RunningKind::Charge { fired: false }
            }
            // Its blast waits for f6 (FACT `FUN_14061fea0`; module docs).
            UseKind::BlastLeap(leap) => {
                self.spend(scene, leap.cost as f32, leap_rule(leap));
                self.start_cooldown(scene, path, f64::from(leap.cooldown), ("", ""), 1);
                self.set_cast(scene, begin.item, leap.cast_modifiers.clone());
                if !leap.effects.is_empty() {
                    scene.applies.push(SelfApply {
                        owner: self.entity,
                        item: begin.item,
                        effects: leap.effects.clone(),
                        caster_casts: true,
                    });
                    // A class switch ends them, as a self-cast's (module docs).
                    self.interaction_mut().items.insert(begin.item);
                }
                RunningKind::BlastLeap { blasted: false }
            }
            // Its slow until its end, and a cooldown of f24 (FACT `FUN_14075cd50`).
            UseKind::Dash(dash) => {
                let slow = crate::mobs::sheet::slow(dash.slow, CHARGE_LABEL, CHARGE_FLAGS);
                self.set_cast(scene, begin.item, vec![slow]);
                self.start_cooldown(scene, path, dash.cooldown, ("", ""), 1);
                RunningKind::Dash { target: None }
            }
            // So too a charge's, whose jump at its end pays (FACT `FUN_14075cd50`).
            UseKind::Rush(rush) => {
                let slow = crate::mobs::sheet::slow(rush.slow, CHARGE_LABEL, CHARGE_FLAGS);
                self.set_cast(scene, begin.item, vec![slow]);
                self.start_cooldown(scene, path, rush.cooldown, ("", ""), 1);
                RunningKind::Rush {
                    target: None,
                    flight: None,
                }
            }
            // So too a leap's (FACT `FUN_14075cd50`).
            UseKind::Leap(leap) => {
                let slow = crate::mobs::sheet::slow(leap.slow, CHARGE_LABEL, CHARGE_FLAGS);
                self.set_cast(scene, begin.item, vec![slow]);
                self.start_cooldown(scene, path, leap.cooldown, ("", ""), 1);
                RunningKind::Leap {
                    target: None,
                    flight: None,
                }
            }
            // Its f14 until its end and its f17 from its begin (FACT `FUN_1406d8fe0`); it ticks
            // at the instance (`Instance::channel_due`).
            UseKind::Channel(channel) => {
                self.set_cast(scene, begin.item, channel.mods.clone());
                self.start_cooldown(scene, path, channel.cooldown, ("", ""), 1);
                RunningKind::Channel { ticked: 0 }
            }
            // No cost and no cooldown (FACT, no field); it waits for its RPC.
            UseKind::Breath(_) => RunningKind::Breath { fired: false },
            // Nothing on the authority until its `SetDirection` (FACT `FUN_1407a48b0`).
            UseKind::Blink(_) => RunningKind::Blink { blinked: false },
            // Nothing at its begin either (FACT `FUN_1406e4040`).
            UseKind::Grapple(_) => RunningKind::Grapple(Grappling::default()),
            // Its f3 and f5, and its keys from now (FACT `FUN_140672ef0`; module docs).
            UseKind::Animated(animated) => {
                if animated.cost != 0 {
                    self.spend(scene, animated.cost as f32, EnergyRule::NotBelowZero);
                }
                let strings = (
                    animated.cooldown_vfx.as_str(),
                    animated.cooldown_sound.as_str(),
                );
                self.start_cooldown(scene, path, animated.cooldown, strings, 1);
                scene.handed.push(Handed::Animated {
                    owner: self.entity,
                    path: path.to_owned(),
                    state: animated.state.clone(),
                });
                RunningKind::Animated
            }
            UseKind::ItemEffects(_) | UseKind::FuelPick(_) | UseKind::Other(_) | UseKind::None => {
                return;
            }
        };
        trace!(session = %scene.owner, "an ability started");
        let running = Running {
            item: begin.item,
            path: path.to_owned(),
            counter: begin.counter,
            start: now,
            ended: false,
            heard,
            kind,
        };
        let interaction = self.interaction_mut();
        interaction.current = begin.counter;
        interaction.running = Some(running);
    }

    /// Spends `cost` by `rule`, the owner told the new whole number when it changed: whether it
    /// was paid.
    fn spend(&mut self, scene: &mut Scene<'_>, cost: f32, rule: EnergyRule) -> bool {
        let stats = self.energy_stats();
        let spent = self.energy(scene.now).spend(cost, rule, stats);
        if let Some(energy) = spent.changed() {
            let owner = self.entity;
            scene.tell_owner(WorldEvent::EnergySet {
                player: owner,
                energy,
            });
            let most = stats.max_integer();
            scene.handed.push(Handed::Energy {
                owner,
                energy,
                most,
            });
        }
        spent != Spend::Refused
    }

    /// Starts `path`'s cooldown, the owner told the entry when the start made or changed it.
    fn start_cooldown(
        &mut self,
        scene: &mut Scene<'_>,
        path: &str,
        duration: f64,
        (vfx, sound): (&str, &str),
        max_charges: i32,
    ) {
        let started =
            self.cooldowns_mut()
                .start(path, duration, vfx, sound, max_charges, NO_REDUCTION);
        if let Some(started) = started {
            scene.tell_owner(started.told(self.entity));
        }
    }

    /// Sets the cast modifiers of `item` to `modifiers` ([`Source::Cast`]), every player present
    /// told of the change.
    fn set_cast(&mut self, scene: &mut Scene<'_>, item: u64, modifiers: Vec<Modifier>) {
        let change = self.stats.set(Source::Cast(item), modifiers);
        if !change.is_empty() {
            scene.tell_all(&WorldEvent::StatsChanged {
                player: self.entity,
                change,
            });
        }
    }

    /// Takes off the slow a melee's swing-out kept (module docs), told as [`Player::set_cast`]
    /// tells, but of `kept`, whose begin sets it again.
    fn end_swing_out(&mut self, scene: &mut Scene<'_>, kept: Option<u64>) {
        let out = self.interaction_mut().swing_out.take();
        if let Some((item, _)) = out.filter(|(item, _)| kept != Some(*item)) {
            self.set_cast(scene, item, Vec::new());
        }
    }

    /// Cancels the live ability through its kind's OnCancel, sending no cancel (module docs):
    /// its counter when one was live, its cast modifiers or slow removed, its end heard, and a
    /// toggle's off press done as at its end (INFERRED). An ended
    /// ability stays.
    fn cancel_live(&mut self, scene: &mut Scene<'_>) -> Option<i64> {
        let running = self
            .interaction_mut()
            .running
            .take_if(|running| running.is_live())?;
        self.set_cast(scene, running.item, Vec::new());
        self.heard_end(scene, running.heard);
        if running.kind == (RunningKind::SelfCast { off: true }) {
            self.toggle_off(scene, running.item);
        }
        match running.kind {
            RunningKind::Grapple(Grappling {
                released: Some(_),
                held: None,
                ..
            }) => {
                self.cut_cooldown(&running.path, 0.0);
                self.cut_miss(scene.abilities, &running.path);
            }
            RunningKind::Grapple(Grappling {
                held: Some(hold), ..
            }) => {
                self.unhook(scene, &running.path, hold.attach, false);
                self.cut_cooldown(&running.path, 0.0);
            }
            _ => {}
        }
        Some(running.counter)
    }

    /// Whether a begin of `cast` on `item` is a toggle's off press: its owner holds an effect of
    /// the item, as asked and not taken off since (FACT `FUN_1406bfd80`; module docs).
    fn toggles_off(&self, scene: &Scene<'_>, cast: &SelfCast, item: u64) -> bool {
        let items = &self.interaction().items;
        cast.toggle && scene.asked.holding.contains(&item) && items.contains(&item)
    }

    /// The end of a toggle's off press on `item`: the item's effects handed off to be removed
    /// (FACT `FUN_140742470`), and the item off the record.
    fn toggle_off(&mut self, scene: &mut Scene<'_>, item: u64) {
        let interaction = self.interaction_mut();
        interaction.items.remove(&item);
        interaction.paid.remove(&item);
        let owner = self.entity;
        scene.handed.push(Handed::ToggleOff { owner, item });
    }

    /// The end of a live ability heard at `heard`, handed off ([`Handed::Ended`]).
    fn heard_end(&self, scene: &mut Scene<'_>, heard: Option<i64>) {
        if let Some(slot_type) = heard {
            let owner = self.entity;
            scene.handed.push(Handed::Ended { owner, slot_type });
        }
    }

    /// What of the interaction names an item not in `kept` goes (module docs): the live ability
    /// through [`Player::cancel_live`], sending nothing, as the clients cancel theirs at the
    /// item's removal (FACT `FUN_140766b40`), an ended leap's pending blast, and each queued begin
    /// of such an item cancelled to the owner, as [`Player::clear_queue`] does (ours), the queued
    /// RPCs and ends of their counters going with them.
    fn cancel_gone(&mut self, scene: &mut Scene<'_>, kept: &[u64]) {
        let live = self.interaction().live().map(|running| running.item);
        let cancelled = live
            .filter(|item| !kept.contains(item))
            .and_then(|_| self.cancel_live(scene));
        if cancelled.is_some() {
            trace!(session = %scene.owner, "the live ability's item left the bar; cancelled");
        }
        self.drop_blast(scene, |running| !kept.contains(&running.item));
        if let Some((item, _)) = self.interaction().swing_out
            && !kept.contains(&item)
        {
            self.end_swing_out(scene, None);
        }
        let mut gone: Vec<(i64, String)> = Vec::new();
        self.interaction_mut().queue.retain(|queued| match queued {
            Queued::Begin {
                item,
                counter,
                path,
                ..
            } if !kept.contains(item) => {
                gone.push((*counter, path.clone()));
                false
            }
            Queued::Begin { .. } => true,
            Queued::End { counter, .. } | Queued::Rpc { counter, .. } => {
                cancelled != Some(*counter) && !gone.iter().any(|(c, _)| c == counter)
            }
        });
        for (counter, path) in gone {
            scene.refuse(self.entity, (counter, &path), CancelTo::Owner);
        }
    }

    /// trvd takes back the begin `counter` ([`AbilityInput::Cancel`]); when it ended, only its
    /// leap's pending blast goes, and nothing when it is gone.
    fn cancel_counter(&mut self, scene: &mut Scene<'_>, counter: i64) {
        let live = self.interaction().live().map(|running| running.counter);
        if live == Some(counter) {
            self.cancel_live(scene);
            scene.cancel(self.entity, counter, CancelTo::Viewers);
        }
        self.drop_blast(scene, |running| running.counter == counter);
        if self
            .interaction()
            .running
            .as_ref()
            .is_some_and(|r| r.counter == counter)
        {
            self.end_swing_out(scene, None);
        }
        let queued = self
            .interaction()
            .queue
            .iter()
            .find_map(|queued| match queued {
                Queued::Begin {
                    counter: c, path, ..
                } if *c == counter => Some(path.clone()),
                _ => None,
            });
        if let Some(path) = queued {
            scene.refuse(self.entity, (counter, &path), CancelTo::Owner);
        }
        let queue = &mut self.interaction_mut().queue;
        queue.retain(|queued| queued.counter() != counter);
    }

    /// Drops the pending blast of the running blast leap, ended or not, and the flight of the
    /// running charge or leap, when `drops` says so (module docs): it never blasts, and draws
    /// nothing; it hits nothing more, and a leap's end is heard.
    fn drop_blast(&mut self, scene: &mut Scene<'_>, drops: impl FnOnce(&Running) -> bool) {
        let running = self.interaction_mut().running.as_mut();
        let Some(running) = running.filter(|running| drops(running)) else {
            return;
        };
        match &mut running.kind {
            RunningKind::BlastLeap { blasted } => *blasted = true,
            RunningKind::Rush { flight, .. } => *flight = None,
            RunningKind::Leap { flight, .. } => {
                *flight = None;
                let heard = running.heard.take();
                self.heard_end(scene, heard);
            }
            _ => {}
        }
    }

    /// The end of the live ability of `counter`, a melee's slow kept `until` (module docs); nothing
    /// when none is.
    fn end_now(&mut self, scene: &mut Scene<'_>, counter: i64, until: Option<Instant>) {
        let Some(running) = self
            .interaction_mut()
            .running
            .as_mut()
            .filter(|running| running.counter == counter && running.is_live())
        else {
            return;
        };
        if matches!(running.kind, RunningKind::Grapple(_)) {
            self.release(scene);
            return;
        }
        running.ended = true;
        if let RunningKind::Throw {
            thrown: false,
            released,
            ..
        } = &mut running.kind
        {
            *released = Some(scene.now);
        }
        let leaps = matches!(running.kind, RunningKind::Leap { .. });
        // A leap's is heard after its slam (`Player::leap`, `Instance::leap_flight`).
        let heard = running.heard.take_if(|_| !leaps);
        let (item, path) = (running.item, running.path.clone());
        let off = running.kind == (RunningKind::SelfCast { off: true });
        let now = scene.now;
        let swing_out = until
            .filter(|until| *until > now && running.kind == RunningKind::Swings)
            .map(|until| (item, until.min(now + MAX_SWING_OUT)));
        let (aim, dash) = match running.kind {
            RunningKind::Summon { aim } => (Some(aim), None),
            RunningKind::Dash { target }
            | RunningKind::Rush { target, .. }
            | RunningKind::Leap { target, .. } => (None, target),
            RunningKind::ShotLoop { .. }
            | RunningKind::SelfCast { .. }
            | RunningKind::Throw { .. }
            | RunningKind::Charge { .. }
            | RunningKind::BlastLeap { .. }
            | RunningKind::Channel { .. }
            | RunningKind::Breath { .. }
            | RunningKind::Blink { .. }
            | RunningKind::Grapple(_)
            | RunningKind::Animated
            | RunningKind::Swings => (None, None),
        };
        trace!(session = %scene.owner, "an ability ended");
        scene.tell_others(&WorldEvent::InteractionEnded {
            player: self.entity,
        });
        self.heard_end(scene, heard);
        // A summon the engine runs releases at its end (RELEASE_AT_END).
        if leaps {
            self.leap(scene, (item, &path), dash);
        } else if let Some(aim) = aim {
            let owner = self.entity;
            scene
                .handed
                .push(Handed::Release(Release { owner, path, aim }));
        } else if let Some(target) = dash {
            self.dash(scene, &path, target);
            self.jump(scene, &path, target);
        }
        // Its cast modifiers go, and a throw's slow its throw left (ours: the exe's end throws,
        // `FUN_1407a9b20`), but a melee's swing-out's.
        if swing_out.is_some() {
            self.interaction_mut().swing_out = swing_out;
        } else {
            self.set_cast(scene, item, Vec::new());
        }
        if off {
            self.toggle_off(scene, item);
        }
    }

    /// The running leap's blast, once, past its start + f6 or before a later begin, `begins`
    /// (module docs): with ground below, the owner's next draw and its explosion handed off.
    fn blast(&mut self, scene: &mut Scene<'_>, begins: bool) {
        let (abilities, now) = (scene.abilities, scene.now);
        let alive = self.death.is_none();
        let Some(running) = self.interaction_mut().running.as_mut().filter(|_| alive) else {
            return;
        };
        let RunningKind::BlastLeap { blasted } = &mut running.kind else {
            return;
        };
        let Some(UseKind::BlastLeap(leap)) = abilities.get(&running.path).map(|use_| &use_.kind)
        else {
            return;
        };
        let delay = Duration::try_from_secs_f32(leap.delay).unwrap_or_default();
        if *blasted || (!begins && now <= running.start + delay) {
            return;
        }
        *blasted = true;
        let Some(at) = scene.asked.ground else {
            trace!(session = %scene.owner, "a leap blasted over no ground");
            return;
        };
        let spawn = EntitySpawn::new(&leap.explosion, at, self.entity);
        let draw = Some(self.prediction().next_u64());
        scene
            .handed
            .push(Handed::Blast(Box::new(EntitySpawn { draw, ..spawn })));
    }

    /// A teleport's move at its end to `target`, its last `SetPositionTarget`'s (FACT
    /// `FUN_14075a930`, module docs): farther than [`NO_JUMP`] and paid by its f5, the player
    /// lands [`DASH_SHORT`] short of it and hits on its way once it is released
    /// (`Instance::hand_off`).
    fn dash(&mut self, scene: &mut Scene<'_>, path: &str, target: [f32; 3]) {
        let abilities = scene.abilities;
        let Some(UseKind::Dash(dash)) = abilities.get(path).map(|use_| &use_.kind) else {
            return;
        };
        let from = self.position.to_array();
        let way = [0, 1, 2].map(|k| target[k] - from[k]);
        let length = way.iter().map(|k| k * k).sum::<f32>().sqrt();
        let cost = dash.cost as f32;
        if length <= NO_JUMP || !self.spend(scene, cost, EnergyRule::AboveZero) {
            return;
        }
        let to = [0, 1, 2].map(|k| target[k] - way[k] / length * DASH_SHORT);
        let (owner, path) = (self.entity, path.to_owned());
        scene.handed.push(Handed::Dash {
            owner,
            path,
            from,
            to,
        });
    }

    /// A charge's jump at its end to `target`, its last `SetPositionTarget`'s (FACT
    /// `FUN_14075a930`, module docs): farther than [`NO_JUMP`] and paid by its f5, it flies to
    /// [`DASH_SHORT`] short of it from where the authority has the player.
    fn jump(&mut self, scene: &mut Scene<'_>, path: &str, target: [f32; 3]) {
        let Some(UseKind::Rush(rush)) = scene.abilities.get(path).map(|use_| &use_.kind) else {
            return;
        };
        let at = self.position.to_array();
        let way = [0, 1, 2].map(|k| target[k] - at[k]);
        let length = way.iter().map(|k| k * k).sum::<f32>().sqrt();
        let cost = rush.cost as f32;
        if length <= NO_JUMP || !self.spend(scene, cost, EnergyRule::AboveZero) {
            return;
        }
        let to = [0, 1, 2].map(|k| target[k] - way[k] / length * DASH_SHORT);
        let flight = Flight {
            to,
            start: (scene.now, at),
            at,
            last: squared(at, to) + RUSH_SLACK,
            hit: BTreeSet::new(),
        };
        if let Some(Running {
            kind: RunningKind::Rush { flight: flies, .. },
            ..
        }) = self.interaction_mut().running.as_mut()
        {
            *flies = Some(flight);
        }
    }

    /// A leap's jump at its end, `(item, path)`, at `target` (FACT `FUN_14075a930`, module docs):
    /// past [`NO_JUMP`] and paid it flies (FACT `FUN_14075c980`), else it slams where the player
    /// stands (INFERRED), its end heard after.
    fn leap(&mut self, scene: &mut Scene<'_>, (item, path): (u64, &str), target: Option<[f32; 3]>) {
        let Some(UseKind::Leap(leap)) = scene.abilities.get(path).map(|use_| &use_.kind) else {
            let running = self.interaction_mut().running.as_mut();
            let heard = running.and_then(|running| running.heard.take());
            self.heard_end(scene, heard);
            return;
        };
        let at = self.position.to_array();
        let way = target.map_or([0.0; 3], |target| [0, 1, 2].map(|k| target[k] - at[k]));
        let length = way.iter().map(|k| k * k).sum::<f32>().sqrt();
        let cost = leap.cost as f32;
        let owner = self.entity;
        if length <= NO_JUMP || !self.spend(scene, cost, EnergyRule::AboveZero) {
            let path = path.to_owned();
            scene.handed.push(Handed::Slam { owner, path });
            let running = self.interaction_mut().running.as_mut();
            let heard = running.and_then(|running| running.heard.take());
            self.heard_end(scene, heard);
            return;
        }
        let mut velocity =
            [0, 1, 2].map(|k| leap.carry * self.velocity[k] + leap.speed * way[k] / length);
        velocity[1] += leap.rise;
        let (speed, most) = (
            squared(velocity, [0.0; 3]).sqrt(),
            2.0 * leap.speed.hypot(leap.rise),
        );
        if speed > most {
            velocity = velocity.map(|k| k * most / speed);
        }
        scene.tell_others(&WorldEvent::DashLeapt {
            player: owner,
            item,
            velocity,
        });
        let lob = Lob {
            velocity,
            jumped: scene.now,
            stepped: scene.now,
        };
        if let Some(Running {
            kind: RunningKind::Leap { flight, .. },
            ..
        }) = self.interaction_mut().running.as_mut()
        {
            *flight = Some(lob);
        }
    }

    /// The running grapple's release, once (module docs): its end told and heard, its f9 started,
    /// then its hook.
    fn release(&mut self, scene: &mut Scene<'_>) {
        let Some(running) = self.interaction_mut().running.as_mut() else {
            return;
        };
        let RunningKind::Grapple(grapple) = &mut running.kind else {
            return;
        };
        if grapple.released.replace(scene.now).is_some() {
            return;
        }
        let (path, heard) = (running.path.clone(), running.heard.take());
        scene.tell_others(&WorldEvent::InteractionEnded {
            player: self.entity,
        });
        self.heard_end(scene, heard);
        if let Some(UseKind::Grapple(grapple)) = scene.abilities.get(&path).map(|use_| &use_.kind) {
            self.start_cooldown(scene, &path, grapple.cooldown, ("", ""), 1);
        }
        self.hook(scene);
    }

    /// The running grapple's hook, once it is released and holds its origin (module docs).
    fn hook(&mut self, scene: &mut Scene<'_>) {
        let owner = self.entity;
        let Some(running) = self.interaction_mut().running.as_mut() else {
            return;
        };
        let RunningKind::Grapple(grapple) = &mut running.kind else {
            return;
        };
        let (Some(_), Some((origin, direction, draw, arrived)), None) =
            (grapple.released, grapple.origin, grapple.fired)
        else {
            return;
        };
        grapple.fired = Some(scene.now);
        // A cave tool's own hook and range (`HookPick`).
        let path = running.path.as_str();
        let used = scene.abilities.get(path).map(|use_| &use_.kind);
        let hook = match used {
            Some(UseKind::Grapple(use_)) if scene.asked.tools.contains_key(path) => {
                let range = f64::from(use_.speed * use_.life);
                let range = scene.asked.tool_value(path, GRAPPLE_RANGE, range) as f32;
                let index = scene.asked.tool_value(path, GRAPPLE_HOOK, 0.0).max(0.0) as usize;
                let life = if use_.speed > 0.0 {
                    range / use_.speed
                } else {
                    use_.life
                };
                Some(HookPick { index, life })
            }
            _ => None,
        };
        scene.handed.push(Handed::Fire(Fire {
            owner,
            item: running.item,
            path: running.path.clone(),
            draw,
            origin,
            direction,
            arrived,
            shot: 0,
            hit: ShotHit::Full,
            hook,
        }));
    }

    /// The running grapple's miss when due (module docs): no origin within [`GRAPPLE_WAIT`] of its
    /// release (INFERRED the end), or no hold within f15 of
    /// its fire (FACT `FUN_1406e40d0`).
    fn grapple_due(&mut self, scene: &mut Scene<'_>) {
        let Some(running) = self.interaction().live() else {
            return;
        };
        let (RunningKind::Grapple(grapple), Some(UseKind::Grapple(use_))) = (
            &running.kind,
            scene.abilities.get(&running.path).map(|use_| &use_.kind),
        ) else {
            return;
        };
        let unheld = Duration::try_from_secs_f32(use_.unheld).unwrap_or_default();
        let missed = match (grapple.released, grapple.fired, grapple.held) {
            (Some(at), None, _) => scene.now >= at + GRAPPLE_WAIT,
            (_, Some(at), None) => use_.unheld >= 0.0 && scene.now > at + unheld,
            _ => false,
        };
        let path = running.path.clone();
        if let Some(running) = self.interaction_mut().running.as_mut().filter(|_| missed) {
            running.ended = true;
            self.cut_miss(scene.abilities, &path);
        }
        self.pull(scene);
    }

    /// A jump of the owner ([`Instance::jumped`]): its held grapple cut short (module docs); one
    /// not yet held aims or flies on (FACT `FUN_1406e3ad0`: the jump interrupts only attached).
    fn jump_cuts(&mut self, scene: &mut Scene<'_>) {
        if self.holds_grapple() {
            self.cancel_live(scene);
        }
    }

    /// Whether the live ability is a held grapple, which a jump cuts short.
    fn holds_grapple(&self) -> bool {
        let live = self.interaction().live().map(|running| &running.kind);
        matches!(
            live,
            Some(RunningKind::Grapple(Grappling { held: Some(_), .. }))
        )
    }

    /// The running grapple's pull at the tick once held (module docs): its player's copy moved
    /// f17 × dt at the point, with no word to anyone, until it lands.
    fn pull(&mut self, scene: &mut Scene<'_>) {
        let (feet, now) = (self.position.to_array(), scene.now);
        let Some(running) = self.interaction_mut().running.as_mut() else {
            return;
        };
        let (
            RunningKind::Grapple(Grappling {
                held: Some(hold), ..
            }),
            Some(UseKind::Grapple(use_)),
        ) = (
            &mut running.kind,
            scene.abilities.get(&running.path).map(|use_| &use_.kind),
        )
        else {
            return;
        };
        let dt = now.saturating_duration_since(hold.pulled).as_secs_f32();
        if running.ended || dt <= 0.0 {
            return;
        }
        let (left, step) = (squared(feet, hold.at).sqrt(), use_.pull_speed * dt);
        if left < step || (hold.last - left).abs() < PULL_STALL {
            running.ended = true;
            let (path, attach) = (running.path.clone(), hold.attach);
            self.unhook(scene, &path, attach, true);
            return;
        }
        (hold.last, hold.pulled) = (left, now);
        let to = [0, 1, 2].map(|k| feet[k] + (hold.at[k] - feet[k]) / left * step);
        self.position = Position::new(to[0], to[1], to[2]);
    }

    /// A held grapple's end at `path` (module docs): f2 paid by f33's rule, but by a dead player,
    /// its attach `attach` gone, and where it `landed` its item's 0x146 born at its player.
    fn unhook(&mut self, scene: &mut Scene<'_>, path: &str, attach: EntityId, landed: bool) {
        let Some(ability) = scene.abilities.get(path) else {
            return;
        };
        let UseKind::Grapple(grapple) = &ability.kind else {
            return;
        };
        let rule = if grapple.pays_always {
            EnergyRule::NotBelowZero
        } else {
            EnergyRule::AboveZero
        };
        let owner = self.entity;
        if landed && let Some(spawner) = &ability.spawner {
            let spawn = EntitySpawn {
                inherit: (!spawner.stats.is_empty()).then(|| spawner.stats.clone()),
                turn: spawner.turn,
                ..EntitySpawn::new(&spawner.prefab, self.position.to_array(), owner)
            };
            scene.handed.push(Handed::Blast(Box::new(spawn)));
        }
        let cost = scene
            .asked
            .tool_value(path, GRAPPLE_COST, grapple.cost as f64) as f32;
        if self.death.is_none() {
            self.spend(scene, cost, rule);
        }
        scene.handed.push(Handed::Unhook { attach });
    }

    /// A grapple's miss at `path`: its cooldown cut to f35 with f34 (FACT `FUN_1406e32e0`).
    fn cut_miss(&mut self, abilities: &AbilityUses, path: &str) {
        if let Some(UseKind::Grapple(Grapple {
            miss_cut: Some(cut),
            ..
        })) = abilities.get(path).map(|use_| &use_.kind)
        {
            self.cut_cooldown(path, *cut);
        }
    }

    /// `path`'s cooldown cut to `to` seconds left, its completion told at the tick's wrap.
    fn cut_cooldown(&mut self, path: &str, to: f64) {
        let left = self.cooldowns().remaining(path);
        self.cooldowns_mut().change(path, to - left, 1.0, false);
    }

    /// An item RPC of `counter` for the running ability (module docs); dropped when it runs none of
    /// that counter or of the RPC's kind.
    fn rpc_now(&mut self, scene: &mut Scene<'_>, counter: i64, rpc: ItemRpc) {
        if let ItemRpc::Retier { item, path } = rpc {
            self.retier(scene, counter, item, &path);
            return;
        }
        // Where the authority has the player, which a teleport's target is clamped about.
        let (player, at) = (self.entity, self.position.to_array());
        let Some(running) = self
            .interaction_mut()
            .running
            .as_mut()
            .filter(|running| running.counter == counter)
        else {
            trace!(session = %scene.owner, "an item RPC of no running ability; dropped");
            return;
        };
        match (rpc, &mut running.kind) {
            (ItemRpc::Aim(latest), RunningKind::Summon { aim }) if !running.ended => {
                *aim = Some(latest);
            }
            // Stored clamped, relayed to the others as it came (FACT `FUN_14075cb10`), the first
            // of a use alone (ours: its client sends one, and the others' outboxes stay bounded);
            // one not finite, or after the end, is dropped.
            (
                ItemRpc::PositionTarget(sent, position),
                RunningKind::Dash { target }
                | RunningKind::Rush { target, .. }
                | RunningKind::Leap { target, .. },
            ) if !running.ended && sent.iter().chain(&position).all(|axis| axis.is_finite()) => {
                if target.replace(clamped(at, sent)).is_some() {
                    return;
                }
                scene.tell_others(&WorldEvent::DashAimed {
                    player,
                    item: running.item,
                    target: sent,
                    position,
                });
            }
            (
                ItemRpc::Shot {
                    origin,
                    direction,
                    draw,
                    arrived,
                },
                RunningKind::ShotLoop {
                    cost,
                    shots,
                    hit,
                    cooldown,
                },
            ) => {
                let shot = *shots;
                *shots = shots.saturating_add(1);
                let cost = *cost as f32;
                let (path, hit, cooldown) = (running.path.clone(), *hit, *cooldown);
                let item = running.item;
                if self.spend(scene, cost, EnergyRule::AboveZero) {
                    // A launcher's f6 starts at each shot (module docs).
                    if let Some(duration) = cooldown {
                        self.start_cooldown(scene, &path, duration, ("", ""), LAUNCHER_CHARGES);
                    }
                    let owner = self.entity;
                    scene.handed.push(Handed::Fire(Fire {
                        owner,
                        item,
                        path: path.clone(),
                        draw,
                        origin,
                        direction,
                        arrived,
                        shot,
                        hit,
                        hook: None,
                    }));
                    scene.handed.push(Handed::Shot { owner, path, shot });
                } else {
                    debug!(session = %scene.owner, "a shot the owner's energy cannot pay; not fired");
                }
            }
            (
                ItemRpc::Fan {
                    path,
                    origin,
                    bullets,
                    spend,
                    arrived,
                },
                RunningKind::ShotLoop {
                    cost, shots, hit, ..
                },
            ) if path == running.path => {
                let shot = *shots;
                *shots = shots.saturating_add(1);
                let cost = *cost as f32;
                let (hit, item, owner) = (*hit, running.item, self.entity);
                if self.spend(scene, cost, EnergyRule::AboveZero) {
                    let fire = |(draw, direction)| Fire {
                        owner,
                        item,
                        path: path.clone(),
                        draw,
                        origin,
                        direction,
                        arrived,
                        shot,
                        hit,
                        hook: None,
                    };
                    let volley = bullets.into_iter().map(fire).collect();
                    scene.handed.push(Handed::Volley(volley));
                    scene.handed.push(Handed::Shot { owner, path, shot });
                } else {
                    debug!(session = %scene.owner, "a fan the owner's energy cannot pay; not fired");
                }
                // A multishot's row spends after its volley, whether a bullet flew or not (FACT
                // `FUN_14067e4f0`).
                if let Some(spend) = spend {
                    scene.handed.push(Handed::Spend { owner, spend });
                }
            }
            (
                ItemRpc::Shot {
                    origin,
                    direction,
                    draw,
                    arrived,
                },
                RunningKind::Throw {
                    thrown,
                    hit,
                    released,
                },
            ) if !*thrown => {
                *thrown = true;
                let (path, hit, item) = (running.path.clone(), *hit, running.item);
                // A 0x2F8's hold, to the earlier of its throw and its end.
                let until = released.map_or(arrived, |released| released.min(arrived));
                let held = until.saturating_duration_since(running.start).as_secs_f32();
                let abilities = scene.abilities;
                let mut shot = 0;
                if let Some(ability) = abilities.get(&path)
                    && let UseKind::Thrower(throw) = &ability.kind
                {
                    // It throws whatever the spend gave (FACT `FUN_1407a9b70` drops
                    // `FUN_1407a9a20`'s answer), its slow taken off; a 0x2F8 its tier's f4 cut
                    // to a whole number, through no modifier (FACT `FUN_14063c4e0`).
                    let cost = match throw.charge.as_ref().map(|charge| charge.tier_at(held)) {
                        Some(tier) => tier.map_or(0.0, |(key, tier)| {
                            shot = u32::try_from(key).unwrap_or(u32::MAX);
                            tier.energy.trunc()
                        }),
                        None => throw_cost(ability, throw),
                    };
                    self.spend(scene, cost, EnergyRule::AboveZero);
                    self.set_cast(scene, item, Vec::new());
                    let duration = throw.cooldown_with(&ability.modifiers);
                    let max = charges(throw.charges);
                    self.start_cooldown(scene, &path, duration, ("", ""), max);
                }
                let owner = self.entity;
                let form = scene.forms.has_throw(&path).then(|| path.clone());
                let fire = Fire {
                    owner,
                    item,
                    path,
                    draw,
                    origin,
                    direction,
                    arrived,
                    shot,
                    hit,
                    hook: None,
                };
                scene.handed.push(Handed::Fire(fire));
                // A conveyance form's throw: its client's use waits for a key of its look that no
                // form's look plays, so a cancel to its owner ends it, the next begun once its
                // cooldown is over, which is shown (crate::conveyance_forms; FACT `FUN_1407aa970`
                // sets the end at key 3, `FUN_1407647e0` at a stop).
                if let Some(path) = form {
                    scene.handed.push(Handed::Shot { owner, path, shot });
                    scene.cancel(owner, counter, CancelTo::Owner);
                    self.end_now(scene, counter, None);
                }
            }
            // Its one shot, at the tier its hold reached, then its end (module docs).
            (
                ItemRpc::Shot {
                    origin,
                    direction,
                    draw,
                    arrived,
                },
                RunningKind::Charge { fired },
            ) if !running.ended && !*fired => {
                *fired = true;
                let (path, item) = (running.path.clone(), running.item);
                let held = arrived.saturating_duration_since(running.start);
                let abilities = scene.abilities;
                let Some(UseKind::Charged(charged)) = abilities.get(&path).map(|use_| &use_.kind)
                else {
                    return;
                };
                let Some((key, tier)) = charged.tier_at(held.as_secs_f32()) else {
                    return;
                };
                // Its f3 cut to a whole number, and it fires whatever the spend gave (FACT
                // `FUN_140642460`).
                self.spend(scene, tier.energy.trunc(), EnergyRule::AboveZero);
                let strings = (
                    charged.cooldown_vfx.as_str(),
                    charged.cooldown_sound.as_str(),
                );
                self.start_cooldown(scene, &path, charged.cooldown, strings, 1);
                let fire = Fire {
                    owner: self.entity,
                    item,
                    path,
                    draw,
                    origin,
                    direction,
                    arrived,
                    shot: u32::try_from(key).unwrap_or(u32::MAX),
                    hit: ShotHit::Full,
                    hook: None,
                };
                scene.handed.push(Handed::Fire(fire));
                self.end_now(scene, counter, None);
            }
            // Its tier's shot, if it has one, then its end (module docs).
            (
                ItemRpc::Breath {
                    origin,
                    direction,
                    fires,
                    arrived,
                },
                RunningKind::Breath { fired },
            ) if !running.ended && !*fired => {
                *fired = true;
                if let Some((key, draw)) = fires {
                    let fire = Fire {
                        owner: player,
                        item: running.item,
                        path: running.path.clone(),
                        draw,
                        origin,
                        direction,
                        arrived,
                        shot: u32::try_from(key).unwrap_or(u32::MAX),
                        hit: ShotHit::Full,
                        hook: None,
                    };
                    scene.handed.push(Handed::Fire(fire));
                }
                self.end_now(scene, counter, None);
            }
            // Its first, also after its end: paid, its decoy and
            // move handed off, its f6 started (FACT `FUN_1407a4990`); a refused spend does nothing.
            (ItemRpc::Blink(sent), RunningKind::Blink { blinked }) if !*blinked => {
                *blinked = true;
                let path = running.path.clone();
                let Some(UseKind::Blink(blink)) = scene.abilities.get(&path).map(|use_| &use_.kind)
                else {
                    return;
                };
                let way = if blink.aim_3d {
                    sent
                } else {
                    [sent[0], 0.0, sent[2]]
                };
                let Some(direction) = crate::ability_entities::unit(way) else {
                    trace!(session = %scene.owner, "a blink of no direction; dropped");
                    return;
                };
                let cost = blink.cost as f32;
                if !self.spend(scene, cost, EnergyRule::AboveZero) {
                    debug!(session = %scene.owner, "a blink the owner's energy cannot pay; not run");
                    return;
                }
                let owner = self.entity;
                let strings = (blink.cooldown_vfx.as_str(), blink.cooldown_sound.as_str());
                self.start_cooldown(scene, &path, blink.cooldown, strings, 1);
                scene.handed.push(Handed::Blink {
                    owner,
                    path,
                    direction,
                });
            }
            // Its first origin, before its release or within GRAPPLE_WAIT of it (module docs).
            (
                ItemRpc::Shot {
                    origin,
                    direction,
                    draw,
                    arrived,
                },
                RunningKind::Grapple(grapple),
            ) if !running.ended
                && grapple.origin.is_none()
                && grapple
                    .released
                    .is_none_or(|at| arrived <= at + GRAPPLE_WAIT) =>
            {
                grapple.origin = Some((origin, direction, draw, arrived));
                self.hook(scene);
            }
            _ => trace!(session = %scene.owner, "an item RPC of another kind; dropped"),
        }
    }

    /// The interaction's part of the tick: the owner's death, a leap's due blast, the queue, then
    /// the cooldowns (module docs).
    fn tick_interaction(&mut self, scene: &mut Scene<'_>) -> bool {
        if self.death.is_some() {
            self.end_by_death(scene);
        }
        self.blast(scene, false);
        self.grapple_due(scene);
        if self
            .interaction()
            .swing_out
            .is_some_and(|(_, until)| scene.now >= until)
        {
            self.end_swing_out(scene, None);
        }
        if self.run_queue(scene) {
            return true;
        }
        self.tick_cooldowns(scene);
        false
    }

    /// The owner's death: its live ability cancelled, sending nothing (FACT `FUN_1407647e0`), a
    /// flying leap's end heard, and its queue cleared, each begin in it cancelled to the owner
    /// (ours; module docs).
    fn end_by_death(&mut self, scene: &mut Scene<'_>) {
        let interaction = self.interaction();
        let had = interaction.running.is_some() || !interaction.queue.is_empty();
        self.end_swing_out(scene, None);
        self.cancel_live(scene);
        let interaction = self.interaction_mut();
        let heard = interaction.running.take().and_then(|running| running.heard);
        interaction.keys.clear();
        self.heard_end(scene, heard);
        self.clear_queue(scene);
        if had {
            debug!(session = %scene.owner, "the owner died; its interaction ended");
        }
    }

    /// The queue, from its head (FACT `FUN_1408cdfe0`, module docs), a pending blast set off before
    /// each begin: whether it stopped after a self-cast's start whose effects go on its caster
    /// before the entries behind it, or a leap's, whose ground is asked again, or before a begin
    /// while a leap flies, which slams first.
    fn run_queue(&mut self, scene: &mut Scene<'_>) -> bool {
        let flies = |running: &Running| match &running.kind {
            RunningKind::Leap { flight, .. } => flight.is_some(),
            _ => false,
        };
        while let Some(head) = self.interaction().queue.front().cloned() {
            match head {
                Queued::Begin { .. } if self.interaction().running.as_ref().is_some_and(flies) => {
                    return true;
                }
                Queued::Begin {
                    item,
                    counter,
                    path,
                    hit,
                    picker,
                    deadline,
                } => {
                    // Its client blasted before it sent this begin (module docs).
                    self.blast(scene, true);
                    if let Some(old) = self.cancel_live(scene) {
                        debug!(session = %scene.owner, "a retried begin cancelled the live ability");
                        scene.cancel(self.entity, old, CancelTo::Viewers);
                    }
                    let begin = Begin {
                        item,
                        counter,
                        path,
                        hit,
                        picker,
                    };
                    if self.try_start(scene, &begin) {
                        self.interaction_mut().queue.pop_front();
                        let running = self.interaction().running.as_ref().map(|r| &r.kind);
                        let leaps = matches!(running, Some(RunningKind::BlastLeap { .. }));
                        if leaps || !scene.applies.is_empty() {
                            return true;
                        }
                        continue;
                    }
                    // It waits until its deadline has passed (FACT `FUN_1408cdfe0`).
                    if scene.now <= deadline {
                        break;
                    }
                    debug!(session = %scene.owner, "a queued begin dropped past its deadline");
                    let queue = &mut self.interaction_mut().queue;
                    queue.pop_front();
                    // The run of its counter's RPCs directly behind it goes with it (module docs).
                    while matches!(queue.front(), Some(Queued::Rpc { counter: c, .. }) if *c == counter)
                    {
                        queue.pop_front();
                    }
                    scene.refuse(self.entity, (counter, &begin.path), CancelTo::Owner);
                }
                Queued::End { counter, until } => {
                    self.interaction_mut().queue.pop_front();
                    if counter == self.interaction().current {
                        self.end_now(scene, counter, until);
                    } else {
                        trace!(session = %scene.owner, "a stale end at the head; dropped");
                    }
                }
                Queued::Rpc {
                    counter,
                    rpc,
                    deadline,
                } => {
                    let interaction = self.interaction();
                    let current = counter == interaction.current;
                    // The combat input on its item, as trvd has it (module docs).
                    let running = interaction
                        .running
                        .as_ref()
                        .is_some_and(|running| running.counter == counter);
                    if current && !running && scene.now <= deadline {
                        break;
                    }
                    self.interaction_mut().queue.pop_front();
                    if !current {
                        trace!(session = %scene.owner, "a stale item RPC at the head; dropped");
                    } else if running {
                        self.rpc_now(scene, counter, rpc);
                    } else {
                        trace!(session = %scene.owner, "an item RPC of no running ability dropped past its deadline");
                    }
                }
            }
        }
        false
    }

    /// The owner's cooldowns tick by the time since their last tick and its stat 18, each
    /// completion to the owner (FACT `FUN_14065ce70`, [`crate::cooldowns::Cooldowns::tick`]).
    fn tick_cooldowns(&mut self, scene: &mut Scene<'_>) {
        let since = self.interaction().ticked;
        let dt = since.map_or(Duration::ZERO, |at| scene.now.saturating_duration_since(at));
        self.interaction_mut().ticked = Some(since.map_or(scene.now, |at| at.max(scene.now)));
        let speed = self.stats.value(COOLDOWN_SPEED);
        let run_out = self.cooldowns().run_out();
        for completion in self.cooldowns_mut().tick(dt, speed) {
            scene.tell_owner(WorldEvent::CooldownCompleted {
                player: self.entity,
                completion,
            });
        }
        // A change is the client's to hear: a wrap it caused, with its charge.
        for path in run_out {
            let Some(entry) = self.cooldowns().get(&path) else {
                continue;
            };
            let (remaining, charges) = (entry.remaining, Some(entry.charges));
            scene.tell_owner(WorldEvent::CooldownChanged {
                player: self.entity,
                path,
                remaining,
                charges,
            });
        }
    }

    /// Drops the interaction (a class switch, a world change; module docs): the live ability's
    /// cast modifiers or slow, or a swing-out's, removed, the queue cleared, no cancel sent, and
    /// the items it began forgotten. What it changed of the stats.
    pub(crate) fn drop_interaction(&mut self) -> StatChange {
        let interaction = self.interaction_mut();
        interaction.queue.clear();
        interaction.items.clear();
        interaction.paid.clear();
        interaction.keys.clear();
        let out = interaction.swing_out.take().map(|(item, _)| item);
        let cast = match interaction.running.take() {
            Some(Running {
                item, ended: false, ..
            }) => Some(item),
            _ => out,
        };
        match cast {
            Some(item) => self.stats.set(Source::Cast(item), Vec::new()),
            None => StatChange {
                size: self.stats.modifiers().len(),
                ..StatChange::default()
            },
        }
    }
}

impl Instance {
    /// The paths of the 0x10E abilities among `begins` whose f2 effects do not all pass
    /// CanApply on `holder`, their caster, at `now` ([`can_apply`]; module docs). Asked before
    /// the player is borrowed, for what its check reads.
    fn cannot_apply<'p>(
        &self,
        holder: EntityId,
        begins: impl IntoIterator<Item = &'p str>,
        now: Instant,
    ) -> BTreeSet<String> {
        let abilities = &self.content().abilities;
        begins
            .into_iter()
            .filter_map(|path| abilities.get(path))
            .filter(|ability| match &ability.kind {
                UseKind::SelfCast(cast) => !cast
                    .effects
                    .iter()
                    .all(|effect| can_apply(self, holder, effect, now)),
                _ => false,
            })
            .map(|ability| ability.path.clone())
            .collect()
    }

    /// The paths of `holder`'s bar whose own requirements (0x1DE) are all read and not all met at
    /// `now` (module docs): a picker's hold the item it plays. Items off the class bar, bombs and
    /// piñatas among them, are left to their client, as before.
    fn unmet(&self, holder: EntityId, now: Instant) -> BTreeSet<String> {
        let abilities = &self.content().abilities;
        let bar = self.sim.player_of(holder).map(|(_, player)| &player.bar);
        let items = (bar.into_iter().flatten()).filter_map(|path| abilities.get(path));
        let items = items.filter(|item| {
            let own = &item.requirements.conditions;
            !own.is_empty() && own.iter().all(Condition::is_read)
        });
        let fails = |item: &&AbilityUse| !self.sim.meets_all(holder, &item.requirements, now);
        items.filter(fails).map(|item| item.path.clone()).collect()
    }

    /// What the check of `holder`, a player of the instance, reads of the instance for `begins`,
    /// the paths of the begins it may try, at `now` (module docs): asked before the player is
    /// borrowed.
    fn asked<'p>(
        &self,
        holder: EntityId,
        begins: impl IntoIterator<Item = &'p str>,
        now: Instant,
    ) -> Asked {
        let begins: Vec<&str> = begins.into_iter().collect();
        let bears = |path: &&str| Some((prefab_key(path), self.bears_pinata(path)?));
        // Only a begin reads them.
        let (holding, unmet) = if begins.is_empty() {
            (BTreeSet::new(), BTreeSet::new())
        } else {
            (self.held_items(holder), self.unmet(holder, now))
        };
        let empty = |path: &&str| self.sim.charges_shown(holder, path) == Some(0);
        Asked {
            cannot_apply: self.cannot_apply(holder, begins.iter().copied(), now),
            unmet,
            empty: begins
                .iter()
                .copied()
                .filter(empty)
                .map(prefab_key)
                .collect(),
            holding,
            held: self.sim.effects.holds_stun(holder) || self.sim.tiers_hold(holder),
            pinatas: begins.iter().filter_map(bears).collect(),
            ground: self.leap_ground(holder),
            breath: None,
            multishot: None,
            no_dodge: self.sim.holds_tag(holder, Animated::NO_DODGE),
            tools: crate::geode::tools::asked(self, holder),
        }
    }

    /// The tier with a shot by key that `holder`'s pool of the breath `path`'s fuel type meets
    /// now, the authority's own pick (FACT `FUN_140658870`), with its spend, f8; `None` for a
    /// tier with no shot or no breath.
    fn breath_tier(&self, holder: EntityId, path: &str) -> Option<(u64, (u32, f32))> {
        let kind = self.content().abilities.get(path).map(|use_| &use_.kind);
        let Some(UseKind::Breath(breath)) = kind else {
            return None;
        };
        let fuel = u32::try_from(breath.fuel_type).ok()?;
        let (key, tier) = breath.tier(self.sim.fuel.amount(holder, fuel))?;
        (!tier.shot.is_empty()).then_some((key, (fuel, breath.spend)))
    }

    /// The yaws of the row that `holder`'s pool of the multishot `path`'s fuel type meets now, with
    /// its spend ([`Multishot::row`], [`Multishot::spend`]); `None` for no row or no multishot.
    fn multishot_row(&self, holder: EntityId, path: &str) -> Option<Volley> {
        let kind = self.content().abilities.get(path).map(|use_| &use_.kind);
        let Some(UseKind::Multishot(shot)) = kind else {
            return None;
        };
        let row = shot.row(self.sim.fuel.amount(holder, shot.shooter.fuel_type))?;
        Some((row.yaws.clone(), shot.spend(row)))
    }

    /// Where the leap `holder` runs, not yet blasted, would spawn its explosion now (module docs):
    /// on the first solid top below its feet, at most [`LEAP_RAY`] down, or at them with f17.
    fn leap_ground(&self, holder: EntityId) -> Option<[f32; 3]> {
        let (_, player) = self.sim.player_of(holder)?;
        let running = player.interaction().running()?;
        let RunningKind::BlastLeap { blasted: false } = running.kind else {
            return None;
        };
        let kind = self.content().abilities.get(&running.path).map(|u| &u.kind);
        let Some(UseKind::BlastLeap(leap)) = kind else {
            return None;
        };
        let [x, y, z] = player.position.to_array();
        if leap.skips_ray {
            return Some([x, y, z]);
        }
        let (blocks, column) = (self.blocks(), (x.floor() as i32, z.floor() as i32));
        let cells = (y - LEAP_RAY).floor() as i32..=y.floor() as i32;
        let top = cells
            .rev()
            .find(|&cell| blocks.solid([column.0, cell, column.1]))?;
        Some([x, (top + 1) as f32, z])
    }

    /// Puts the effects of the self-casts `applies` of `session`'s player on their casters at `now`
    /// (module docs), each through the effect store's apply as an applier, or its item cast with
    /// f20 false, the spawns its 0x11A asked for made right after it (`Instance::run_spawns`): what
    /// they tell whom, in order. The player's record of the items is then cut to the effects it
    /// holds ([`Instance::keep_held_items`]).
    fn apply_casts(
        &mut self,
        session: SessionId,
        applies: Vec<SelfApply>,
        now: Instant,
    ) -> Vec<Outgoing> {
        if applies.is_empty() {
            return Vec::new();
        }
        let mut events = Vec::new();
        for cast in applies {
            for effect in &cast.effects {
                if cast.caster_casts {
                    // The id's eight bytes as they are.
                    let who = (cast.owner, cast.owner, Some(cast.item as i64));
                    events.extend(self.apply_effect(who, effect, Via::Applier, now));
                } else {
                    let item = EntityId(cast.item);
                    let applied = self.sim.apply_item_cast(cast.owner, item, effect, now);
                    events.extend(applied.events);
                    // What the item hands on is its player's (module docs).
                    let spawns = applied
                        .spawns
                        .into_iter()
                        .map(|request| SpawnRequest {
                            caster: if request.caster == item {
                                cast.owner
                            } else {
                                request.caster
                            },
                            ..request
                        })
                        .collect();
                    events.extend(self.run_spawns(spawns, now));
                }
            }
            trace!(holder = %cast.owner, "a self-cast's effects applied to its caster");
        }
        self.keep_held_items(session);
        events
    }

    /// The cast of `owner`'s self-cast at `path`, one with a finder, at `now` (module docs): on
    /// each entity its finder picks about `owner`, in the finder's order, each of its f2 effects in
    /// order, through the effect store's apply as an applier with the source
    /// [`FINDER_CAST_SOURCE`] (FACT `FUN_1407428b0`): what they tell whom, in order. Its f20 is
    /// true, the only finder cast the engine begins ([`engine_begins`]).
    fn cast(&mut self, owner: EntityId, path: &str, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let ability = content.abilities.get(path);
        let Some((UseKind::SelfCast(cast), Some(finder))) =
            ability.map(|ability| (&ability.kind, &ability.finder))
        else {
            return Vec::new();
        };
        let targets = crate::ability_entities::finder::find(&mut self.sim, owner, finder, now);
        let mut events = Vec::new();
        for &target in &targets {
            for effect in &cast.effects {
                let who = (target, owner, Some(FINDER_CAST_SOURCE));
                events.extend(self.apply_effect(who, effect, Via::Applier, now));
            }
        }
        trace!(%owner, "a finder's cast applied to its targets");
        events
    }

    /// Keeps, of the items `session`'s player's interaction records, those an effect the player
    /// holds comes from ([`crate::effects::from_item`]; module docs): the record is
    /// never larger than the effects held, whatever item ids the client sends.
    fn keep_held_items(&mut self, session: SessionId) {
        let Some(holder) = self.player_state(session).map(|player| player.entity) else {
            return;
        };
        let kept = self.held_items(holder);
        if let Some(player) = self.player_mut(session) {
            let interaction = player.interaction_mut();
            if kept.len() < interaction.items.len() {
                trace!(%session, "items whose effects are gone dropped from the record");
            }
            interaction.paid.retain(|item, _| kept.contains(item));
            interaction.items = kept;
        }
    }

    /// The items of the record of `holder`, a player of the instance, that an effect it holds comes
    /// from ([`crate::effects::from_item`]).
    fn held_items(&self, holder: EntityId) -> BTreeSet<u64> {
        let mut players = self.sim.players.values();
        let Some(player) = players.find(|player| player.entity == holder) else {
            return BTreeSet::new();
        };
        let store = self.effects();
        // The ids' eight bytes as they are, as a self-cast stores its item as the source.
        let holds = |item: u64| {
            (store.on(holder)).any(|effect| crate::effects::from_item(effect, item as i64))
        };
        player
            .interaction()
            .items()
            .filter(|&item| holds(item))
            .collect()
    }

    /// Hands off what one player's part recorded at `now`, in the order it recorded it (module
    /// docs): shots ([`Instance::fire`]), releases ([`Instance::summon`]), casts
    /// ([`Instance::cast`]), blasts, unhooks, breaths, begins, spends and jumps; what they tell, in
    /// order.
    fn hand_off(&mut self, handed: Vec<Handed>, now: Instant) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for handed in handed {
            match handed {
                Handed::Fire(fire) => events.extend(self.fire(fire, now)),
                Handed::Volley(fires) => events.extend(self.fire_volley(fires, now)),
                Handed::Shot { owner, path, shot } => {
                    let content = Arc::clone(self.content());
                    if let Some(key) = content.shot_keys.key(&path, shot) {
                        events.extend(self.text_key(owner, key, now));
                    }
                    // A form's throw's cooldown, started at the throw, is shown (`conveyance_forms`).
                    let cooldown = match content.abilities.get(&path).map(|use_| &use_.kind) {
                        Some(UseKind::Thrower(throw)) => throw.cooldown,
                        _ => 0.0,
                    };
                    let session = self.sim.player_of(owner).map(|(session, _)| session);
                    if let Some(session) = session.filter(|_| content.forms.has_throw(&path)) {
                        events.extend(self.show_form_cooldown(session, &path, Some(cooldown), now));
                    }
                }
                Handed::Release(release) => events.extend(self.summon(release, now)),
                Handed::Dash {
                    owner,
                    path,
                    from,
                    to,
                } => {
                    self.land(owner, to);
                    events.extend(self.dash(owner, &path, (from, to), now));
                }
                Handed::Slam { owner, path } => {
                    let (sim, blocks) = self.sim_and_blocks();
                    events.extend(sim.leap_slam(&blocks, owner, &path, now));
                }
                Handed::Blink {
                    owner,
                    path,
                    direction,
                } => {
                    let (born, to) = self.blink(owner, &path, direction, now);
                    events.extend(born);
                    if let Some(to) = to {
                        self.land(owner, to);
                    }
                }
                Handed::Cast { owner, path } => events.extend(self.cast(owner, &path, now)),
                Handed::Blast(spawn) => {
                    let (sim, blocks) = self.sim_and_blocks();
                    events.extend(sim.spawn_at(&blocks, *spawn, now, 0));
                }
                Handed::Animated { owner, path, state } => {
                    let content = Arc::clone(self.content());
                    let after = |at| Duration::try_from_secs_f32(at).unwrap_or_default();
                    let plan = content.move_keys.plan(&path, &state).into_iter();
                    let plan = plan.map(|(at, key)| (now + after(at), key));
                    let session = self.sim.player_of(owner).map(|(session, _)| session);
                    if let Some(player) = session.and_then(|session| self.player_mut(session)) {
                        let keys = &mut player.interaction_mut().keys;
                        keys.extend(plan);
                        keys.sort_by_key(|(due, _)| *due);
                    }
                }
                Handed::Unhook { attach } => {
                    self.sim.ents.remove_by(attach, now);
                }
                Handed::Spend { owner, spend } => {
                    events.extend(self.sim.spend_fuel(owner, spend, now));
                }
                Handed::Consume { owner, path } => {
                    let landed = self.sim.consume_alone(owner, &path, now);
                    events.extend(landed.events);
                    events.extend(self.run_spawns(landed.spawns, now));
                }
                Handed::Unconsumed { owner, path } => {
                    events.extend(self.sim.unconsumed(owner, &path, now));
                }
                Handed::Began {
                    owner,
                    item,
                    slot_type,
                } => {
                    self.sim.despawn_at_begin(owner, &item);
                    if let Some(slot_type) = slot_type.filter(|&t| t > 0) {
                        self.sim.hear(owner, Heard::Began(slot_type));
                        self.sim.give_back_swaps(owner, slot_type);
                    }
                }
                Handed::Ended { owner, slot_type } => {
                    events.extend(self.sim.hear_end(owner, slot_type));
                }
                // The id's eight bytes as they are.
                Handed::ToggleOff { owner, item } => {
                    events.extend(self.sim.end_toggle(owner, item as i64));
                }
                Handed::Energy {
                    owner,
                    energy,
                    most,
                } => self.sim.hear_energy(owner, energy, most),
            }
        }
        events
    }

    /// Records `owner` at `to` with no word to its client, whose own move took it there; not past
    /// the world's bounds, as a move (`Instance::move_player`).
    fn land(&mut self, owner: EntityId, to: [f32; 3]) {
        let landed = Position::new(to[0], to[1], to[2]);
        let config = self.config();
        if landed.is_near(&config.bounds, config.movement_margin) {
            let mut players = self.sim.players.values_mut();
            if let Some(player) = players.find(|player| player.entity == owner) {
                player.position = landed;
            }
        }
    }

    /// What `session`'s player placing a block or a seed puts on it at `now`, tuning.yaml's
    /// `player.place_effects` (`Sim::apply_system`), and their spawns'.
    pub(crate) fn placed_block(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let Some(holder) = self.player_state(session).map(|player| player.entity) else {
            return Vec::new();
        };
        let content = Arc::clone(self.content());
        let place = content.data.player_place_effects();
        let landed = self.sim.apply_system(holder, place, now);
        let mut events = landed.events;
        events.extend(self.run_spawns(landed.spawns, now));
        events
    }

    /// `input` of `session`'s player at `now` (module docs): the player's part, then what it handed
    /// off ([`Instance::hand_off`]), a self-cast's effects, the Cursed Skulls struck
    /// ([`Instance::skulls_struck`]), and a jump's or a ride's triggers; nothing for a player not
    /// here.
    pub(crate) fn ability_input(
        &mut self,
        session: SessionId,
        input: AbilityInput,
        now: Instant,
    ) -> Vec<Outgoing> {
        // A cave's throws (`crate::geode::throws`) and module tools (`crate::geode::tools`) answer
        // on the cave's clock.
        let Some(input) = crate::geode::throws::arrive(self, session, input, now) else {
            return Vec::new();
        };
        let (input, mut events) = crate::geode::tools::arrive(self, session, input, now);
        let Some(input) = input else {
            return events;
        };
        let begun = crate::geode::tools::begun(self, &input);
        events.extend(self.ability_input_now(session, input, now));
        if begun {
            crate::geode::tools::used(self, session, now);
        }
        events
    }

    /// [`Instance::ability_input`] as it arrives.
    fn ability_input_now(
        &mut self,
        session: SessionId,
        input: AbilityInput,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(holder) = self.player_state(session).map(|player| player.entity) else {
            return Vec::new();
        };
        if let AbilityInput::Jumped = input {
            let content = Arc::clone(self.content());
            let jump = content.data.player_jump_effects();
            let mut events = self.sim.alight(session, |_, _| true);
            let mut landed = self.sim.apply_system(holder, jump, now);
            let heard = self.sim.hear_jump(holder, now);
            landed.events.extend(heard.events);
            landed.spawns.extend(heard.spawns);
            events.extend(landed.events);
            events.extend(self.run_spawns(landed.spawns, now));
            events.extend(self.jumped(session, now));
            return events;
        }
        if let AbilityInput::Mode(mode) = input {
            let hotbar = QuickSlotMode::from_number(mode);
            let player = self.player_mut(session);
            if let (Some(player), Some(hotbar)) = (player, hotbar) {
                player.inventory.quick_slots_mut().set_mode(hotbar);
            }
            return self.sim.set_mode(session, mode, now);
        }
        if let AbilityInput::Fish(fish) = input {
            return self.fish_input(session, fish, now);
        }
        if let AbilityInput::Rode(ride) = input {
            let landed = self.sim.hear_ride(session, ride, now);
            let mut events = landed.events;
            events.extend(self.run_spawns(landed.spawns, now));
            return events;
        }
        let mut events = self.channel_due(session, now);
        events.extend(self.keys_due(session, now));
        let arriving = match &input {
            AbilityInput::Begin { path, .. } | AbilityInput::Picked { path, .. } => {
                Some(path.as_str())
            }
            _ => None,
        };
        if arriving.is_some() || matches!(input, AbilityInput::Other { .. }) {
            events.extend(self.fly(session, Fly::Begin, now));
        }
        let mut asked = self.asked(holder, arriving, now);
        if let AbilityInput::Breath { path, .. } = &input {
            asked.breath = self.breath_tier(holder, path);
        }
        if let AbilityInput::FanShot { path, .. } = &input {
            asked.multishot = self.multishot_row(holder, path);
        }
        let content = Arc::clone(self.content());
        let sessions: Vec<SessionId> = self.sessions().collect();
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let mut scene = Scene::new(session, &sessions, &content, &asked, now);
        player.ability_input(&mut scene, input);
        let Scene {
            events: made,
            handed,
            applies,
            ..
        } = scene;
        events.extend(made);
        events.extend(self.hand_off(handed, now));
        events.extend(self.apply_casts(session, applies, now));
        events.extend(self.skulls_struck(now));
        events
    }

    /// The interactions' part of the tick at `now`, player by player in session order: each
    /// one's death, queue and cooldowns, then what its queue handed off ([`Instance::hand_off`])
    /// and its self-casts' effects (module docs).
    pub(crate) fn tick_abilities(&mut self, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let sessions: Vec<SessionId> = self.sessions().collect();
        let mut events = Vec::new();
        for &session in &sessions {
            events.extend(self.channel_due(session, now));
            events.extend(self.keys_due(session, now));
            events.extend(self.fly(session, Fly::Tick, now));
            while let Some(player) = self.player_state(session) {
                let begins = player.interaction().queued_begins();
                let asked = self.asked(player.entity, begins, now);
                let Some(player) = self.player_mut(session) else {
                    break;
                };
                let mut scene = Scene::new(session, &sessions, &content, &asked, now);
                let stopped = player.tick_interaction(&mut scene);
                let Scene {
                    events: made,
                    handed,
                    applies,
                    ..
                } = scene;
                events.extend(made);
                events.extend(self.hand_off(handed, now));
                events.extend(self.apply_casts(session, applies, now));
                if !stopped {
                    break;
                }
                // A leap still flying slams before the queued begin, as before an arriving one.
                events.extend(self.fly(session, Fly::Begin, now));
            }
        }
        events
    }

    /// The keys of `session`'s player's animated uses due by `now`, in order, each through
    /// [`Instance::text_key`], its player alive (module docs): what they tell. A dead player's go.
    fn keys_due(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let (holder, dead) = (player.entity, player.death.is_some());
        let keys = &mut player.interaction_mut().keys;
        let due = keys.partition_point(|(at, _)| dead || *at <= now);
        let due: Vec<(Instant, String)> = keys.drain(..due).collect();
        if dead {
            return Vec::new();
        }
        (due.iter())
            .flat_map(|(_, key)| self.text_key(holder, key, now))
            .collect()
    }

    /// The ticks of `session`'s live channel due by `now`, its player alive (module docs): each its
    /// shape posed that far into its state's path on the player's rig, its polymorph's while it
    /// wears one, else its class's ([`Sim::shape_hits`]), what they tell. None with no path there
    /// or no start in it.
    fn channel_due(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let player = self.player_state(session).filter(|p| p.death.is_none());
        let Some((player, running)) = player.and_then(|p| Some((p, p.interaction().live()?)))
        else {
            return Vec::new();
        };
        let (RunningKind::Channel { ticked }, Some(ability)) =
            (&running.kind, content.abilities.get(&running.path))
        else {
            return Vec::new();
        };
        let class = content.classes.get(player.class);
        let form = self
            .sim
            .form(player.entity)
            .map(|form| form.animations.as_str());
        let set = form.or_else(|| class.and_then(|class| content.channels.class_set(&class.key)));
        let path = set.and_then(|set| content.channels.get(&ability.path, set));
        let hit = ability.hits.iter().find(|(on, ..)| *on == CHANNEL_USE);
        let (UseKind::Channel(channel), Some(path), Some((.., hit))) = (&ability.kind, path, hit)
        else {
            return Vec::new();
        };
        let Some(start) = channel.start(path).filter(|_| channel.period > 0.0) else {
            return Vec::new();
        };
        let held = now.saturating_duration_since(running.start).as_secs_f32();
        let due = |n: u32| start + channel.period * n as f32;
        let moments: Vec<f32> = (*ticked..).map(due).take_while(|&at| at <= held).collect();
        let entity = player.entity;
        let ran = u32::try_from(moments.len()).unwrap_or(u32::MAX);
        let running = self
            .player_mut(session)
            .and_then(|p| p.interaction_mut().running.as_mut());
        if let Some(RunningKind::Channel { ticked }) = running.map(|running| &mut running.kind) {
            *ticked = ticked.saturating_add(ran);
        }
        let (sim, blocks) = self.sim_and_blocks();
        let hits = moments
            .into_iter()
            .flat_map(|at| sim.shape_hits(&blocks, entity, (channel, path, hit), at, now));
        hits.collect()
    }

    /// The flight of `session`'s living player's charge at `now`, if any (module docs), by
    /// `by`: what it tells.
    pub(crate) fn fly(&mut self, session: SessionId, by: Fly, now: Instant) -> Vec<Outgoing> {
        if let Some(events) = self.leap_flight(session, by, now) {
            return events;
        }
        let content = Arc::clone(self.content());
        let Some(player) = self.player_mut(session).filter(|p| p.death.is_none()) else {
            return Vec::new();
        };
        let (owner, at) = (player.entity, player.position.to_array());
        let Some(Running {
            path,
            counter,
            kind: RunningKind::Rush { flight, .. },
            ..
        }) = player.interaction_mut().running.as_mut()
        else {
            return Vec::new();
        };
        let (path, counter) = (path.clone(), *counter);
        let Some(mut flight) = flight.take() else {
            return Vec::new();
        };
        let Some(UseKind::Rush(rush)) = content.abilities.get(&path).map(|use_| &use_.kind) else {
            return Vec::new();
        };
        let (start, from) = flight.start;
        let d2 = squared(at, flight.to);
        let capped = now > start + RUSH_LONGEST;
        let stops = match by {
            Fly::Moved => d2 < rush.radius * 0.5 || d2 >= flight.last || capped,
            Fly::Tick => capped,
            Fly::Begin => true,
        };
        let (sim, blocks) = self.sim_and_blocks();
        if stops {
            trace!(%session, "a charge stopped");
            let heading = [0, 1, 2].map(|k| flight.to[k] - from[k]);
            return sim.rush_end(&blocks, owner, rush, heading, now);
        }
        let mut events = Vec::new();
        if by == Fly::Moved {
            let way = (flight.at, at);
            events = sim.rush_path(&blocks, owner, rush, way, &mut flight.hit, now);
            (flight.at, flight.last) = (at, d2);
        }
        let running = self
            .player_mut(session)
            .and_then(|p| p.interaction_mut().running.as_mut());
        if let Some(Running {
            counter: same,
            kind: RunningKind::Rush { flight: flies, .. },
            ..
        }) = running
            && *same == counter
        {
            *flies = Some(flight);
        }
        events
    }

    /// The flight of `session`'s living player's leap at `now` by `by`, `None` for none (module
    /// docs): at a tick its copy steps along its velocity, which the players' gravity pulls down, a
    /// block stopping it on each axis; once it falls onto one, past [`RUSH_LONGEST`] from its jump,
    /// or before a later begin, it slams where it stands, its end heard after, and the flight goes.
    /// A new position steps nothing: its report placed the copy.
    fn leap_flight(&mut self, session: SessionId, by: Fly, now: Instant) -> Option<Vec<Outgoing>> {
        let player = self.player_mut(session).filter(|p| p.death.is_none())?;
        let (owner, mut feet) = (player.entity, player.position.to_array());
        let running = player.interaction_mut().running.as_mut()?;
        let RunningKind::Leap { flight, .. } = &mut running.kind else {
            return None;
        };
        let (mut lob, path) = (flight.take()?, running.path.clone());
        let mut lands = by == Fly::Begin || now > lob.jumped + RUSH_LONGEST;
        if by == Fly::Tick && !lands {
            let dt = now.saturating_duration_since(lob.stepped).as_secs_f32();
            lob.velocity[1] = (lob.velocity[1] + PLAYER_GRAVITY * dt).max(FALL_LIMIT);
            let (sim, blocks) = self.sim_and_blocks();
            let bounds = PLAYER_BOUNDS.map(|side| side * sim.size_factor(owner));
            for axis in [0, 2, 1] {
                let step = lob.velocity[axis] * dt;
                let (moved, stopped) = sweep(body_box(feet, bounds), axis, step, &blocks);
                feet[axis] += moved;
                if stopped {
                    lands |= axis == 1 && step < 0.0;
                    lob.velocity[axis] = 0.0;
                }
            }
            lob.stepped = now;
            self.land(owner, feet);
        }
        if lands {
            trace!(%session, "a leap slammed");
            let running = self.player_mut(session)?.interaction_mut().running.as_mut();
            let heard = running.and_then(|running| running.heard.take());
            let (sim, blocks) = self.sim_and_blocks();
            let mut events = sim.leap_slam(&blocks, owner, &path, now);
            if let Some(slot_type) = heard {
                events.extend(self.sim.hear_end(owner, slot_type));
            }
            return Some(events);
        }
        let running = self.player_mut(session)?.interaction_mut().running.as_mut();
        if let Some(Running {
            kind: RunningKind::Leap { flight, .. },
            ..
        }) = running
        {
            *flight = Some(lob);
        }
        Some(Vec::new())
    }

    /// Drops the interaction of `session`'s player ([`Player::drop_interaction`]): the change of
    /// its stats to every player present, when there was one, then what its live ability's or
    /// flying leap's end tells ([`Handed::Ended`]).
    pub(crate) fn drop_interaction(&mut self, session: SessionId) -> Vec<Outgoing> {
        let sessions: Vec<SessionId> = self.sessions().collect();
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let entity = player.entity;
        let heard = (player.interaction().running.as_ref()).and_then(|running| running.heard);
        let change = player.drop_interaction();
        let mut events = Vec::new();
        if !change.is_empty() {
            let event = WorldEvent::StatsChanged {
                player: entity,
                change,
            };
            events.extend(
                sessions
                    .into_iter()
                    .map(|to| Outgoing::new(to, event.clone())),
            );
        }
        if let Some(slot_type) = heard {
            events.extend(self.sim.hear_end(entity, slot_type));
        }
        events
    }

    /// A jump of `session`'s player, which cuts its held grapple short (module docs), what it
    /// records handed off after it.
    fn jumped(&mut self, session: SessionId, now: Instant) -> Vec<Outgoing> {
        let player = self.player_state(session);
        if !player.is_some_and(Player::holds_grapple) {
            return Vec::new();
        }
        let content = Arc::clone(self.content());
        let sessions: Vec<SessionId> = self.sessions().collect();
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let asked = Asked::default();
        let mut scene = Scene::new(session, &sessions, &content, &asked, now);
        player.jump_cuts(&mut scene);
        let Scene {
            mut events, handed, ..
        } = scene;
        events.extend(self.hand_off(handed, now));
        events
    }

    /// [`Registry::cancel_gone`] for `session`'s player, a player of the instance, what it records
    /// handed off after it ([`Instance::hand_off`]: a cancelled use's end heard).
    pub(crate) fn cancel_gone(
        &mut self,
        session: SessionId,
        kept: &[u64],
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let sessions: Vec<SessionId> = self.sessions().collect();
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let asked = Asked::default();
        let mut scene = Scene::new(session, &sessions, &content, &asked, now);
        player.cancel_gone(&mut scene, kept);
        let Scene {
            mut events, handed, ..
        } = scene;
        events.extend(self.hand_off(handed, now));
        events
    }

    /// A class switch of `session`'s player (module docs): its interaction dropped
    /// ([`Instance::drop_interaction`]), then the effects that come from an item of a self-cast the
    /// engine began on it since its class was set ended, with their removals
    /// (`Instance::end_item_effects`), and those whose 0x210 names another class
    /// (`Sim::end_other_class`), all as a bulk end (crate::effects).
    pub(crate) fn leave_class(&mut self, session: SessionId) -> Vec<Outgoing> {
        let Some(player) = self.player_state(session) else {
            return Vec::new();
        };
        let holder = player.entity;
        // The ids' eight bytes as they are, as a self-cast stores its item as the source.
        let items: Vec<i64> = player
            .interaction()
            .items()
            .map(|item| item as i64)
            .collect();
        let was = self.sim.effects.set_bulk(true);
        let mut events = self.drop_interaction(session);
        events.extend(self.end_item_effects(holder, &items));
        events.extend(self.sim.end_other_class(holder));
        self.sim.effects.set_bulk(was);
        self.sim.effects.forget_caught(holder);
        events
    }

    /// What the text key `key` of `holder`'s animation applies to it, by the keys it wears
    /// ([`crate::effects`]), each as a hit at `now`, cast by it (ours: the exe's fire is server-only
    /// code): what they tell, then their spawns'.
    pub(crate) fn text_key(&mut self, holder: EntityId, key: &str, now: Instant) -> Vec<Outgoing> {
        let mut events = Vec::new();
        for worn in self.sim.worn_keys(holder) {
            if worn.key.eq_ignore_ascii_case(key) {
                let who = (holder, holder, None);
                events.extend(self.apply_effect(who, &worn.effect, Via::Hit, now));
            }
        }
        events
    }

    /// [`Registry::wear`] for `session`'s player, a player of the instance, the ends of what was
    /// taken off a bulk end when `switch` ([`Registry::switch_wear`]), the slot cooldowns of what
    /// it puts on started only when `cools` (`Instance::put_on_worn`).
    pub(crate) fn wear(
        &mut self,
        session: SessionId,
        mut worn: Vec<(u64, String)>,
        bar: Vec<String>,
        (now, switch, cools): (Instant, bool, bool),
    ) -> Vec<Outgoing> {
        // A 0x9A's asks for its familiar; only a 0x12A's item and the class's own are kept.
        let content = self.content();
        let familiar = familiar_of(&content.abilities, &worn);
        worn.retain(|(item, path)| {
            let ability = content.abilities.get(path);
            ability.is_some_and(|ability| ability.worn_effects().is_some())
                || (*item == CLASS_WORN && content.abilities.class_worn(path).next().is_some())
                || (*item == PROGRESSION_WORN
                    && crate::progression::worn_grant(&content.progression, path).is_some())
                || (*item == FIXTURE_WORN && content.prefabs.get(path).is_some())
        });
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        player.bar = bar;
        player.familiar.wanted = familiar;
        let mut was = std::mem::take(&mut player.worn);
        let mut new = Vec::new();
        for (item, path) in worn {
            let same = |on: &Worn| on.item == item && on.path == path;
            // A repeat of the list is worn once.
            if player.worn.iter().any(same) {
                continue;
            }
            match was.iter().position(same) {
                Some(at) => player.worn.push(was.remove(at)),
                None => {
                    new.push((item, path.clone()));
                    player.worn.push(Worn {
                        item,
                        path,
                        effects: Vec::new(),
                    });
                }
            }
        }
        // What is left was taken off, and the effects each put on end (FACT `FUN_1406cf860`).
        let left = was.into_iter().flat_map(|off| off.effects).collect();
        let mut events = if switch {
            self.sim.end_bulk(left, true)
        } else {
            self.sim.end_effects(left, true)
        };
        let is_new = |on: &Worn| {
            new.iter()
                .any(|(item, path)| *item == on.item && *path == on.path)
        };
        events.extend(self.put_on_worn(session, is_new, cools, now));
        events
    }

    /// Puts on `session`'s player, at `now`, the effects of the worn items `put` picks (FACT
    /// `FUN_1406cfa10`; `Sim::apply_worn`), and for [`CLASS_WORN`] its f30's ready ones with the
    /// source 0 (`Sim::apply_class_worn`), as for [`PROGRESSION_WORN`] its upgrade's ready ones
    /// and for [`FIXTURE_WORN`] its effect when ready.
    /// Without `cools` a slot cooldown 0x322 among them starts nothing: a respawn's (OBSERVED c1, 1 of 1: no flask `CooldownComplete` after it, while
    /// that session's class switch gave the flask's 5 s; INFERRED for the install's two other
    /// 0x322, the Crimefighter's and the Solarion's, which no worn list names).
    pub(crate) fn put_on_worn(
        &mut self,
        session: SessionId,
        put: impl Fn(&Worn) -> bool,
        cools: bool,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        // Out of the player while their effects go on.
        let (holder, mut worn) = (player.entity, std::mem::take(&mut player.worn));
        let content = Arc::clone(self.content());
        // How an effect goes on: as its item's, cast as its 0x12A's f1 says, or as the class's.
        enum By {
            Item { casts: bool },
            Class,
        }
        let mut events = Vec::new();
        // An item wears its whole list, but a flask, an emblem, an ally or a piece of equipment
        // whose list holds an effect the engine does not run yet wears each effect whose own
        // chain is ready, as a class's own; the content's load names those left off.
        let ready = |path: &str| Readiness::of_chain(path, &content.prefabs).chain_ready();
        self.sim.quiet_slots = !cools;
        for on in worn.iter_mut().filter(|on| put(on)) {
            events.extend(self.sim.end_effects(std::mem::take(&mut on.effects), true));
            let abilities = &content.abilities;
            let flask =
                abilities.drinkable(&on.path) || crate::flask::in_flask(abilities, &on.path);
            let ally = abilities.ally(&on.path);
            let each =
                (flask || ally || abilities.gear(&on.path)) && !abilities.engine_ready(&on.path);
            let runs = |effect: &str| {
                if ally {
                    abilities.ally_runs(&on.path, effect)
                } else {
                    ready(effect)
                }
            };
            let effects: Vec<(&str, By)> = match content
                .abilities
                .get(&on.path)
                .and_then(AbilityUse::worn_effects)
            {
                Some(uses) => (uses.effects.iter())
                    .filter(|effect| !each || runs(effect))
                    .map(|effect| (effect.as_str(), By::Item { casts: uses.casts }))
                    .collect(),
                _ if on.item == CLASS_WORN => (content.abilities.class_worn(&on.path))
                    .filter(|path| ready(path))
                    .map(|effect| (effect, By::Class))
                    .collect(),
                _ if on.item == PROGRESSION_WORN => {
                    let effects = crate::progression::worn_effects(&content.progression, &on.path);
                    (effects.iter().map(String::as_str))
                        .filter(|path| ready(path))
                        .map(|effect| (effect, By::Class))
                        .collect()
                }
                _ if on.item == FIXTURE_WORN && ready(&on.path) => vec![(&*on.path, By::Class)],
                _ => continue,
            };
            for (effect, by) in effects {
                let applied = match by {
                    By::Item { casts } => self.sim.apply_worn(holder, on.item, casts, effect, now),
                    By::Class => self.sim.apply_class_worn(holder, effect, now),
                };
                let added = applied.steps.iter().filter_map(|step| match step.outcome {
                    Outcome::Added(id) => Some(id),
                    _ => None,
                });
                on.effects.extend(added);
                events.extend(applied.events);
                events.extend(self.run_spawns(applied.spawns, now));
            }
        }
        self.sim.quiet_slots = false;
        if let Some(player) = self.player_mut(session) {
            player.worn = worn;
        }
        events
    }
}

/// Which of a player's held lists of effects ([`Instance::hold_effects`]).
type HeldList = fn(&mut Player) -> &mut (Vec<String>, Vec<EntityId>);

impl Instance {
    /// [`Registry::ride_abilities`] for `session`'s player, a player of the instance.
    pub(crate) fn ride_abilities(
        &mut self,
        session: SessionId,
        abilities: Vec<String>,
        now: Instant,
    ) -> Vec<Outgoing> {
        self.hold_effects(session, |player| &mut player.riding, abilities, now)
    }

    /// [`Registry::form_effects`] for `session`'s player, a player of the instance.
    pub(crate) fn form_effects(
        &mut self,
        session: SessionId,
        effects: Vec<String>,
        now: Instant,
    ) -> Vec<Outgoing> {
        self.hold_effects(session, |player| &mut player.form, effects, now)
    }

    /// Shows `session`'s player's cooldown of its form's throw `path` as the row's display-only
    /// effect, ending `seconds` from `now` (`crate::conveyance_forms`), the one shown before ended;
    /// `None` ends that alone. Its prefab lasts the longer cooldown, so a shorter one starts it as
    /// much before now: its end, the client's from the start it is told, is the cooldown's.
    pub(crate) fn show_form_cooldown(
        &mut self,
        session: SessionId,
        path: &str,
        seconds: Option<f64>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let (holder, shown) = (player.entity, player.form_timer.take());
        let mut events = self.sim.end_effects(shown.into_iter().collect(), true);
        let effect = content.forms.cooldown_effect_of(path);
        let (Some(effect), Some(seconds)) = (effect, seconds.filter(|seconds| *seconds > 0.0))
        else {
            return events;
        };
        let base = content
            .prefabs
            .get(effect)
            .and_then(|p| Some(&p.effect.as_ref()?.base));
        let lasts = base.map_or(seconds, |base| {
            f64::from(base.duration) * f64::from(base.factor) * f64::from(base.player_factor)
        });
        let early = Duration::try_from_secs_f64(lasts - seconds).unwrap_or_default();
        let applied =
            (self.sim).apply_class_worn(holder, effect, now.checked_sub(early).unwrap_or(now));
        let id = applied.steps.iter().find_map(|step| match step.outcome {
            Outcome::Added(id) if step.depth == 0 => Some(id),
            _ => None,
        });
        events.extend(applied.events);
        events.extend(self.run_spawns(applied.spawns, now));
        if let Some(player) = self.player_mut(session) {
            player.form_timer = id;
        }
        events
    }

    /// `session`'s player holds `abilities` in its `list` from now on: what the ones before put
    /// on ends, and these go on, cast by it, as a class's own worn ability; the same list changes
    /// nothing.
    fn hold_effects(
        &mut self,
        session: SessionId,
        list: HeldList,
        abilities: Vec<String>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        if list(player).0 == abilities {
            return Vec::new();
        }
        let holder = player.entity;
        let (_, held) = std::mem::replace(list(player), (abilities.clone(), Vec::new()));
        let mut events = self.sim.end_effects(held, true);
        let mut put = Vec::new();
        for path in &abilities {
            // Cast by the rider, as a class's own worn ability (OBSERVED: the harvester's 0x0C
            // {the rider, 1, the rider}).
            let applied = self.sim.apply_class_worn(holder, path, now);
            put.extend(applied.steps.iter().filter_map(|step| match step.outcome {
                Outcome::Added(id) if step.depth == 0 => Some(id),
                _ => None,
            }));
            events.extend(applied.events);
            events.extend(self.run_spawns(applied.spawns, now));
        }
        if let Some(player) = self.player_mut(session) {
            list(player).1 = put;
        }
        events
    }
}

/// An item a player wears ([`Registry::wear`]): its id, the path of its 0x12A ability, and the
/// effects it put on, which its take-off ends (FACT `FUN_1406cf620`, `FUN_1406cf860`); or its
/// class's own, [`CLASS_WORN`] and the class file stem.
#[derive(Clone, Debug)]
pub(crate) struct Worn {
    pub(crate) item: u64,
    pub(crate) path: String,
    pub(crate) effects: Vec<EntityId>,
}

impl Registry {
    /// An ability input of `session`'s player at `now`, in the order the client sent it (module
    /// docs): what it makes for whom, then its kills and its dead mobs' loot, its level ups'
    /// restat and its broken chests' loot;
    /// queued inputs retry at every [`Registry::tick`].
    pub fn ability_input(
        &mut self,
        session: SessionId,
        input: AbilityInput,
        now: Instant,
    ) -> Vec<Outgoing> {
        let mut events = match self.located_mut(session) {
            Ok(instance) => instance.ability_input(session, input, now),
            Err(_) => {
                debug!(%session, "an ability input of a player in no world; dropped");
                return Vec::new();
            }
        };
        let world = self.world_of(session);
        if let Some(world) = world {
            events.extend(self.settle_deaths(world, now));
        }
        let restat = self.restat_level_ups(&events);
        events.extend(restat);
        if let Some(world) = world {
            events.extend(self.drop_broken_chests(world, now));
            events.extend(self.drop_broken_pinatas(world, now));
            events.extend(self.land_catches(world, now));
        }
        events
    }

    /// Whether a throw of `session`'s player's interaction `counter` would throw
    /// ([`Interaction::awaits_throw`]): trvd takes a thrown item only then, not for a begin
    /// the engine refused (a creature the world does not bear, a cooldown) or no longer runs.
    /// False for a player in no world.
    #[must_use]
    pub fn awaits_throw(&self, session: SessionId, counter: i64) -> bool {
        let player = self.player(session);
        player.is_some_and(|player| player.interaction().awaits_throw(counter))
    }

    /// Whether `item` is the conveyance form's throw `session`'s player last began, which takes
    /// nothing from a stack and draws nothing ([`crate::conveyance_forms`]).
    #[must_use]
    pub fn throws_unpredicted(&self, session: SessionId, item: u64) -> bool {
        let player = self.player(session);
        player.is_some_and(|player| player.interaction().unpredicted == Some(item))
    }

    /// Whether `session`'s player's interaction `counter` runs as a 0x6C's swings, ended or not
    /// ([`Interaction::swings`]): trvd strikes an engine-run melee only then, not for a begin the
    /// engine refused or cancelled before the game connection heard. False for
    /// a player in no world.
    #[must_use]
    pub fn swings(&self, session: SessionId, counter: i64) -> bool {
        let player = self.player(session);
        player.is_some_and(|player| player.interaction().swings(counter))
    }

    /// The counter of `session`'s player's live ability, if one runs and is no charged shooter's,
    /// whose client's own end sends its shot: trvd cancels it when a held polymorph ends
    /// ([`libretrv_content::tables::Polymorph`]). `None` for a player in no world.
    #[must_use]
    pub fn cut_counter(&self, session: SessionId) -> Option<i64> {
        let player = self.player(session)?;
        let live = player.interaction().live();
        let uncharged = live.filter(|running| !matches!(running.kind, RunningKind::Charge { .. }));
        uncharged.map(|running| running.counter)
    }

    /// Drops the interaction of `session`'s player (a class switch, a world change; module docs):
    /// the change of its stats to every player of its world, when there was one.
    pub(crate) fn drop_interaction(&mut self, session: SessionId) -> Vec<Outgoing> {
        self.located_mut(session)
            .map(|instance| instance.drop_interaction(session))
            .unwrap_or_default()
    }

    /// After an item left `session`'s player's bar, `kept` the ids of the items it may still
    /// begin (trvd's, at a gem's swap): its live ability cancelled
    /// when its item is not kept, sending no cancel, and each queued begin of an item not kept
    /// cancelled to the owner ([`CancelTo::Owner`]). What that tells whom at `now`; nothing for a
    /// player in no world.
    pub fn cancel_gone(&mut self, session: SessionId, kept: &[u64], now: Instant) -> Vec<Outgoing> {
        self.located_mut(session)
            .map(|instance| instance.cancel_gone(session, kept, now))
            .unwrap_or_default()
    }

    /// A class switch of `session`'s player ([`Instance::leave_class`]): its interaction dropped
    /// and the effects of the self-casts' items it began ended, what that tells every player of its
    /// world.
    pub(crate) fn leave_class(&mut self, session: SessionId) -> Vec<Outgoing> {
        self.located_mut(session)
            .map(|instance| instance.leave_class(session))
            .unwrap_or_default()
    }

    /// The cooldowns of a class switch of `session`'s player ([`crate::cooldowns`], "The class
    /// switch"): what was pending completes, then each of `slots`, the new class's slot items in
    /// order, starts at its own cooldown or 4 s with one charge ([`SwitchItem`]); a path with no
    /// use, or none in the table, is skipped. Told to the owner alone. trvd calls it after a
    /// switch that changed the class.
    pub fn switch_cooldowns(&mut self, session: SessionId, slots: &[String]) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let items: Vec<SwitchItem<'_>> = slots
            .iter()
            .filter_map(|path| content.abilities.get(path))
            .filter_map(|ability| {
                Some(SwitchItem {
                    path: &ability.path,
                    cooldown: own_cooldown(ability)?,
                    no_reduction: NO_REDUCTION,
                })
            })
            .collect();
        let entity = player.entity;
        let mut events = Vec::new();
        for completion in player.cooldowns_mut().switch_away() {
            let event = WorldEvent::CooldownCompleted {
                player: entity,
                completion,
            };
            events.push(Outgoing::new(session, event));
        }
        for started in player.cooldowns_mut().start_switch(&items) {
            events.push(Outgoing::new(session, started.told(entity)));
        }
        events
    }

    /// What `session`'s player wears from now on, `worn` (each item's id and 0x12A path,
    /// [`CLASS_WORN`] for the class's own), and its `bar`'s paths: the left items' effects end, the
    /// new ones' go on (`Instance::put_on_worn`).
    pub fn wear(
        &mut self,
        session: SessionId,
        worn: Vec<(u64, String)>,
        bar: Vec<String>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let events = (self.located_mut(session))
            .map(|instance| instance.wear(session, worn, bar, (now, false, true)));
        let mut events = events.unwrap_or_default();
        events.extend(self.wear_progression_stats(session));
        events
    }

    /// `session`'s player rides with `abilities`, the riding abilities of its conveyance (0xA0 s1
    /// f3), none on foot: what the ones before put on ends and these go on as effects it holds
    /// while it rides, cast by it (OBSERVED: `mount_block_harvester` added to the rider's 0x102 f1
    /// at every raptor and dragon mount and removed at the dismount, the rider's and the others'
    /// copies; a raptor's `mount_block_air_gold` too). A block converter among them acts as any
    /// held one (`crate::converters`); a destroyer's wear is the host's. The same list changes
    /// nothing.
    pub fn ride_abilities(
        &mut self,
        session: SessionId,
        abilities: Vec<String>,
        now: Instant,
    ) -> Vec<Outgoing> {
        self.located_mut(session)
            .map(|instance| instance.ride_abilities(session, abilities, now))
            .unwrap_or_default()
    }

    /// `session`'s player holds `effects`, a conveyance form's polymorph, no-ride and scale
    /// ([`crate::conveyance_forms`]), none once the form ends: what the ones before put on ends
    /// and these go on as effects it holds until the host ends them or its death does, cast by
    /// it as [`Registry::ride_abilities`]' are. The same list changes nothing.
    pub fn form_effects(
        &mut self,
        session: SessionId,
        effects: Vec<String>,
        now: Instant,
    ) -> Vec<Outgoing> {
        self.located_mut(session)
            .map(|instance| instance.form_effects(session, effects, now))
            .unwrap_or_default()
    }

    /// `session`'s player's cooldown of `path` starts at `now` at `seconds`, whatever it held, with
    /// no charge left and no cooldown speed ([`crate::cooldowns::Cooldowns::force`]): a conveyance
    /// form's throw at the mount, before any throw ([`crate::conveyance_forms`]). Told to the
    /// owner alone as an op 1, then shown as its row's effect (`Instance::show_form_cooldown`).
    pub fn force_cooldown(
        &mut self,
        session: SessionId,
        path: &str,
        seconds: f64,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let entity = player.entity;
        let started = player.cooldowns_mut().force(path, seconds);
        let mut events: Vec<Outgoing> = started
            .map(|started| Outgoing::new(session, started.told(entity)))
            .into_iter()
            .collect();
        if let Ok(instance) = self.located_mut(session) {
            events.extend(instance.show_form_cooldown(session, path, Some(seconds), now));
        }
        events
    }

    /// `session`'s player's cooldown of `path` completes at `now`, if it runs
    /// ([`crate::cooldowns::Cooldowns::finish`]), and its row's effect goes: a conveyance form's
    /// throw at the form's end. Told to the owner alone, the effect's end to all.
    pub fn finish_cooldown(
        &mut self,
        session: SessionId,
        path: &str,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(player) = self.player_mut(session) else {
            return Vec::new();
        };
        let entity = player.entity;
        let completion = player.cooldowns_mut().finish(path);
        let mut events: Vec<Outgoing> = completion
            .map(|completion| {
                let event = WorldEvent::CooldownCompleted {
                    player: entity,
                    completion,
                };
                Outgoing::new(session, event)
            })
            .into_iter()
            .collect();
        if let Ok(instance) = self.located_mut(session) {
            events.extend(instance.show_form_cooldown(session, path, None, now));
        }
        events
    }

    /// [`Registry::wear`] at a join, its slot cooldowns started by none (`Instance::put_on_worn`;
    /// OBSERVED, S1: each of its flask completions after a class switch or a change, none after
    /// an entry).
    pub fn entry_wear(
        &mut self,
        session: SessionId,
        worn: Vec<(u64, String)>,
        bar: Vec<String>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let events = (self.located_mut(session))
            .map(|instance| instance.wear(session, worn, bar, (now, false, false)));
        let mut events = events.unwrap_or_default();
        events.extend(self.wear_progression_stats(session));
        events
    }

    /// [`Registry::wear`] at a class switch: what the items taken off put on ends as part of the
    /// switch's bulk end, which fires no mode-2 intercept ([`crate::effects`]).
    pub fn switch_wear(
        &mut self,
        session: SessionId,
        worn: Vec<(u64, String)>,
        bar: Vec<String>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let events = (self.located_mut(session))
            .map(|instance| instance.wear(session, worn, bar, (now, true, true)));
        let mut events = events.unwrap_or_default();
        events.extend(self.wear_progression_stats(session));
        events
    }

    /// The text key `key` of `session`'s player's animation at `now` (`Instance::text_key`).
    pub fn text_key(&mut self, session: SessionId, key: &str, now: Instant) -> Vec<Outgoing> {
        let Ok(instance) = self.located_mut(session) else {
            return Vec::new();
        };
        let holder = instance.player_state(session).map(|player| player.entity);
        holder.map_or_else(Vec::new, |holder| instance.text_key(holder, key, now))
    }
}

/// The slot type and the NPC prefab of the first of `worn` that asks for a familiar, a 0x9A's
/// ([`Registry::wear`]).
pub(crate) fn familiar_of(
    abilities: &AbilityUses,
    worn: &[(u64, String)],
) -> Option<(i64, String)> {
    worn.iter().find_map(|(_, path)| {
        let ability = abilities.get(path)?;
        Some((ability.slot_type?, ability.familiar.clone()?))
    })
}

/// An ability's own cooldown as a class switch starts it, by its use kind (INFERRED for the 0x72
/// and the 0x222, `FUN_1407a9b70`, `FUN_140659d10`; [`AbilityUse::pick_cooldown`]), 0 for the
/// others (ours), none without a use (FACT, `FUN_1406479d0`).
pub(crate) fn own_cooldown(ability: &AbilityUse) -> Option<f64> {
    match &ability.kind {
        UseKind::Shooter(shooter)
        | UseKind::Fan(Fan { shooter, .. })
        | UseKind::Multishot(Multishot { shooter, .. }) => Some(shooter.cooldown),
        UseKind::Summon(summon) => Some(summon.cooldown),
        UseKind::SelfCast(cast) => Some(cast.cooldown_with(&ability.modifiers)),
        UseKind::Thrower(throw) => Some(throw.cooldown_with(&ability.modifiers)),
        UseKind::Launcher(launcher) => Some(f64::from(launcher.cooldown)),
        UseKind::FuelPick(pick) => Some(pick.cooldown),
        UseKind::Dash(Dash { cooldown, .. })
        | UseKind::Rush(Rush { cooldown, .. })
        | UseKind::Leap(LeapUse { cooldown, .. })
        | UseKind::Blink(Blink { cooldown, .. })
        | UseKind::Animated(Animated { cooldown, .. }) => Some(*cooldown),
        UseKind::ItemEffects(_) | UseKind::Other(_) => Some(ability.pick_cooldown),
        UseKind::Melee(_)
        | UseKind::Charged(_)
        | UseKind::BlastLeap(_)
        | UseKind::Channel(_)
        | UseKind::Breath(_)
        | UseKind::Grapple(_) => Some(0.0),
        UseKind::None => None,
    }
}

#[cfg(test)]
mod tests;
